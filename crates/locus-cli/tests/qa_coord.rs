//! Qual round 2: messaging CLI + coordinator loop + memory trust.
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
            "locus-qa-coord-{tag}-{}-{n}-{nanos}",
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
fn run(home: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_locus"));
    cmd.arg("--home").arg(home).args(args);
    cmd.env_remove("LOCUS_HOME");
    cmd.stdin(Stdio::null());
    cmd.output().unwrap()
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

#[test]
fn message_visibility_coordinator_semua_worker_terbatas() {
    let h = TempHome::new("msg");
    ok(&h.0, &["init"]);
    ok(&h.0, &["message", "send", "--from", "sweet", "--to", "suro", "--body", "rahasia duo"]);
    ok(&h.0, &["message", "send", "--from", "suro", "--to", "shared", "--body", "pengumuman"]);
    let coord = ok(&h.0, &["message", "list", "--as", "coordinator"]);
    assert!(coord.contains("rahasia duo") && coord.contains("pengumuman"), "{coord}");
    let dipan = ok(&h.0, &["message", "list", "--as", "dipan"]);
    assert!(!dipan.contains("rahasia duo"), "{dipan}");
    assert!(dipan.contains("pengumuman"), "{dipan}");
    assert_ne!(code(&h.0, &["message", "send", "--from", "nobody", "--to", "suro", "--body", "x"]), 0);
    assert_ne!(code(&h.0, &["message", "list"]), 0);
}

#[test]
fn coordinate_routing_cap_dan_dry_run() {
    let h = TempHome::new("coord");
    ok(&h.0, &["init"]);
    ok(&h.0, &["task", "add", "perbaiki software engineering bug"]);
    ok(&h.0, &["task", "add", "deep research paper"]);
    ok(&h.0, &["task", "add", "tugas ketiga design"]);
    let dry = ok(&h.0, &["coordinate", "--dry-run"]);
    assert!(dry.contains("[dry-run]"), "{dry}");
    let list = ok(&h.0, &["task", "list"]);
    assert!(!list.contains("in_progress"), "dry-run tidak menyimpan: {list}");
    let out = ok(&h.0, &["coordinate"]);
    assert!(out.contains("t-1 -> sweet"), "{out}");
    assert!(out.contains("t-2 -> alexandra"), "{out}");
    // Cap 2: tugas ketiga tetap todo.
    assert!(!out.contains("t-3 ->"), "{out}");
    let msgs = ok(&h.0, &["message", "list", "--as", "sweet"]);
    assert!(msgs.contains("assignment: t-1"), "{msgs}");
    // Pass kedua: cap penuh, tidak ada routing baru.
    let again = ok(&h.0, &["coordinate"]);
    assert!(again.contains("nothing to route"), "{again}");
}

#[test]
fn memory_add_trust_default_agent_user_butuh_yes() {
    let h = TempHome::new("trust");
    ok(&h.0, &["init"]);
    let out = ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "a", "--body", "b"]);
    assert!(out.contains("trust=agent"), "{out}");
    assert_ne!(
        code(&h.0, &["memory", "add", "--namespace", "shared", "--title", "c", "--body", "d", "--trust", "user"]),
        0
    );
    let out = ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "c", "--body", "d", "--trust", "user", "--yes"]);
    assert!(out.contains("trust=user"), "{out}");
    assert_ne!(
        code(&h.0, &["memory", "add", "--namespace", "shared", "--title", "e", "--body", "f", "--trust", "bogus"]),
        0
    );
}
