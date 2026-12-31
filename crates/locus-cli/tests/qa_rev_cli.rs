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
         { printf '%s|%s|' \"$$\" \"$(pwd)\"; printf '%s' \"$*\" | tr '\\n' ' '; printf '\\n'; } >> \"$FAKE_RECORD\"\n\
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
        .env("FAKE_SLEEP", sleep)
        .env("LOCUS_ENGINE_ENV_PASSTHROUGH", "FAKE_RECORD,FAKE_SLEEP");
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
    // kill(pid, 0) via process_exists: /proc tidak ada di macOS.
    let alive = locus_engine::process_exists;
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

#[cfg(unix)]
fn wait_record_lines(record: &Path, n: usize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while record_lines(record).len() < n {
        assert!(std::time::Instant::now() < deadline, "fake engine tidak start ({n})");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// QA-REV-03 arah 1: 2 task in_progress -> launch worker ketiga
/// (tanpa --task maupun --task todo) ditolak; launch --task yang
/// sudah in_progress = worker yang sama, boleh; koordinator exempt.
#[cfg(unix)]
#[test]
fn rev03_in_progress_tasks_block_third_launch() {
    let h = TempHome::new("rev03a");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0);
    ok(&h.0, &["task", "add", "satu", "--assignee", "sweet"]);
    ok(&h.0, &["task", "add", "dua", "--assignee", "suro"]);
    ok(&h.0, &["task", "add", "tiga", "--assignee", "alexandra"]);
    ok(&h.0, &["task", "start", "t-1"]);
    ok(&h.0, &["task", "start", "t-2"]);

    for args in [
        vec!["launch", "--agent", "alexandra", "--approve", "--headless", "--prompt", "x"],
        vec![
            "launch", "--agent", "alexandra", "--approve", "--task", "t-3", "--headless",
            "--prompt", "x",
        ],
    ] {
        let out = launch_cmd(&h.0, &bin_dir, &record, "0", &args).output().unwrap();
        assert_ne!(out.status.code(), Some(0), "{args:?} diterima: {}", combined(&out));
        assert!(combined(&out).contains("worker cap"), "{args:?}: {}", combined(&out));
    }
    assert!(record_lines(&record).is_empty(), "launch ketiga ter-spawn");
    // t-3 tetap todo (tidak ter-mark oleh launch yang ditolak).
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.lines().any(|l| l.contains("t-3") && l.contains("todo")), "{list}");

    // Launch bound ke task yang sudah in_progress: worker yang sama.
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &["launch", "--agent", "sweet", "--approve", "--task", "t-1", "--headless", "--prompt", "x"],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "launch --task in_progress ditolak: {}", combined(&out));

    // Koordinator exempt dari cap.
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &["launch", "--agent", "coordinator", "--approve", "--headless", "--prompt", "x"],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "koordinator kena cap: {}", combined(&out));
    assert_eq!(record_lines(&record).len(), 2);
}

/// QA-REV-03 arah 2 + dedup: live launch bound --task (task-nya
/// in_progress) dihitung SATU worker: task start kedua boleh, ketiga
/// ditolak; launch tanpa --task saat cap penuh ditolak; koordinator
/// tetap exempt.
#[cfg(unix)]
#[test]
fn rev03_live_launch_blocks_task_start_without_double_count() {
    let h = TempHome::new("rev03b");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0);
    ok(&h.0, &["task", "add", "satu", "--assignee", "sweet"]);
    ok(&h.0, &["task", "add", "dua", "--assignee", "suro"]);
    ok(&h.0, &["task", "add", "tiga", "--assignee", "alexandra"]);

    // Live launch bound t-1: t-1 in_progress + 1 slot live = 1 worker.
    let mut live = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "8",
        &[
            "launch", "--agent", "sweet", "--approve", "--task", "t-1", "--headless",
            "--prompt", "x", "--timeout", "20",
        ],
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    wait_record_lines(&record, 1);

    // Dedup: start t-2 boleh (combined 1 < cap 2), bukan double-count.
    let out = run(&h.0, &["task", "start", "t-2"]);
    assert!(out.status.success(), "start t-2 kena double-count: {}", combined(&out));

    // Sekarang combined = 2 (t-1 live-bound + t-2): start t-3 ditolak.
    let out = run(&h.0, &["task", "start", "t-3"]);
    assert_ne!(out.status.code(), Some(0), "start t-3 diterima: {}", combined(&out));
    assert!(combined(&out).contains("worker cap"), "{}", combined(&out));

    // Launch worker tanpa --task juga ditolak, tidak spawn.
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &["launch", "--agent", "alexandra", "--approve", "--headless", "--prompt", "x"],
    )
    .output()
    .unwrap();
    assert_ne!(out.status.code(), Some(0), "launch ketiga diterima: {}", combined(&out));
    assert!(combined(&out).contains("worker cap"), "{}", combined(&out));
    assert_eq!(record_lines(&record).len(), 1, "launch ditolak tapi ter-spawn");

    // Duplikat launch bound task yang sama saat live: ditolak.
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &["launch", "--agent", "sweet", "--approve", "--task", "t-1", "--headless", "--prompt", "x"],
    )
    .output()
    .unwrap();
    assert_ne!(out.status.code(), Some(0), "duplikat --task t-1 diterima: {}", combined(&out));
    assert!(combined(&out).contains("already has a live launch"), "{}", combined(&out));

    // Koordinator exempt walau cap penuh.
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &["launch", "--agent", "coordinator", "--approve", "--headless", "--prompt", "x"],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "koordinator kena cap: {}", combined(&out));

    assert!(live.wait().unwrap().success());
}

/// QA-REV-03 edge: 1 in_progress + launch --task todo = worker kedua,
/// boleh (slot sendiri yang baru di-acquire tidak boleh menghitung
/// dirinya sendiri saat re-validasi mark).
#[cfg(unix)]
#[test]
fn rev03_one_in_progress_plus_launch_task_todo_allowed() {
    let h = TempHome::new("rev03c");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0);
    ok(&h.0, &["task", "add", "satu", "--assignee", "sweet"]);
    ok(&h.0, &["task", "add", "dua", "--assignee", "suro"]);
    ok(&h.0, &["task", "start", "t-1"]);
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &["launch", "--agent", "suro", "--approve", "--task", "t-2", "--headless", "--prompt", "x"],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "launch --task todo kedua ditolak: {}", combined(&out));
    let list = ok(&h.0, &["task", "list"]);
    assert!(list.lines().any(|l| l.contains("t-2") && l.contains("in_progress")), "{list}");
}

/// QA-REV-03 arah 2 murni: 2 live launch tanpa --task -> task start
/// ditolak (dulu task start tidak melihat live launch sama sekali).
#[cfg(unix)]
#[test]
fn rev03_two_live_launches_block_task_start() {
    let h = TempHome::new("rev03d");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0);
    ok(&h.0, &["task", "add", "satu", "--assignee", "alexandra"]);
    let mut children = Vec::new();
    for agent in ["sweet", "suro"] {
        children.push(
            launch_cmd(
                &h.0,
                &bin_dir,
                &record,
                "6",
                &[
                    "launch", "--agent", agent, "--approve", "--headless", "--prompt", "x",
                    "--timeout", "20",
                ],
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
        );
    }
    wait_record_lines(&record, 2);
    let out = run(&h.0, &["task", "start", "t-1"]);
    assert_ne!(out.status.code(), Some(0), "start diterima saat 2 live: {}", combined(&out));
    assert!(combined(&out).contains("worker cap"), "{}", combined(&out));
    for mut c in children {
        assert!(c.wait().unwrap().success());
    }
    // Setelah live selesai, start boleh lagi.
    let out = run(&h.0, &["task", "start", "t-1"]);
    assert!(out.status.success(), "start setelah live selesai ditolak: {}", combined(&out));
}

/// QA-REV-07: launch --approve mencetak ulang summary yang di-approve
/// (agent/engine/cwd/sandbox/task) sebelum spawn.
#[cfg(unix)]
#[test]
fn rev07_approved_launch_reprints_summary() {
    let h = TempHome::new("rev07");
    init(&h.0);
    let (bin_dir, record) = fake_engine(&h.0);
    ok(&h.0, &["task", "add", "kerjaan dummy", "--assignee", "sweet"]);
    let work = h.0.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work_s = work.to_string_lossy().into_owned();
    let out = launch_cmd(
        &h.0,
        &bin_dir,
        &record,
        "0",
        &[
            "launch", "--agent", "sweet", "--approve", "--task", "t-1", "--cwd", &work_s,
            "--sandbox", "read-only", "--headless", "--prompt", "x",
        ],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let text = combined(&out);
    for needle in [
        "launch approval summary:",
        "sweet",
        "engines: codex",
        "sandbox: codex -s read-only",
        "task:    t-1 kerjaan dummy",
        "approved via --approve",
    ] {
        assert!(text.contains(needle), "summary tanpa {needle:?}: {text}");
    }
    assert!(
        text.contains(&format!("cwd:     {}", work.canonicalize().unwrap().display())),
        "summary cwd salah: {text}"
    );
    // Summary muncul sebelum spawn (sebelum output engine).
    let summary_at = text.find("launch approval summary:").unwrap();
    let engine_at = text.find("fake-engine-done").unwrap();
    assert!(summary_at < engine_at, "summary setelah spawn: {text}");
}
