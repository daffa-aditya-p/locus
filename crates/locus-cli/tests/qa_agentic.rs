//! QA agentic/UX regression tests (real-user flow findings).
//! Mock engine here is fault injection only (cap/liveness), never
//! evidence of agentic capability.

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
            "locus-qa-agentic-{tag}-{}-{n}-{nanos}",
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
fn code(home: &Path, args: &[&str]) -> i32 {
    run(home, args).status.code().unwrap_or(-1)
}
fn init(home: &Path) {
    ok(home, &["init"]);
}

/// QA-AG-02: extra positional args must not be silently ignored.
#[test]
fn extra_positionals_are_usage_errors() {
    let h = TempHome::new("extra");
    init(&h.0);
    ok(&h.0, &["task", "add", "kerja", "--assignee", "sweet"]);
    ok(&h.0, &["inbox", "add", "tanya", "--agent", "sweet"]);
    assert_eq!(code(&h.0, &["task", "done", "t-1", "t-999", "--summary", "x"]), 2);
    assert_eq!(code(&h.0, &["task", "cancel", "t-1", "extra"]), 2);
    assert_eq!(code(&h.0, &["inbox", "resolve", "i-1", "extra"]), 2);
    assert_eq!(code(&h.0, &["memory", "export-core", "sweet", "extra"]), 2);
    let backup = h.0.join("b.db");
    assert_eq!(
        code(&h.0, &["memory", "backup", backup.to_str().unwrap(), "extra"]),
        2
    );
    assert!(!backup.exists(), "rejected backup must not write a file");
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.contains("todo"), "task mutated by rejected cmd: {list}");
    let out = Command::new(env!("CARGO_BIN_EXE_locus"))
        .args(["version", "extra"])
        .env_remove("LOCUS_HOME")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

/// QA-AG-03: duplicate value flags silently last-wins.
#[test]
fn duplicate_value_flags_are_usage_errors() {
    let h = TempHome::new("dupflag");
    init(&h.0);
    assert_eq!(
        code(
            &h.0,
            &["task", "add", "x", "--assignee", "sweet", "--assignee", "suro"]
        ),
        2
    );
    assert!(ok(&h.0, &["task", "list"]).contains("no tasks"));
}

/// QA-AG-04: memory namespaces for unknown agents / unknown prefixes
/// must be rejected; export-core of unknown agent must not succeed.
#[test]
fn memory_unknown_agent_namespace_rejected() {
    let h = TempHome::new("memns");
    init(&h.0);
    assert_ne!(
        code(&h.0, &["memory", "add", "--namespace", "agent:nobody", "--title", "x", "--body", "y"]),
        0
    );
    assert_ne!(
        code(&h.0, &["memory", "add", "--namespace", "nobody", "--title", "x", "--body", "y"]),
        0
    );
    assert_ne!(
        code(&h.0, &["memory", "add", "--namespace", "bogus:thing", "--title", "x", "--body", "y"]),
        0
    );
    assert_ne!(code(&h.0, &["memory", "export-core", "nobody"]), 0);
    ok(&h.0, &["memory", "add", "--namespace", "agent:sweet", "--title", "x", "--body", "y"]);
    ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "x2", "--body", "y"]);
    ok(&h.0, &["memory", "add", "--namespace", "workspace:uji", "--title", "x3", "--body", "y"]);
    ok(&h.0, &["memory", "export-core", "sweet"]);
}

/// QA-AG-05: read-only memory search before init creates nothing.
#[test]
fn memory_search_before_init_creates_nothing() {
    let h = TempHome::new("preinit");
    let home = h.0.join("belum-init");
    let out = ok(&home, &["memory", "search", "apa", "--all-namespaces"]);
    assert!(out.contains("no matches"), "{out}");
    assert!(!home.exists(), "search created {}", home.display());
}

/// QA-AG-06: `--home` without value / empty, home-is-a-file.
#[test]
fn home_argument_errors_are_clear() {
    let bin = env!("CARGO_BIN_EXE_locus");
    let out = Command::new(bin).arg("--home").env_remove("LOCUS_HOME").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--home requires"), "stderr: {err}");
    let out = Command::new(bin)
        .args(["--home=", "status"])
        .env_remove("LOCUS_HOME")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "empty --home= accepted");
    let h = TempHome::new("homefile");
    let file_home = h.0.join("file-bukan-dir");
    std::fs::write(&file_home, "x").unwrap();
    assert_ne!(code(&file_home, &["status"]), 0);
    assert_ne!(code(&file_home, &["task", "list"]), 0);
}

/// QA-AG-01 (unix): launch enforces max 2 concurrent workers and
/// status/agents report live launches. Fault injection only.
#[cfg(unix)]
#[test]
fn launch_enforces_worker_cap_and_status_is_live() {
    use std::os::unix::fs::PermissionsExt;
    let h = TempHome::new("cap");
    init(&h.0);
    let cfg_path = h.0.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("engine = \"agy\"", "engine = \"codex\"");
    std::fs::write(&cfg_path, cfg).unwrap();
    let bin_dir = h.0.join("fakebin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("codex");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'codex-cli 0.0.0-fake'; exit 0; fi\nsleep 6\necho done\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path_env = format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap_or_default());
    let spawn_launch = |agent: &str| {
        locus(&h.0, &["launch", "--agent", agent, "--approve", "--headless", "--prompt", "kerja", "--timeout", "20"])
            .env("PATH", &path_env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut a = spawn_launch("sweet");
    let mut b = spawn_launch("suro");
    let mut live = String::new();
    for _ in 0..50 {
        live = ok(&h.0, &["status"]);
        if live.contains("workers: 2/2") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(live.contains("workers: 2/2"), "status during 2 launches: {live}");
    let agents = ok(&h.0, &["agents"]);
    assert!(
        agents.lines().any(|l| l.starts_with("sweet") && l.contains("working")),
        "agents during launch: {agents}"
    );
    let third = locus(
        &h.0,
        &["launch", "--agent", "alexandra", "--approve", "--headless", "--prompt", "kerja", "--timeout", "20"],
    )
    .env("PATH", &path_env)
    .output()
    .unwrap();
    assert_ne!(third.status.code(), Some(0), "third worker launch accepted");
    let err = String::from_utf8_lossy(&third.stderr);
    assert!(err.contains("worker"), "cap error unclear: {err}");
    let coord = locus(
        &h.0,
        &["launch", "--agent", "coordinator", "--approve", "--headless", "--prompt", "koordinasi", "--timeout", "20"],
    )
    .env("PATH", &path_env)
    .output()
    .unwrap();
    assert!(
        coord.status.success(),
        "coordinator blocked by worker cap: {}",
        String::from_utf8_lossy(&coord.stderr)
    );
    assert!(a.wait().unwrap().success());
    assert!(b.wait().unwrap().success());
    let after = ok(&h.0, &["status"]);
    assert!(after.contains("workers: 0/2"), "status after launches: {after}");
}
