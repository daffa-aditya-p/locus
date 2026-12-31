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
         printf '%s|%s\\n' \"$(pwd)\" \"$*\" >> \"$FAKE_RECORD\"\n\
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

    for agent in ["sweet", "michie"] {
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
