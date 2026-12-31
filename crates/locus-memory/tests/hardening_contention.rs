//! Hardening wave 2: SQLite contention and backup/restore behavior.
//!
//! Semantics under test (from `MemoryStore::open`): WAL journal,
//! `busy_timeout = 5000ms`, `synchronous = NORMAL`. Concurrent writers
//! on separate connections — threads or processes — must therefore
//! serialize inside SQLite: every committed `add` lands, no corruption,
//! no `SQLITE_BUSY` escaping to callers at this scale. If busy errors
//! ever do escape, these tests fail loudly instead of retrying around
//! them, because the busy timeout is the crate's stated guarantee.
//!
//! Encrypted backup: `age` is an external CLI. When it (and
//! `age-keygen`) is present, the recipient/identity round-trip runs for
//! real. When absent, the test asserts the documented failure mode —
//! `EncryptedBackupUnavailable`, no destination file created — rather
//! than silently skipping. Plain backup/restore runs either way.

use locus_memory::{age_available, MemoryError, MemoryStore, NewEntry, Trust};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;

// -------------------------------------------------------------- temp dirs

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "locus-hardening-{tag}-{}-{n}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn entry(title: String, body: String) -> NewEntry {
    NewEntry::new(
        "shared",
        title,
        body,
        "hardening-test",
        "wave2",
        Trust::User,
    )
}

// ------------------------------------------------------- thread contention

#[test]
fn concurrent_thread_writers_lose_nothing() {
    const THREADS: usize = 8;
    const PER_THREAD: usize = 25;
    let dir = TempDir::new("threads");
    let db = dir.join("memory.db");
    // Create schema up front so the race is about writes, not DDL.
    drop(MemoryStore::open(&db).unwrap());

    let barrier = Barrier::new(THREADS);
    let errors: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..THREADS)
            .map(|t| {
                let db = &db;
                let barrier = &barrier;
                scope.spawn(move || {
                    let mut errs = Vec::new();
                    let store = match MemoryStore::open(db) {
                        Ok(s) => s,
                        Err(e) => return vec![format!("thread {t} open: {e}")],
                    };
                    barrier.wait();
                    for i in 0..PER_THREAD {
                        let title = format!("thread-{t}-entry-{i}");
                        // ~1 KiB body widens the write window.
                        let body = format!("contention marker {t} {i} {}", "x".repeat(1024));
                        if let Err(e) = store.add(&entry(title, body)) {
                            errs.push(format!("thread {t} add {i}: {e}"));
                        }
                    }
                    errs
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(errors.is_empty(), "concurrent adds failed: {errors:?}");

    let store = MemoryStore::open(&db).unwrap();
    store.integrity_check().unwrap();
    assert_eq!(store.count(None).unwrap(), THREADS * PER_THREAD);
    // FTS index kept up with every writer.
    let hits = store.search("contention", &["shared"], 50).unwrap();
    assert_eq!(hits.len(), 50, "search limit should be saturated");
}

#[test]
fn concurrent_same_title_updates_converge() {
    const THREADS: usize = 8;
    const ROUNDS: usize = 20;
    let dir = TempDir::new("same-title");
    let db = dir.join("memory.db");
    drop(MemoryStore::open(&db).unwrap());

    let barrier = Barrier::new(THREADS);
    let (errors, _ids): (Vec<String>, Vec<i64>) = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..THREADS)
            .map(|t| {
                let db = &db;
                let barrier = &barrier;
                scope.spawn(move || {
                    let mut errs = Vec::new();
                    let mut ids = Vec::new();
                    let store = MemoryStore::open(db).unwrap();
                    barrier.wait();
                    for i in 0..ROUNDS {
                        match store.add(&entry(
                            "contested title".to_string(),
                            format!("body from thread {t} round {i}"),
                        )) {
                            Ok(outcome) => ids.push(outcome.id),
                            Err(e) => errs.push(format!("thread {t} round {i}: {e}")),
                        }
                    }
                    (errs, ids)
                })
            })
            .collect();
        let mut errors = Vec::new();
        let mut ids = Vec::new();
        for h in handles {
            let (e, i) = h.join().unwrap();
            errors.extend(e);
            ids.extend(i);
        }
        (errors, ids)
    });
    assert!(errors.is_empty(), "same-title adds failed: {errors:?}");

    let store = MemoryStore::open(&db).unwrap();
    store.integrity_check().unwrap();
    assert_eq!(
        store.count(None).unwrap(),
        1,
        "same (namespace, title) must converge to one row"
    );
    let hits = store.search("contested", &["shared"], 10).unwrap();
    assert_eq!(hits.len(), 1);
    let winner = &hits[0].entry;
    assert!(
        winner.body.starts_with("body from thread "),
        "surviving body is not one of the writers': {:?}",
        winner.body
    );
    // KNOWN BUG (docs/research/hardening-wave2.md): add() SELECTs, then
    // upserts, then reports last_insert_rowid() when the SELECT saw no
    // row. A writer that loses the insert race therefore gets id 0 (and
    // created=true) for a row another connection created. Returned-id
    // correctness under this race is deliberately not asserted until
    // add() is fixed (e.g. INSERT ... RETURNING id); what is asserted
    // is convergence: one row, intact, holding some writer's body.
}

// ------------------------------------------------------ process contention

const CHILD_DB_ENV: &str = "LOCUS_HARDENING_CHILD_DB";
const CHILD_PREFIX_ENV: &str = "LOCUS_HARDENING_CHILD_PREFIX";
const CHILD_COUNT: usize = 25;

/// Parent spawns this same test binary with the env vars set; the child
/// invocation writes and returns without spawning anything itself.
#[test]
fn concurrent_process_writers_lose_nothing() {
    if let Ok(db) = std::env::var(CHILD_DB_ENV) {
        let prefix = std::env::var(CHILD_PREFIX_ENV).unwrap();
        let store = MemoryStore::open(&db).unwrap();
        for i in 0..CHILD_COUNT {
            store
                .add(&entry(
                    format!("{prefix}-entry-{i}"),
                    format!("process contention {prefix} {i} {}", "y".repeat(1024)),
                ))
                .unwrap();
        }
        return;
    }

    const PROCESSES: usize = 4;
    let dir = TempDir::new("processes");
    let db = dir.join("memory.db");
    drop(MemoryStore::open(&db).unwrap());

    let exe = std::env::current_exe().unwrap();
    let children: Vec<_> = (0..PROCESSES)
        .map(|p| {
            std::process::Command::new(&exe)
                .args([
                    "--exact",
                    "concurrent_process_writers_lose_nothing",
                    "--nocapture",
                ])
                .env(CHILD_DB_ENV, &db)
                .env(CHILD_PREFIX_ENV, format!("proc-{p}"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for (p, child) in children.into_iter().enumerate() {
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "writer process {p} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let store = MemoryStore::open(&db).unwrap();
    store.integrity_check().unwrap();
    assert_eq!(store.count(None).unwrap(), PROCESSES * CHILD_COUNT);
}

// ------------------------------------------------------------- backup/age

fn seeded_store(db: &Path) -> MemoryStore {
    let store = MemoryStore::open(db).unwrap();
    store
        .add(&entry(
            "backup marker".to_string(),
            "plaintext-marker-that-must-not-leak".to_string(),
        ))
        .unwrap();
    store
        .add(&entry(
            "second entry".to_string(),
            "another body".to_string(),
        ))
        .unwrap();
    store
}

#[test]
fn plain_backup_restore_round_trip_and_guards() {
    let dir = TempDir::new("backup");
    let store = seeded_store(&dir.join("memory.db"));
    let backup = dir.join("backup.db");
    store.backup_to(&backup).unwrap();

    // Backups never silently overwrite.
    match store.backup_to(&backup) {
        Err(MemoryError::BackupExists(_)) => {}
        other => panic!("expected BackupExists, got {other:?}"),
    }
    drop(store);

    // Restore into a store that has diverged; backup content wins.
    let mut restored = MemoryStore::open(dir.join("other.db")).unwrap();
    restored
        .add(&entry("divergent".to_string(), "not in backup".to_string()))
        .unwrap();
    restored.restore_from(&backup).unwrap();
    restored.integrity_check().unwrap();
    assert_eq!(restored.count(None).unwrap(), 2);
    let hits = restored
        .search("plaintext-marker", &["shared"], 10)
        .unwrap();
    assert_eq!(hits.len(), 1);

    // A corrupt restore source is rejected and the live DB is untouched.
    let garbage = dir.join("garbage.db");
    std::fs::write(&garbage, b"this is not sqlite at all").unwrap();
    assert!(restored.restore_from(&garbage).is_err());
    restored.integrity_check().unwrap();
    assert_eq!(restored.count(None).unwrap(), 2);
}

#[test]
fn encrypted_backup_age_round_trip_or_documented_unavailable() {
    let dir = TempDir::new("age");
    let store = seeded_store(&dir.join("memory.db"));
    let dest = dir.join("backup.db.age");

    if !age_available() {
        // Documented failure mode: typed error, no partial destination,
        // and the plain-backup fallback still works.
        match store.backup_encrypted_to_recipient(
            &dest,
            "age1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
        ) {
            Err(MemoryError::EncryptedBackupUnavailable(_)) => {}
            other => panic!("expected EncryptedBackupUnavailable, got {other:?}"),
        }
        assert!(!dest.exists(), "failed encrypted backup left a file");
        eprintln!("age not on PATH: asserted EncryptedBackupUnavailable path");
        return;
    }

    // age is present: real round-trip. Identity generation needs
    // age-keygen, which ships with age; without it we cannot mint a
    // recipient, so say so instead of faking one.
    let identity = dir.join("identity.txt");
    let keygen = std::process::Command::new("age-keygen")
        .arg("-o")
        .arg(&identity)
        .output();
    let keygen = match keygen {
        Ok(out) if out.status.success() => out,
        other => {
            eprintln!("age present but age-keygen unusable ({other:?}); skipping round-trip");
            return;
        }
    };
    let stderr = String::from_utf8_lossy(&keygen.stderr);
    let recipient = stderr
        .split_whitespace()
        .find(|w| w.starts_with("age1"))
        .expect("age-keygen stderr should name the public key")
        .to_string();

    store
        .backup_encrypted_to_recipient(&dest, &recipient)
        .unwrap();
    let ciphertext = std::fs::read(&dest).unwrap();
    assert!(
        ciphertext.starts_with(b"age-encryption.org"),
        "destination is not an age file"
    );
    assert!(
        !ciphertext
            .windows(b"plaintext-marker".len())
            .any(|w| w == b"plaintext-marker"),
        "plaintext marker leaked into ciphertext"
    );
    drop(store);

    let mut restored = MemoryStore::open(dir.join("restored.db")).unwrap();
    restored
        .restore_encrypted_with_identity(&dest, &identity)
        .unwrap();
    restored.integrity_check().unwrap();
    assert_eq!(restored.count(None).unwrap(), 2);
    let hits = restored
        .search("plaintext-marker", &["shared"], 10)
        .unwrap();
    assert_eq!(hits.len(), 1);
}
