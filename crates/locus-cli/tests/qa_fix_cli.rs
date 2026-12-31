//! QA round-2 fixer regression tests (QA-SEC-07/08/11/12,
//! QA-PERF-01, QA-REL-03/06/07/08/09/10, depends_on/start).
//! Fake engines are fault injection only (record argv/cwd, never
//! evidence of agentic capability). Dummy data only; HOME isolated.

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
            "locus-qa-fixcli-{tag}-{}-{n}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempHome(path)
    }
}
impl Drop for TempHome {
    fn drop(&mut self) {
        // Restore writability so read-only fixtures can be removed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            if let Ok(entries) = std::fs::read_dir(&self.0) {
                for e in entries.flatten() {
                    let _ =
                        std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o644));
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn locus(home: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_locus"));
    cmd.arg("--home").arg(home).args(args);
    cmd.env_remove("LOCUS_HOME");
    cmd.env("HOME", home);
    cmd.stdin(Stdio::null());
    cmd
}
fn run(home: &Path, args: &[&str]) -> Output {
    locus(home, args).output().unwrap()
}
fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}
fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(out.status.success(), "locus {args:?} failed: {}", combined(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}
fn code(home: &Path, args: &[&str]) -> i32 {
    run(home, args).status.code().unwrap_or(-1)
}
fn init(home: &Path) {
    ok(home, &["init"]);
}

/// Point every agent at `engine` and install a fake binary of that
/// name which records "cwd|argv" to $FAKE_RECORD for real runs
/// (--version/--help probes are answered, not recorded).
#[cfg(unix)]
fn fake_engine(home: &Path, engine: &str) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let cfg_path = home.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("engine = \"agy\"", &format!("engine = \"{engine}\""))
        .replace("fallback_engines = [\"claude\"]", "fallback_engines = []");
    std::fs::write(&cfg_path, cfg).unwrap();
    let bin_dir = home.join("fakebin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join(engine);
    std::fs::write(
        &fake,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'fake 1.0.0'; exit 0; fi\n\
         if [ \"$1\" = \"--help\" ]; then echo 'exec run --json --sandbox -s --print -p --output-format resume --continue'; exit 0; fi\n\
         { printf '%s|' \"$(pwd)\"; printf '%s' \"$*\" | tr '\\n' ' '; printf '\\n'; } >> \"$FAKE_RECORD\"\n\
         echo fake-engine-done\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let record = home.join("fake-record.txt");
    (bin_dir, record)
}

#[cfg(unix)]
fn launch_with_fake(
    home: &Path,
    bin_dir: &Path,
    record: &Path,
    args: &[&str],
) -> Output {
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    locus(home, args)
        .env("PATH", path_env)
        .env("FAKE_RECORD", record)
        .env("LOCUS_ENGINE_ENV_PASSTHROUGH", "FAKE_RECORD")
        .output()
        .unwrap()
}

/// QA-SEC-07: worker AND coordinator launch without --approve must
/// print the approval summary and spawn nothing; with --approve the
/// engine runs in the explicit cwd with an explicit sandbox.
#[cfg(unix)]
#[test]
fn launch_requires_approve_and_spawns_nothing_without_it() {
    let h = TempHome::new("approve");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0, "codex");
    let work = h.0.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work_s = work.to_str().unwrap().to_string();

    for agent in ["sweet", "coordinator"] {
        let out = launch_with_fake(
            &h.0,
            &bin_dir,
            &record,
            &[
                "launch", "--agent", agent, "--headless", "--prompt", "kerja", "--cwd", &work_s,
            ],
        );
        assert_eq!(out.status.code(), Some(1), "{agent}: {}", combined(&out));
        let text = combined(&out);
        assert!(text.contains("launch approval summary"), "{text}");
        assert!(text.contains(agent), "{text}");
        assert!(text.contains("codex -s workspace-write"), "{text}");
        assert!(text.contains("--approve"), "{text}");
        assert!(!record.exists(), "{agent} spawned without approval");
    }

    // Approved: runs, in the chosen cwd, default workspace-write.
    let out = launch_with_fake(
        &h.0,
        &bin_dir,
        &record,
        &[
            "launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "kerja",
            "--cwd", &work_s,
        ],
    );
    assert!(out.status.success(), "{}", combined(&out));
    let rec = std::fs::read_to_string(&record).unwrap();
    let canon = work.canonicalize().unwrap();
    assert!(rec.starts_with(&format!("{}|", canon.display())), "cwd: {rec}");
    assert!(rec.contains("exec"), "{rec}");
    assert!(rec.contains("-s workspace-write"), "{rec}");

    // --sandbox read-only override reaches the engine.
    std::fs::remove_file(&record).unwrap();
    let out = launch_with_fake(
        &h.0,
        &bin_dir,
        &record,
        &[
            "launch", "--agent", "sweet", "--approve", "--sandbox", "read-only", "--headless",
            "--prompt", "kerja", "--cwd", &work_s,
        ],
    );
    assert!(out.status.success(), "{}", combined(&out));
    let rec = std::fs::read_to_string(&record).unwrap();
    assert!(rec.contains("-s read-only"), "{rec}");

    // Nonexistent cwd is refused before spawn, even approved.
    std::fs::remove_file(&record).unwrap();
    let out = launch_with_fake(
        &h.0,
        &bin_dir,
        &record,
        &[
            "launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "x", "--cwd",
            "/nonexistent-locus-xyz",
        ],
    );
    assert_ne!(out.status.code(), Some(0));
    assert!(!record.exists());

    // Invalid sandbox value is a usage error.
    assert_eq!(
        code(
            &h.0,
            &["launch", "--agent", "sweet", "--approve", "--sandbox", "danger-full-access"]
        ),
        2
    );
}

/// QA-SEC-07: opencode has no sandbox and the summary must say so;
/// agy gets --sandbox.
#[cfg(unix)]
#[test]
fn launch_summary_states_sandbox_honestly_per_engine() {
    let h = TempHome::new("sandbox-summary");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0, "opencode");
    let out = launch_with_fake(
        &h.0,
        &bin_dir,
        &record,
        &["launch", "--agent", "sweet", "--headless", "--prompt", "x"],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(combined(&out).contains("NO OS sandbox"), "{}", combined(&out));
    assert!(!record.exists());

    let h2 = TempHome::new("sandbox-agy");
    init(&h2.0);
    let (bin_dir, record) = fake_engine(&h2.0, "agy");
    let out = launch_with_fake(
        &h2.0,
        &bin_dir,
        &record,
        &["launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "x"],
    );
    assert!(out.status.success(), "{}", combined(&out));
    let rec = std::fs::read_to_string(&record).unwrap();
    assert!(rec.contains("--sandbox"), "agy without --sandbox: {rec}");
}

/// QA-SEC-07: a policy deny blocks launch even with --approve.
#[cfg(unix)]
#[test]
fn launch_policy_deny_blocks_even_with_approve() {
    let h = TempHome::new("deny");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0, "codex");
    let cfg_path = h.0.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("deny = []", "deny = [\"privileged_command\"]");
    std::fs::write(&cfg_path, cfg).unwrap();
    let out = launch_with_fake(
        &h.0,
        &bin_dir,
        &record,
        &[
            "launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "x",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("denied"), "{}", combined(&out));
    assert!(!record.exists());
}

/// QA-SEC-08: search without a scope must not read all namespaces;
/// --agent scopes to that agent (+shared/global), --all-namespaces
/// is the explicit opt-in.
#[test]
fn memory_search_requires_explicit_scope() {
    let h = TempHome::new("memscope");
    init(&h.0);
    ok(&h.0, &["memory", "add", "--namespace", "agent:sweet", "--title", "zebra sweet", "--body", "x"]);
    ok(&h.0, &["memory", "add", "--namespace", "agent:suro", "--title", "zebra suro", "--body", "x"]);
    assert_eq!(code(&h.0, &["memory", "search", "zebra"]), 2);
    assert_eq!(
        code(&h.0, &["memory", "search", "zebra", "--agent", "sweet", "--all-namespaces"]),
        2
    );
    let scoped = ok(&h.0, &["memory", "search", "zebra", "--agent", "sweet"]);
    assert!(scoped.contains("zebra sweet"), "{scoped}");
    assert!(!scoped.contains("zebra suro"), "cross-namespace leak: {scoped}");
    let all = ok(&h.0, &["memory", "search", "zebra", "--all-namespaces"]);
    assert!(all.contains("zebra sweet") && all.contains("zebra suro"), "{all}");
}

/// QA-SEC-08: --pinned needs explicit --yes.
#[test]
fn memory_pinned_requires_yes() {
    let h = TempHome::new("mempin");
    init(&h.0);
    for ns in ["agent:suro", "global", "shared"] {
        let out = run(
            &h.0,
            &["memory", "add", "--namespace", ns, "--title", "pinned thing", "--body", "x", "--pinned"],
        );
        assert_eq!(out.status.code(), Some(1), "{ns}: {}", combined(&out));
        assert!(combined(&out).contains("--yes"), "{}", combined(&out));
    }
    let search = ok(&h.0, &["memory", "search", "pinned", "--all-namespaces"]);
    assert!(search.contains("no matches"), "pinned written without --yes: {search}");
    ok(
        &h.0,
        &["memory", "add", "--namespace", "global", "--title", "pinned thing", "--body", "x", "--pinned", "--yes"],
    );
    let search = ok(&h.0, &["memory", "search", "pinned", "--all-namespaces"]);
    assert!(search.contains("pinned thing"), "{search}");
    // Unpinned add needs no confirmation.
    ok(&h.0, &["memory", "add", "--namespace", "global", "--title", "plain thing", "--body", "x"]);
}

/// QA-REL-03: restore needs --yes, shows what it overwrites, and
/// with --yes first writes a safety backup that still holds the
/// pre-restore entries.
#[test]
fn memory_restore_requires_yes_and_makes_safety_backup() {
    let h = TempHome::new("memrestore");
    init(&h.0);
    ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "old entry", "--body", "x"]);
    let backup = h.0.join("backup.db");
    ok(&h.0, &["memory", "backup", backup.to_str().unwrap()]);
    ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "newer entry", "--body", "y"]);

    let out = run(&h.0, &["memory", "restore", backup.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("would overwrite"), "{}", combined(&out));
    assert!(combined(&out).contains("--yes"), "{}", combined(&out));
    let search = ok(&h.0, &["memory", "search", "newer", "--all-namespaces"]);
    assert!(search.contains("newer entry"), "restore ran without --yes: {search}");

    let out = ok(&h.0, &["memory", "restore", backup.to_str().unwrap(), "--yes"]);
    assert!(out.contains("safety backup"), "{out}");
    let safety: Vec<PathBuf> = std::fs::read_dir(&h.0)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with("memory-pre-restore-"))
                .unwrap_or(false)
        })
        .collect();
    assert_eq!(safety.len(), 1, "safety backups: {safety:?}");
    // The safety backup is itself restorable and holds the newer entry.
    ok(&h.0, &["memory", "restore", safety[0].to_str().unwrap(), "--yes"]);
    let search = ok(&h.0, &["memory", "search", "newer", "--all-namespaces"]);
    assert!(search.contains("newer entry"), "safety backup lost data: {search}");
}

fn write_tasks(home: &Path, rows: &[(&str, &str, &str, &str)]) {
    // (id, title, assignee, status)
    let mut out = String::new();
    for (i, (id, title, assignee, status)) in rows.iter().enumerate() {
        out.push_str(&format!(
            "\n[[tasks]]\nid = \"{id}\"\ntitle = \"{title}\"\nassignee = \"{assignee}\"\npriority = \"normal\"\nstatus = \"{status}\"\ncreated_seq = {}\nupdated_at = \"2026-12-31T00:00:00+00:00\"\n",
            i + 1
        ));
    }
    std::fs::write(home.join("tasks.toml"), out).unwrap();
}

/// Brick fix: 3 in_progress tasks (cap 2) must not break
/// list/cancel/done/status; only starting another is refused,
/// with a repair hint, until the count is back under the cap.
#[test]
fn over_cap_tasks_do_not_brick_repair_commands() {
    let h = TempHome::new("brick");
    init(&h.0);
    write_tasks(
        &h.0,
        &[
            ("t-1", "satu", "sweet", "in_progress"),
            ("t-2", "dua", "suro", "in_progress"),
            ("t-3", "tiga", "alexandra", "in_progress"),
            ("t-4", "empat", "dipan", "todo"),
        ],
    );
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.contains("t-3"), "{list}");
    ok(&h.0, &["status"]);
    ok(&h.0, &["board"]);
    // Starting a fourth is refused with a clear message.
    let out = run(&h.0, &["task", "start", "t-4"]);
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("worker cap"), "{}", combined(&out));
    // Repair path works: cancel one, done another, then start fits.
    ok(&h.0, &["task", "cancel", "t-3"]);
    let out = run(&h.0, &["task", "start", "t-4"]);
    assert_eq!(out.status.code(), Some(1), "2/2 still full: {}", combined(&out));
    ok(&h.0, &["task", "done", "t-2", "--summary", "selesai", "--force-unverified"]);
    ok(&h.0, &["task", "start", "t-4"]);
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.lines().any(|l| l.contains("t-4") && l.contains("in_progress")), "{list}");
}

/// QA-AG-10: --depends persists, start enforces dependencies + cap,
/// unknown/self dependencies are refused, duplicates still refused.
#[test]
fn task_depends_persist_and_start_enforces_them() {
    let h = TempHome::new("depends");
    init(&h.0);
    ok(&h.0, &["task", "add", "fondasi", "--assignee", "sweet"]);
    ok(&h.0, &["task", "add", "lanjutan", "--assignee", "suro", "--depends", "t-1"]);
    let toml = std::fs::read_to_string(h.0.join("tasks.toml")).unwrap();
    assert!(toml.contains("depends_on = [\"t-1\"]"), "{toml}");
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.contains("depends: t-1"), "{list}");

    let out = run(&h.0, &["task", "start", "t-2"]);
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("dependencies not done"), "{}", combined(&out));

    assert_ne!(code(&h.0, &["task", "add", "yatim", "--depends", "t-99"]), 0);
    // Duplicate open task (same title+assignee) still rejected.
    assert_ne!(code(&h.0, &["task", "add", "fondasi", "--assignee", "sweet"]), 0);

    ok(&h.0, &["task", "done", "t-1", "--summary", "beres", "--force-unverified"]);
    ok(&h.0, &["task", "start", "t-2"]);
    // Idempotent start.
    let again = ok(&h.0, &["task", "start", "t-2"]);
    assert!(again.contains("already in_progress"), "{again}");
    // Done/cancelled cannot start.
    assert_ne!(code(&h.0, &["task", "start", "t-1"]), 0);
}

/// QA-PERF-01 functional regression: 10k tasks, status + add stay
/// fast (was ~3.3s / ~9.4s in a debug build on the QA machine;
/// the O(n^2) queue-insert load is gone).
#[test]
fn ten_thousand_tasks_status_and_add_stay_fast() {
    let h = TempHome::new("perf10k");
    init(&h.0);
    let mut out = String::new();
    for i in 1..=10_000 {
        out.push_str(&format!(
            "\n[[tasks]]\nid = \"t-{i}\"\ntitle = \"task number {i} unique\"\nassignee = \"sweet\"\npriority = \"normal\"\nstatus = \"todo\"\ncreated_seq = {i}\nupdated_at = \"2026-12-31T00:00:00+00:00\"\n"
        ));
    }
    std::fs::write(h.0.join("tasks.toml"), out).unwrap();
    let t0 = std::time::Instant::now();
    let status = ok(&h.0, &["status"]);
    let status_elapsed = t0.elapsed();
    assert!(status.contains("10000 total"), "{status}");
    let t0 = std::time::Instant::now();
    ok(&h.0, &["task", "add", "satu lagi unik", "--assignee", "sweet"]);
    let add_elapsed = t0.elapsed();
    eprintln!("perf10k status={status_elapsed:?} add={add_elapsed:?}");
    assert!(status_elapsed.as_secs() < 5, "status too slow: {status_elapsed:?}");
    assert!(add_elapsed.as_secs() < 5, "add too slow: {add_elapsed:?}");
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.contains("t-10001"), "new task missing");
}

/// launch --task: binds to an existing task, marks in_progress
/// only after approval, refuses assignee mismatch / unmet deps.
#[cfg(unix)]
#[test]
fn launch_task_binding_marks_in_progress_after_approval() {
    let h = TempHome::new("launch-task");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0, "codex");
    ok(&h.0, &["task", "add", "kerjaan sweet", "--assignee", "sweet"]);
    ok(&h.0, &["task", "add", "kerjaan suro", "--assignee", "suro", "--depends", "t-1"]);

    // Unknown task / mismatch / unmet dependency refused pre-spawn.
    for args in [
        vec!["launch", "--agent", "sweet", "--approve", "--task", "t-99", "--headless", "--prompt", "x"],
        vec!["launch", "--agent", "sweet", "--approve", "--task", "t-2", "--headless", "--prompt", "x"],
        vec!["launch", "--agent", "suro", "--approve", "--task", "t-2", "--headless", "--prompt", "x"],
    ] {
        let out = launch_with_fake(&h.0, &bin_dir, &record, &args);
        assert_ne!(out.status.code(), Some(0), "{args:?}: {}", combined(&out));
        assert!(!record.exists(), "spawned despite bad --task: {args:?}");
    }

    // Without --approve the task stays todo.
    let out = launch_with_fake(
        &h.0,
        &bin_dir,
        &record,
        &["launch", "--agent", "sweet", "--task", "t-1", "--headless", "--prompt", "x"],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(combined(&out).contains("task:"), "{}", combined(&out));
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.lines().any(|l| l.contains("t-1") && l.contains("todo")), "{list}");
    assert!(!record.exists());

    // Approved: spawns and marks in_progress.
    let out = launch_with_fake(
        &h.0,
        &bin_dir,
        &record,
        &["launch", "--agent", "sweet", "--approve", "--task", "t-1", "--headless", "--prompt", "x"],
    );
    assert!(out.status.success(), "{}", combined(&out));
    assert!(record.exists());
    let list = ok(&h.0, &["task", "list"]);
    assert!(
        list.lines().any(|l| l.contains("t-1") && l.contains("in_progress")),
        "{list}"
    );
}

/// QA-REL-07/08: doctor reports corrupt tasks/inbox with nonzero
/// exit; a 0-byte config is an explicit error, not default roster.
#[test]
fn doctor_reports_corrupt_tasks_inbox_and_empty_config() {
    let h = TempHome::new("doctor");
    init(&h.0);
    ok(&h.0, &["doctor"]);

    std::fs::write(h.0.join("tasks.toml"), "ini bukan toml [[[\n").unwrap();
    let out = run(&h.0, &["doctor"]);
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("tasks.toml  BROKEN"), "{}", combined(&out));

    std::fs::write(h.0.join("tasks.toml"), "").unwrap();
    std::fs::write(h.0.join("inbox.toml"), "[[inbox]]\nid = \n").unwrap();
    let out = run(&h.0, &["doctor"]);
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("inbox.toml  BROKEN"), "{}", combined(&out));

    // 0-byte config: every command refuses, doctor says BROKEN.
    let h2 = TempHome::new("emptycfg");
    init(&h2.0);
    std::fs::write(h2.0.join("config.toml"), "").unwrap();
    let out = run(&h2.0, &["agents"]);
    assert_ne!(out.status.code(), Some(0), "empty config silently defaulted");
    assert!(combined(&out).contains("empty"), "{}", combined(&out));
    let out = run(&h2.0, &["doctor"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(combined(&out).contains("config      BROKEN"), "{}", combined(&out));
    // Comment-only config is equally empty.
    std::fs::write(h2.0.join("config.toml"), "# cuma komentar\n").unwrap();
    assert_ne!(code(&h2.0, &["status"]), 0);
}

/// QA-REL-08 sisa: LOCUS_HOME pointing at a regular file errors on
/// read views too (status/board/summary/doctor), not just status.
#[test]
fn home_as_file_errors_on_all_views() {
    let h = TempHome::new("homefile");
    let file_home = h.0.join("bukan-dir");
    std::fs::write(&file_home, "x").unwrap();
    for args in [
        vec!["status"],
        vec!["board"],
        vec!["kanban"],
        vec!["summary"],
        vec!["doctor"],
        vec!["agents"],
        vec!["task", "list"],
    ] {
        let out = run(&file_home, &args);
        assert_ne!(out.status.code(), Some(0), "{args:?} accepted file home");
        assert!(combined(&out).contains("not a directory"), "{args:?}: {}", combined(&out));
    }
}

/// QA-SEC-12: ANSI/control sequences in titles never reach the
/// terminal raw.
#[test]
fn ansi_in_titles_is_stripped_from_terminal_output() {
    let h = TempHome::new("ansi");
    init(&h.0);
    let evil = "\u{1b}[31mMERAH\u{1b}[0m\u{1b}]0;judul-jahat\u{7} biasa";
    ok(&h.0, &["task", "add", evil, "--assignee", "sweet"]);
    ok(&h.0, &["inbox", "add", evil]);
    for args in [vec!["task", "list"], vec!["board"], vec!["kanban"], vec!["inbox", "list"]] {
        let out = ok(&h.0, &args);
        assert!(!out.contains('\u{1b}'), "{args:?} leaked ESC: {out:?}");
        assert!(out.contains("MERAH"), "{args:?}: {out}");
        assert!(!out.contains("judul-jahat"), "{args:?} leaked OSC title: {out}");
    }
}

/// QA-SEC-11: atomic_write refuses symlinked targets; home is 0700
/// and state/tasks files 0600 on Unix.
#[cfg(unix)]
#[test]
fn symlink_target_refused_and_permissions_restricted() {
    use std::os::unix::fs::PermissionsExt;
    let h = TempHome::new("symlink");
    init(&h.0);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&h.0), 0o700, "home mode");
    assert_eq!(mode(&h.0.join("state.json")), 0o600, "state mode");
    assert_eq!(mode(&h.0.join("config.toml")), 0o600, "config mode");

    let outside = h.0.join("outside.txt");
    std::fs::write(&outside, "jangan ditimpa").unwrap();
    std::fs::remove_file(h.0.join("tasks.toml")).unwrap();
    std::os::unix::fs::symlink(&outside, h.0.join("tasks.toml")).unwrap();
    let out = run(&h.0, &["task", "add", "lewat symlink", "--assignee", "sweet"]);
    assert_ne!(out.status.code(), Some(0), "symlink write accepted");
    assert!(combined(&out).contains("symlink"), "{}", combined(&out));
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "jangan ditimpa");
}

/// QA-REL-09/10: state.json as a directory does not fail a mutation
/// that already persisted (warning instead), leaves no tmp files,
/// while `locus state` itself still fails.
#[test]
fn state_json_directory_warns_but_mutation_succeeds() {
    let h = TempHome::new("statedir");
    init(&h.0);
    std::fs::remove_file(h.0.join("state.json")).unwrap();
    std::fs::create_dir(h.0.join("state.json")).unwrap();
    let out = run(&h.0, &["task", "add", "tetap tersimpan", "--assignee", "sweet"]);
    assert!(out.status.success(), "mutation reported failed: {}", combined(&out));
    assert!(combined(&out).contains("warning"), "{}", combined(&out));
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.contains("tetap tersimpan"), "{list}");
    assert_ne!(code(&h.0, &["state"]), 0, "locus state must fail on state.json dir");
    let tmps: Vec<_> = std::fs::read_dir(&h.0)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .collect();
    assert!(tmps.is_empty(), "tmp files left behind: {tmps:?}");
}

/// QA-REL-06: read-only home — read commands still work and do not
/// fail on the mutation lock; doctor treats the DB as unavailable,
/// not BROKEN.
#[cfg(unix)]
#[test]
fn readonly_home_read_commands_still_work() {
    use std::os::unix::fs::PermissionsExt;
    let h = TempHome::new("readonly");
    init(&h.0);
    ok(&h.0, &["task", "add", "baca saja", "--assignee", "sweet"]);
    ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "catatan", "--body", "x"]);
    // Make everything read-only (files 0444, home 0555).
    for e in std::fs::read_dir(&h.0).unwrap().flatten() {
        let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o444));
    }
    std::fs::set_permissions(&h.0, std::fs::Permissions::from_mode(0o555)).unwrap();

    let list = ok(&h.0, &["task", "list"]);
    assert!(list.contains("baca saja"), "{list}");
    ok(&h.0, &["status"]);
    ok(&h.0, &["board"]);
    ok(&h.0, &["summary"]);
    ok(&h.0, &["agents"]);
    let doctor = run(&h.0, &["doctor"]);
    assert!(
        doctor.status.success(),
        "doctor failed on readonly home: {}",
        combined(&doctor)
    );
    assert!(!combined(&doctor).contains("BROKEN"), "{}", combined(&doctor));
}
