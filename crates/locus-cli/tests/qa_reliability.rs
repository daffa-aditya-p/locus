//! QA reliability (wave QA relperf): corrupt state, invalid restore,
//! missing external tools, stale/killed lock holders, age backup.
//!
//! These tests pin the *good* failure behaviour verified against the
//! release binary: clear nonzero exits, no panics, corrupt files left
//! untouched for manual repair, invalid restores never touching the
//! current database. Known-bad behaviours found by the same QA pass
//! (non-atomic restore copy, orphaned engine on SIGTERM, ...) are
//! reported in docs/reports/qa-relperf-measurements.md, not encoded
//! here as expected behaviour.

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
            "locus-qa-rel-{tag}-{}-{n}-{nanos}",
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
    // Isolated HOME so engine fallback locations (~/.local/bin/agy)
    // and gh config never leak in from the developer machine.
    cmd.env("HOME", home.join("userhome"));
    cmd
}

fn run(home: &Path, args: &[&str]) -> Output {
    locus(home, args)
        .output()
        .unwrap_or_else(|e| panic!("spawn locus {args:?}: {e}"))
}

fn run_ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "locus {args:?} failed ({})\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn assert_fails_cleanly(home: &Path, args: &[&str], needle: &str) -> String {
    let out = run(home, args);
    let text = combined(&out);
    assert!(
        !out.status.success(),
        "locus {args:?} unexpectedly succeeded:\n{text}"
    );
    assert!(
        !text.to_lowercase().contains("panic"),
        "locus {args:?} panicked:\n{text}"
    );
    assert!(
        text.contains(needle),
        "locus {args:?} output missing {needle:?}:\n{text}"
    );
    text
}

fn seeded_home(tag: &str) -> TempHome {
    let home = TempHome::new(tag);
    std::fs::create_dir_all(home.0.join("userhome")).unwrap();
    run_ok(&home.0, &["init"]);
    run_ok(&home.0, &["task", "add", "seed task"]);
    run_ok(
        &home.0,
        &[
            "memory",
            "add",
            "--namespace",
            "global",
            "--title",
            "Seed",
            "--body",
            "seedbody zebra",
        ],
    );
    home
}

#[test]
fn corrupt_config_and_tasks_fail_loudly_and_are_not_overwritten() {
    let home = seeded_home("corrupt-config");
    let cfg = home.0.join("config.toml");
    std::fs::write(&cfg, "[[[ bukan toml = =\n").unwrap();
    assert_fails_cleanly(&home.0, &["doctor"], "BROKEN");
    assert_fails_cleanly(&home.0, &["status"], "config.toml");
    assert_fails_cleanly(&home.0, &["init"], "config.toml");
    assert_eq!(
        std::fs::read_to_string(&cfg).unwrap(),
        "[[[ bukan toml = =\n",
        "corrupt config must be left for manual repair, never reset"
    );

    let home = seeded_home("corrupt-tasks");
    let tasks = home.0.join("tasks.toml");
    std::fs::write(&tasks, "[[tasks]\nid = \n").unwrap();
    assert_fails_cleanly(&home.0, &["task", "list"], "tasks.toml");
    assert_fails_cleanly(&home.0, &["task", "add", "baru"], "tasks.toml");
    assert_eq!(std::fs::read_to_string(&tasks).unwrap(), "[[tasks]\nid = \n");
}

#[test]
fn corrupt_state_json_is_reported_and_regenerated() {
    let home = seeded_home("corrupt-state");
    std::fs::write(home.0.join("state.json"), "{bukan json").unwrap();
    // Reads degrade honestly (no live state), never panic.
    let status = run_ok(&home.0, &["status"]);
    assert!(status.contains("no fresh state") && status.contains("corrupt"), "{status}");
    let doctor = run(&home.0, &["doctor"]);
    assert!(combined(&doctor).contains("state.json  unavailable"));
    // `locus state` regenerates a valid snapshot.
    run_ok(&home.0, &["state"]);
    let text = std::fs::read_to_string(home.0.join("state.json")).unwrap();
    assert!(text.contains("\"schema_version\": 1"), "{text}");
    assert!(run_ok(&home.0, &["task", "list"]).contains("seed task"));
}

#[test]
fn corrupt_memory_db_is_broken_not_silently_reset() {
    let home = seeded_home("corrupt-db");
    let db = home.0.join("memory.db");
    let garbage = b"BUKAN SQLITE".repeat(200);
    std::fs::write(&db, &garbage).unwrap();
    assert_fails_cleanly(&home.0, &["doctor"], "BROKEN");
    assert_fails_cleanly(&home.0, &["memory", "search", "zebra", "--all-namespaces"], "memory");
    assert_eq!(
        std::fs::read(&db).unwrap(),
        garbage,
        "corrupt memory.db must not be silently reinitialized"
    );
}

#[test]
fn invalid_restore_never_touches_current_entries() {
    let home = seeded_home("restore-invalid");
    let backup = home.0.join("good.db");
    run_ok(&home.0, &["memory", "backup", backup.to_str().unwrap()]);
    // Backups never silently overwrite.
    assert_fails_cleanly(
        &home.0,
        &["memory", "backup", backup.to_str().unwrap()],
        "already exists",
    );
    run_ok(
        &home.0,
        &[
            "memory",
            "add",
            "--namespace",
            "global",
            "--title",
            "Jaga",
            "--body",
            "jaga wombat",
        ],
    );
    let garbage = home.0.join("garbage.db");
    std::fs::write(&garbage, b"BUKAN SQLITE".repeat(100)).unwrap();
    let truncated = home.0.join("truncated.db");
    let good = std::fs::read(&backup).unwrap();
    std::fs::write(&truncated, &good[..good.len().min(2000)]).unwrap();
    for src in [&garbage, &truncated, &home.0.join("tidak-ada.db")] {
        let out = run(&home.0, &["memory", "restore", src.to_str().unwrap(), "--yes"]);
        assert!(!out.status.success(), "restore {src:?} must fail");
        assert!(
            run_ok(&home.0, &["memory", "search", "wombat", "--all-namespaces"]).contains("Jaga"),
            "current entries lost after invalid restore from {src:?}"
        );
    }
    // Restoring the database onto itself is refused too.
    let self_db = home.0.join("memory.db");
    assert_fails_cleanly(
        &home.0,
        &["memory", "restore", self_db.to_str().unwrap(), "--yes"],
        "current database",
    );
}

#[test]
fn home_is_a_file_and_config_is_a_dir_error_cleanly() {
    let dir = TempHome::new("home-file");
    let file_home = dir.0.join("afile");
    std::fs::write(&file_home, "x").unwrap();
    for args in [&["init"][..], &["task", "add", "x"][..], &["state"][..]] {
        let out = run(&file_home, args);
        assert!(!out.status.success(), "locus {args:?} on file-home");
        assert!(!combined(&out).to_lowercase().contains("panic"));
    }

    let home = seeded_home("config-dir");
    std::fs::remove_file(home.0.join("config.toml")).unwrap();
    std::fs::create_dir(home.0.join("config.toml")).unwrap();
    assert_fails_cleanly(&home.0, &["doctor"], "BROKEN");
    assert_fails_cleanly(&home.0, &["status"], "config.toml");
}

#[test]
fn empty_path_doctor_github_launch_degrade_gracefully() {
    let home = seeded_home("empty-path");
    let doctor = locus(&home.0, &["doctor"]).env("PATH", "").output().unwrap();
    assert!(
        doctor.status.success(),
        "doctor with empty PATH: {}",
        combined(&doctor)
    );
    assert!(combined(&doctor).contains("unavailable"));

    let github = locus(&home.0, &["github", "--repo", "daffa-aditya-p/locus"])
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(!github.status.success());
    assert!(combined(&github).contains("unavailable"));

    let launch = locus(
        &home.0,
        &["launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "halo"],
    )
    .env("PATH", "")
    .output()
    .unwrap();
    assert!(!launch.status.success());
    assert!(!combined(&launch).to_lowercase().contains("panic"));
}

/// Unix flock: a lock file left by a dead holder (or with garbage
/// contents) must not wedge the next mutating command, and killing a
/// process that is *waiting* on the lock must not wedge it either.
#[cfg(unix)]
#[test]
fn stale_and_killed_lock_waiter_do_not_wedge_home() {
    use std::os::unix::io::AsRawFd;
    extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    const LOCK_UN: i32 = 8;

    let home = seeded_home("lock");
    let lock_path = home.0.join(".locus.lock");
    std::fs::write(&lock_path, "999999\n").unwrap();
    let started = std::time::Instant::now();
    run_ok(&home.0, &["state"]);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    std::fs::write(&lock_path, "bukan pid sama sekali\n").unwrap();
    run_ok(&home.0, &["state"]);

    let lock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    // SAFETY: plain libc flock on an fd this process owns.
    assert_eq!(unsafe { flock(lock_file.as_raw_fd(), LOCK_EX | LOCK_NB) }, 0);
    let mut waiter = locus(&home.0, &["task", "add", "waiter"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(waiter.try_wait().unwrap().is_none(), "waiter should block");
    waiter.kill().unwrap();
    waiter.wait().unwrap();
    // SAFETY: releasing our own lock.
    assert_eq!(unsafe { flock(lock_file.as_raw_fd(), LOCK_UN) }, 0);
    drop(lock_file);
    let started = std::time::Instant::now();
    run_ok(&home.0, &["task", "add", "after killed waiter"]);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

/// Real `age` round-trip through the locus-memory API (the CLI does
/// not expose encrypted backup yet). Skipped when age/age-keygen are
/// not on PATH — that absence is itself covered by doctor tests.
#[test]
fn age_encrypted_backup_roundtrip_and_wrong_identity() {
    if !locus_memory::age_available() {
        eprintln!("skipping: age not on PATH");
        return;
    }
    let dir = TempHome::new("age");
    let keygen = |name: &str| -> Option<(PathBuf, String)> {
        let identity = dir.0.join(name);
        let out = Command::new("age-keygen")
            .arg("-o")
            .arg(&identity)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = std::fs::read_to_string(&identity).ok()?;
        let recipient = text
            .lines()
            .find_map(|l| l.strip_prefix("# public key: "))?
            .trim()
            .to_string();
        Some((identity, recipient))
    };
    let Some((identity, recipient)) = keygen("identity.txt") else {
        eprintln!("skipping: age-keygen unavailable");
        return;
    };
    let (wrong_identity, _) = keygen("wrong.txt").expect("second keygen");

    let db = dir.0.join("memory.db");
    let store = locus_memory::MemoryStore::open(&db).unwrap();
    store
        .add(&locus_memory::NewEntry::new(
            "global",
            "Rahasia",
            "isi zebra terenkripsi",
            "qa",
            "qa-reliability",
            locus_memory::Trust::User,
        ))
        .unwrap();
    let encrypted = dir.0.join("backup.db.age");
    store
        .backup_encrypted_to_recipient(&encrypted, &recipient)
        .unwrap();
    drop(store);
    let ciphertext = std::fs::read(&encrypted).unwrap();
    assert!(
        !ciphertext.windows(5).any(|w| w == b"zebra"),
        "plaintext leaked into encrypted backup"
    );

    let db2 = dir.0.join("restored.db");
    let mut store2 = locus_memory::MemoryStore::open(&db2).unwrap();
    store2
        .restore_encrypted_with_identity(&encrypted, &identity)
        .unwrap();
    assert_eq!(store2.count(None).unwrap(), 1);
    assert_eq!(store2.search("zebra", &["global"], 10).unwrap().len(), 1);

    // Wrong identity and truncated ciphertext fail, current data intact.
    assert!(store2
        .restore_encrypted_with_identity(&encrypted, &wrong_identity)
        .is_err());
    let truncated = dir.0.join("truncated.age");
    std::fs::write(&truncated, &ciphertext[..ciphertext.len() / 2]).unwrap();
    assert!(store2
        .restore_encrypted_with_identity(&truncated, &identity)
        .is_err());
    assert_eq!(store2.count(None).unwrap(), 1);
}
