//! Regression audit-round-2 reviewer independen (QA-REV-01/03/05/06/07).
//! Fake engine = fault injection saja (catat argv / tidur), bukan bukti
//! kemampuan agentic. Data dummy; HOME terisolasi per test.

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
            "locus-qa-revcli-{tag}-{}-{n}-{nanos}",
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
    assert!(out.status.success(), "locus {args:?} gagal: {}", combined(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}
fn init(home: &Path) {
    ok(home, &["init"]);
}

/// Arahkan semua agent ke fake `codex`. Body fake menerima $FAKE_RECORD
/// (file catatan) dan $FAKE_SLEEP (detik tidur sebelum selesai, default 0);
/// probe --version/--help dijawab tanpa dicatat.
#[cfg(unix)]
fn fake_engine(home: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let cfg_path = home.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("engine = \"agy\"", "engine = \"codex\"")
        .replace("fallback_engines = [\"claude\"]", "fallback_engines = []");
    std::fs::write(&cfg_path, cfg).unwrap();
    let bin_dir = home.join("fakebin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("codex");
    std::fs::write(
        &fake,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'fake 1.0.0'; exit 0; fi\n\
         if [ \"$1\" = \"--help\" ]; then echo 'exec run --json --sandbox -s --print -p --output-format resume --continue'; exit 0; fi\n\
         printf '%s|%s|%s\\n' \"$$\" \"$(pwd)\" \"$*\" >> \"$FAKE_RECORD\"\n\
         sleep \"${FAKE_SLEEP:-0}\"\n\
         echo fake-engine-done\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let record = home.join("fake-record.txt");
    (bin_dir, record)
}

#[cfg(unix)]
fn launch_cmd(home: &Path, bin_dir: &Path, record: &Path, sleep: &str, args: &[&str]) -> Command {
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut cmd = locus(home, args);
    cmd.env("PATH", path_env)
        .env("FAKE_RECORD", record)
        .env("FAKE_SLEEP", sleep);
    cmd
}

#[cfg(unix)]
fn record_lines(record: &Path) -> Vec<String> {
    std::fs::read_to_string(record)
        .unwrap_or_default()
        .lines()
        .map(|l| l.to_string())
        .collect()
}

/// QA-REV-06: --timeout sebesar u64::MAX harus usage error (exit 2)
/// sebelum spawn, bukan panic overflow setelah engine jalan.
#[cfg(unix)]
#[test]
fn rev06_huge_timeout_is_usage_error_before_spawn() {
    let h = TempHome::new("rev06");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0);
    for bad in ["18446744073709551615", "86401"] {
        let out = launch_cmd(
            &h.0,
            &bin_dir,
            &record,
            "0",
            &[
                "launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "x",
                "--timeout", bad,
            ],
        )
        .output()
        .unwrap();
        assert_eq!(out.status.code(), Some(2), "--timeout {bad}: {}", combined(&out));
        assert!(combined(&out).contains("--timeout"), "{}", combined(&out));
        assert!(!combined(&out).contains("panic"), "{}", combined(&out));
    }
    assert!(record_lines(&record).is_empty(), "engine ter-spawn untuk timeout invalid");
    // Batas atas yang sah tetap jalan.
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &[
            "launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "x",
            "--timeout", "86400",
        ],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "timeout 86400 ditolak: {}", combined(&out));
    assert_eq!(record_lines(&record).len(), 1);
}

/// QA-REV-05: `tasks = "corrupt"` / `inbox = 42` (tipe salah) harus
/// error corrupt eksplisit di load + doctor BROKEN, dan file TIDAK
/// ditimpa oleh task/inbox add (dulu: dianggap kosong -> data loss).
#[test]
fn rev05_wrong_type_tasks_inbox_is_corrupt_and_not_overwritten() {
    let h = TempHome::new("rev05");
    init(&h.0);
    std::fs::write(h.0.join("tasks.toml"), "tasks = \"corrupt\"\n").unwrap();
    std::fs::write(h.0.join("inbox.toml"), "inbox = 42\n").unwrap();

    for args in [
        vec!["task", "list"],
        vec!["task", "add", "tugas baru"],
        vec!["inbox", "list"],
        vec!["inbox", "add", "keputusan baru"],
    ] {
        let out = run(&h.0, &args);
        assert_ne!(out.status.code(), Some(0), "{args:?} diterima: {}", combined(&out));
        assert!(
            combined(&out).contains("corrupt"),
            "{args:?} tanpa pesan corrupt: {}",
            combined(&out)
        );
    }
    // File utuh, tidak ditimpa.
    assert_eq!(
        std::fs::read_to_string(h.0.join("tasks.toml")).unwrap(),
        "tasks = \"corrupt\"\n"
    );
    assert_eq!(std::fs::read_to_string(h.0.join("inbox.toml")).unwrap(), "inbox = 42\n");

    // Doctor melaporkan BROKEN untuk keduanya dan exit nonzero.
    let out = run(&h.0, &["doctor"]);
    assert_ne!(out.status.code(), Some(0), "doctor ok padahal corrupt: {}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("tasks.toml") && text.contains("BROKEN"), "{text}");
    assert!(text.contains("inbox.toml") && text.contains("BROKEN"), "{text}");

    // Tipe salah di field dalam tabel juga corrupt, bukan default senyap.
    std::fs::write(
        h.0.join("tasks.toml"),
        "[[tasks]]\nid = \"t-1\"\ntitle = \"x\"\nstatus = 42\n",
    )
    .unwrap();
    let out = run(&h.0, &["task", "list"]);
    assert_ne!(out.status.code(), Some(0), "status=42 diterima: {}", combined(&out));
    assert!(combined(&out).contains("corrupt"), "{}", combined(&out));
}

/// QA-REV-01: launch interaktif normal tetap jalan dengan stdio inherit
/// (output engine terlihat), dan kill -9 locus interaktif membunuh
/// engine (dulu: orphan PPID=1, slot cap bebas).
#[cfg(unix)]
#[test]
fn rev01_interactive_engine_dies_with_locus() {
    let h = TempHome::new("rev01");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0);

    // Interaktif normal: selesai, output inherit terlihat.
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &["launch", "--agent", "sweet", "--approve"],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "interaktif normal gagal: {}", combined(&out));
    assert!(combined(&out).contains("fake-engine-done"), "{}", combined(&out));
    assert_eq!(record_lines(&record).len(), 1);

    // Interaktif tidur lama; kill -9 locus di tengah.
    let mut locus_child = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "60",
        &["launch", "--agent", "sweet", "--approve"],
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let engine_pid: u32 = {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let lines = record_lines(&record);
            if lines.len() >= 2 {
                break lines[1].split('|').next().unwrap().parse().unwrap();
            }
            assert!(std::time::Instant::now() < deadline, "engine interaktif tidak start");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let alive = |pid: u32| std::path::Path::new(&format!("/proc/{pid}")).exists();
    assert!(alive(engine_pid), "engine harus hidup sebelum kill");
    let killed = Command::new("kill")
        .args(["-9", &locus_child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let _ = locus_child.wait();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while alive(engine_pid) {
        assert!(
            std::time::Instant::now() < deadline,
            "engine interaktif {engine_pid} orphan setelah locus kill -9"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Slot worker bebas lagi (flock dilepas kernel).
    let status = ok(&h.0, &["status"]);
    assert!(status.contains("workers: 0/2"), "status setelah kill: {status}");
}
