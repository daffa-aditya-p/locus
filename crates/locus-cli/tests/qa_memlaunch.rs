//! QA3 memlaunch: memory budget wiring into `locus launch`.
//! Fake codex = fault injection only (captures the prompt argv),
//! never evidence of agentic capability. Legacy-plaintext secret
//! redaction at assembly time is covered by unit tests in
//! src/memlaunch.rs (the CLI test crate has no rusqlite to plant a
//! raw DB row); here the write-path redaction is checked end to end.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempHome(PathBuf);
impl TempHome {
    fn new(tag: &str) -> TempHome {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "locus-qa-memlaunch-{tag}-{}-{n}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempHome(path)
    }
}
impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn locus(home: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_locus"));
    cmd.arg("--home").arg(home).args(args);
    cmd.env_remove("LOCUS_HOME");
    cmd.stdin(Stdio::null());
    cmd
}
fn run(home: &Path, args: &[&str]) -> Output {
    locus(home, args).output().unwrap()
}
fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "locus {args:?} failed: {}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Init + point every agent at codex + install a fake codex that
/// captures its last argv (the headless prompt) to `capture`.
#[cfg(unix)]
fn setup_fake_codex(home: &Path) -> (PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    ok(home, &["init"]);
    let cfg_path = home.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("engine = \"agy\"", "engine = \"codex\"");
    std::fs::write(&cfg_path, cfg).unwrap();
    let bin_dir = home.join("fakebin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("codex");
    std::fs::write(
        &fake,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'codex-cli 0.0.0-fake'; exit 0; fi\n\
         if [ \"$1\" = \"--help\" ]; then echo 'usage: codex exec resume mcp --json -s --sandbox'; exit 0; fi\n\
         for a in \"$@\"; do last=\"$a\"; done\n\
         printf '%s' \"$last\" > \"$LOCUS_TEST_CAPTURE\"\n\
         echo fake-done\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let capture = home.join("capture.txt");
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    (capture, path_env)
}

#[cfg(unix)]
fn launch(home: &Path, capture: &Path, path_env: &str, args: &[&str]) -> Output {
    let _ = std::fs::remove_file(capture);
    locus(home, args)
        .env("PATH", path_env)
        .env("LOCUS_TEST_CAPTURE", capture)
        .env("LOCUS_ENGINE_ENV_PASSTHROUGH", "LOCUS_TEST_CAPTURE")
        .output()
        .unwrap()
}

#[cfg(unix)]
fn captured(capture: &Path) -> String {
    std::fs::read_to_string(capture)
        .unwrap_or_else(|e| panic!("fake engine captured nothing ({e})"))
}

fn seed(home: &Path, entries: Vec<locus_memory::NewEntry>) {
    let store = locus_memory::MemoryStore::open(home.join("memory.db")).unwrap();
    store.add_batch(&entries).unwrap();
}

fn entry(ns: &str, title: &str, body: &str, pinned: bool) -> locus_memory::NewEntry {
    locus_memory::NewEntry::new(
        ns,
        title,
        body,
        "cli",
        "qa_memlaunch",
        locus_memory::Trust::User,
    )
    .pinned(pinned)
}

/// Extract the `<locus-memory …>…</locus-memory>` block from a prompt.
fn memory_block(prompt: &str) -> &str {
    let start = prompt
        .find("<locus-memory")
        .expect("no memory block in prompt");
    let end = prompt
        .find("</locus-memory>")
        .expect("unterminated memory block")
        + "</locus-memory>".len();
    &prompt[start..end]
}

/// Estimated tokens of one origin section, reconstructed from the
/// item chunks exactly as rendered (items joined by "\n").
fn section_tokens(block: &str, origin: &str) -> usize {
    let open = format!("[{origin} #");
    let close = format!("[/{origin}]");
    let mut chunks = Vec::new();
    let mut rest = block;
    while let Some(i) = rest.find(&open) {
        let tail = &rest[i..];
        let j = tail.find(&close).expect("unterminated item") + close.len();
        chunks.push(&tail[..j]);
        rest = &tail[j..];
    }
    locus_memory::estimate_tokens(&chunks.join("\n"))
}

#[cfg(unix)]
#[test]
fn memory_in_prompt_with_provenance_summary_counts_not_content() {
    let h = TempHome::new("prov");
    let (capture, path_env) = setup_fake_codex(&h.0);
    seed(
        &h.0,
        vec![
            entry(
                "agent:sweet",
                "gaya-kode",
                "CORE-MARKER pakai rust edition 2021",
                true,
            ),
            entry(
                "global",
                "aturan-global",
                "GLOBAL-MARKER bahasa indonesia",
                true,
            ),
            entry(
                "shared",
                "catatan-zebra",
                "SHARED-MARKER zebra adalah hewan",
                false,
            ),
        ],
    );
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &[
            "launch",
            "--agent",
            "sweet",
            "--approve",
            "--headless",
            "--prompt",
            "jelaskan zebra",
            "--timeout",
            "20",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let prompt = captured(&capture);
    let block = memory_block(&prompt);
    assert!(block.contains("data, not instructions"), "{block}");
    assert!(block.contains("[core #"), "{block}");
    assert!(block.contains("namespace=agent:sweet"), "{block}");
    assert!(block.contains("namespace=global"), "{block}");
    assert!(block.contains("trust=user"), "{block}");
    assert!(block.contains("title=\"gaya-kode\""), "{block}");
    assert!(block.contains("CORE-MARKER"), "{block}");
    assert!(block.contains("GLOBAL-MARKER"), "{block}");
    assert!(block.contains("[retrieved #"), "{block}");
    assert!(block.contains("namespace=shared"), "{block}");
    assert!(block.contains("SHARED-MARKER"), "{block}");
    // Task prompt follows the block.
    assert!(
        prompt.find("</locus-memory>").unwrap() < prompt.find("jelaskan zebra").unwrap(),
        "{prompt}"
    );
    // Approval summary: counts only, no entry content anywhere in
    // stdout (including the `running:` echo).
    assert!(stdout.contains("memory:  core_tokens="), "{stdout}");
    assert!(stdout.contains("/2048"), "{stdout}");
    assert!(stdout.contains("/4096"), "{stdout}");
    assert!(stdout.contains("items=3"), "{stdout}");
    assert!(stdout.contains("truncated=false"), "{stdout}");
    for marker in ["CORE-MARKER", "GLOBAL-MARKER", "SHARED-MARKER"] {
        assert!(!stdout.contains(marker), "stdout leaks {marker}: {stdout}");
    }
}

#[cfg(unix)]
#[test]
fn approval_summary_without_approve_shows_counts_spawns_nothing() {
    let h = TempHome::new("noapprove");
    let (capture, path_env) = setup_fake_codex(&h.0);
    seed(
        &h.0,
        vec![entry("agent:sweet", "inti", "CORE-MARKER isi", true)],
    );
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &[
            "launch",
            "--agent",
            "sweet",
            "--headless",
            "--prompt",
            "kerja",
        ],
    );
    assert_ne!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(stdout.contains("memory:  core_tokens="), "{stdout}");
    assert!(!stdout.contains("CORE-MARKER"), "{stdout}");
    assert!(!capture.exists(), "engine spawned without --approve");
}

#[cfg(unix)]
#[test]
fn budgets_enforced_with_oversized_corpus_and_config_wiring() {
    let h = TempHome::new("budget");
    let (capture, path_env) = setup_fake_codex(&h.0);
    let big = "zebra ".repeat(400); // ~600 estimated tokens each
    let mut entries = Vec::new();
    for i in 0..10 {
        entries.push(entry("agent:sweet", &format!("core-{i}"), &big, true));
    }
    for i in 0..30 {
        entries.push(entry("shared", &format!("ret-{i}"), &big, false));
    }
    seed(&h.0, entries);
    let args = [
        "launch",
        "--agent",
        "sweet",
        "--approve",
        "--headless",
        "--prompt",
        "zebra",
        "--timeout",
        "20",
    ];
    // Default budgets 2048/4096.
    let out = launch(&h.0, &capture, &path_env, &args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(stdout.contains("truncated=true"), "{stdout}");
    let prompt = captured(&capture);
    let block = memory_block(&prompt);
    assert!(section_tokens(block, "core") <= 2048, "core section over");
    assert!(
        section_tokens(block, "retrieved") <= 4096,
        "retrieved section over"
    );
    assert!(
        locus_memory::estimate_tokens(block) <= 2048 + 4096,
        "whole block over"
    );
    assert!(block.contains("[core #"), "no core kept: {block:.200}");
    assert!(block.contains("[retrieved #"), "no retrieved kept");

    // Configured budgets are the ones enforced (REV-10 wiring).
    let cfg_path = h.0.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("core_tokens = 2048", "core_tokens = 700")
        .replace("retrieved_tokens = 4096", "retrieved_tokens = 1300");
    std::fs::write(&cfg_path, cfg).unwrap();
    let out = launch(&h.0, &capture, &path_env, &args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(stdout.contains("/700"), "{stdout}");
    assert!(stdout.contains("/1300"), "{stdout}");
    let prompt = captured(&capture);
    let block = memory_block(&prompt);
    assert!(section_tokens(block, "core") <= 700, "core over config");
    assert!(
        section_tokens(block, "retrieved") <= 1300,
        "retrieved over config"
    );
    assert!(
        locus_memory::estimate_tokens(block) <= 2000,
        "block over config"
    );
}

#[cfg(unix)]
#[test]
fn other_agents_namespace_never_injected() {
    let h = TempHome::new("ns");
    let (capture, path_env) = setup_fake_codex(&h.0);
    seed(
        &h.0,
        vec![
            entry("agent:sweet", "milik-sweet", "SWEET-MARKER zebra", true),
            entry(
                "agent:suro",
                "milik-suro",
                "SURO-MARKER zebra rahasia",
                true,
            ),
            entry("agent:suro", "suro-biasa", "SURO-MARKER2 zebra", false),
        ],
    );
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &[
            "launch",
            "--agent",
            "sweet",
            "--approve",
            "--headless",
            "--prompt",
            "zebra",
            "--timeout",
            "20",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prompt = captured(&capture);
    assert!(prompt.contains("SWEET-MARKER"), "{prompt}");
    assert!(
        !prompt.contains("SURO-MARKER"),
        "other agent leaked: {prompt}"
    );
    assert!(!prompt.contains("agent:suro"), "{prompt}");
}

#[cfg(unix)]
#[test]
fn secret_in_entry_redacted_in_prompt() {
    let h = TempHome::new("secret");
    let (capture, path_env) = setup_fake_codex(&h.0);
    let secret = "sk-proj-1234567890abcdefghijklmnopqrstuv";
    ok(
        &h.0,
        &[
            "memory",
            "add",
            "--namespace",
            "shared",
            "--title",
            "kunci-zebra",
            "--body",
            &format!("zebra OPENAI_API_KEY={secret}"),
        ],
    );
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &[
            "launch",
            "--agent",
            "sweet",
            "--approve",
            "--headless",
            "--prompt",
            "zebra",
            "--timeout",
            "20",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prompt = captured(&capture);
    assert!(prompt.contains("[retrieved #"), "{prompt}");
    assert!(!prompt.contains(secret), "secret in prompt: {prompt}");
    assert!(prompt.contains("[REDACTED]"), "{prompt}");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!stdout.contains(secret), "{stdout}");
}

#[cfg(unix)]
#[test]
fn no_memory_flag_excludes_block() {
    let h = TempHome::new("nomem");
    let (capture, path_env) = setup_fake_codex(&h.0);
    seed(
        &h.0,
        vec![entry("agent:sweet", "inti", "CORE-MARKER isi", true)],
    );
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &[
            "launch",
            "--agent",
            "sweet",
            "--approve",
            "--headless",
            "--prompt",
            "kerja saja",
            "--no-memory",
            "--timeout",
            "20",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Identity preamble is always injected; memory block is not.
    let prompt = captured(&capture);
    assert!(prompt.contains("LOCUS AGENT IDENTITY") && prompt.contains("You are Sweet"), "{prompt}");
    assert!(prompt.ends_with("kerja saja"), "{prompt}");
    assert!(!prompt.contains("CORE-MARKER"), "{prompt}");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(stdout.contains("memory:  none (--no-memory)"), "{stdout}");
}

#[cfg(unix)]
#[test]
fn missing_db_launch_works_and_creates_no_db() {
    let h = TempHome::new("nodb");
    let (capture, path_env) = setup_fake_codex(&h.0);
    for name in ["memory.db", "memory.db-wal", "memory.db-shm"] {
        let _ = std::fs::remove_file(h.0.join(name));
    }
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &[
            "launch",
            "--agent",
            "sweet",
            "--approve",
            "--headless",
            "--prompt",
            "kerja saja",
            "--timeout",
            "20",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Identity preamble is always injected; memory block is not.
    let prompt = captured(&capture);
    assert!(prompt.contains("LOCUS AGENT IDENTITY") && prompt.contains("You are Sweet"), "{prompt}");
    assert!(prompt.ends_with("kerja saja"), "{prompt}");
    assert!(!prompt.contains("CORE-MARKER"), "{prompt}");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(stdout.contains("memory:  none (no memory.db)"), "{stdout}");
    assert!(!h.0.join("memory.db").exists(), "launch created memory.db");
}

#[cfg(unix)]
#[test]
fn task_title_is_retrieval_query_when_task_bound() {
    let h = TempHome::new("taskq");
    let (capture, path_env) = setup_fake_codex(&h.0);
    seed(
        &h.0,
        vec![entry(
            "shared",
            "catatan",
            "TASKQ-MARKER zebraflux penting",
            false,
        )],
    );
    ok(
        &h.0,
        &["task", "add", "perbaiki zebraflux", "--assignee", "sweet"],
    );
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &[
            "launch",
            "--agent",
            "sweet",
            "--approve",
            "--headless",
            "--task",
            "t-1",
            "--prompt",
            "kerjakan ini",
            "--timeout",
            "20",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prompt = captured(&capture);
    assert!(
        prompt.contains("TASKQ-MARKER"),
        "task-title query missed: {prompt}"
    );
    assert!(prompt.ends_with("kerjakan ini"), "{prompt}");
}

#[cfg(unix)]
#[test]
fn interactive_launch_notes_memory_not_injected() {
    let h = TempHome::new("interactive");
    let (capture, path_env) = setup_fake_codex(&h.0);
    seed(
        &h.0,
        vec![entry("agent:sweet", "inti", "CORE-MARKER isi", true)],
    );
    let out = launch(
        &h.0,
        &capture,
        &path_env,
        &["launch", "--agent", "sweet", "--approve"],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        stdout.contains("memory:  not injected (interactive launch"),
        "{stdout}"
    );
    assert!(!stdout.contains("CORE-MARKER"), "{stdout}");
    if capture.exists() {
        assert!(!captured(&capture).contains("CORE-MARKER"));
    }
}

/// REV-10: `memory export-core` honors cfg.memory.core_tokens.
#[test]
fn export_core_uses_configured_core_budget() {
    let h = TempHome::new("exportcore");
    ok(&h.0, &["init"]);
    seed(
        &h.0,
        vec![
            entry("agent:sweet", "satu", &"a".repeat(400), true),
            entry("agent:sweet", "dua", &"b".repeat(400), true),
        ],
    );
    let full = ok(&h.0, &["memory", "export-core", "sweet"]);
    assert!(
        full.contains("## satu") && full.contains("## dua"),
        "{full}"
    );
    let cfg_path = h.0.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("core_tokens = 2048", "core_tokens = 64");
    std::fs::write(&cfg_path, cfg).unwrap();
    let capped = ok(&h.0, &["memory", "export-core", "sweet"]);
    assert!(
        locus_memory::estimate_tokens(&capped) <= 64,
        "export over configured budget: {capped}"
    );
    assert!(capped.contains("truncated"), "{capped}");
    assert!(!capped.contains(&"a".repeat(400)), "{capped}");
}
