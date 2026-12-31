//! Regression audit-round-2 reviewer independen (QA-REV-01/06) di
//! level API locus-engine. Proses dummy saja (`sh`/`sleep`).

use locus_engine::{run_command_spec, CommandSpec, RunOptions};
use std::time::Duration;

fn spec(program: &str, args: Vec<String>) -> CommandSpec {
    CommandSpec {
        program: program.to_string(),
        args,
        env: Vec::new(),
        cwd: None,
        notes: Vec::new(),
        env_clear: false,
        stdin_data: None,
        prompt_file: None,
    }
}

/// QA-REV-06: timeout absurd lewat API tidak boleh panic overflow
/// setelah spawn; di-clamp ke MAX_RUN_TIMEOUT dan proses selesai normal.
#[test]
fn rev06_huge_timeout_via_api_does_not_panic() {
    // sh tidak ada di PATH windows-latest; cmd /C setara untuk echo.
    let (prog, args) = if cfg!(windows) {
        ("cmd", vec!["/C".into(), "echo halo".into()])
    } else {
        ("sh", vec!["-c".into(), "echo halo".into()])
    };
    let out = run_command_spec(
        &spec(prog, args),
        &RunOptions {
            timeout: Duration::from_secs(u64::MAX),
            max_output_bytes: 1024,
        },
    )
    .expect("run dengan timeout u64::MAX");
    assert!(out.success(), "status {:?} timed_out={}", out.status_code, out.timed_out);
    assert!(out.stdout_lossy().contains("halo"));
}

/// QA-REV-01 (API): run_command_spec_interactive — helper di-SIGKILL
/// saat engine interaktif aktif -> engine + grandchild mati, bukan
/// orphan. Helper = binary test ini sendiri (env LOCUS_QA_REV01_FILE).
#[cfg(unix)]
#[test]
fn rev01_interactive_parent_death_kills_group() {
    use locus_engine::{process_exists, run_command_spec_interactive};
    use std::time::Instant;

    if let Ok(pid_file) = std::env::var("LOCUS_QA_REV01_FILE") {
        let script = format!("sleep 60 & echo $! > {pid_file}.grandchild; echo $$ > {pid_file}.engine; wait");
        let _ = run_command_spec_interactive(&spec("sh", vec!["-c".into(), script]));
        return;
    }

    let dir = std::env::temp_dir().join(format!("locus-qa-rev01-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pid_file = dir.join("pids");
    let exe = std::env::current_exe().unwrap();
    let mut helper = std::process::Command::new(exe)
        .args(["--exact", "rev01_interactive_parent_death_kills_group", "--nocapture"])
        .env("LOCUS_QA_REV01_FILE", &pid_file)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let read_pid = |suffix: &str| -> Option<u32> {
        std::fs::read_to_string(format!("{}.{suffix}", pid_file.display()))
            .ok()
            .and_then(|s| s.trim().parse().ok())
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let (engine_pid, grandchild_pid) = loop {
        if let (Some(e), Some(g)) = (read_pid("engine"), read_pid("grandchild")) {
            break (e, g);
        }
        assert!(Instant::now() < deadline, "helper tidak menulis pid");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(process_exists(engine_pid));
    assert!(process_exists(grandchild_pid));
    let killed = std::process::Command::new("kill")
        .args(["-9", &helper.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let _ = helper.wait();
    let deadline = Instant::now() + Duration::from_secs(5);
    while process_exists(engine_pid) || process_exists(grandchild_pid) {
        assert!(
            Instant::now() < deadline,
            "engine {engine_pid} / grandchild {grandchild_pid} orphan setelah helper kill -9"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
