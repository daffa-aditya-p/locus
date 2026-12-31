//! Regression QA round-2: parent-death cleanup (QA-REL-02/AG-09),
//! cancel token, parser error cap. Dummy processes only (`sleep`).

use locus_engine::{
    parse_codex_jsonl, run_command_spec_with_cancel, CancelToken, CommandSpec, RunOptions,
    MAX_ERROR_MESSAGES, MAX_ERROR_MESSAGE_BYTES,
};
use std::time::{Duration, Instant};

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

/// QA-REL-02/AG-09: locus di-SIGKILL saat worker aktif -> engine dan
/// grandchild tidak boleh orphan. Helper = binary test ini sendiri
/// (env LOCUS_QA_HELPER_FILE): spawn mock `sh` yang spawn `sleep`
/// grandchild, tulis kedua pid, lalu tidur. Parent test membunuh
/// helper dengan SIGKILL dan memverifikasi kedua pid mati.
#[cfg(unix)]
#[test]
// Helper sengaja tidak wait(): ia dibunuh SIGKILL oleh parent test.
#[allow(clippy::zombie_processes)]
fn parent_death_kills_engine_and_grandchild() {
    use locus_engine::{process_exists, spawn_command_spec};

    if let Ok(pid_file) = std::env::var("LOCUS_QA_HELPER_FILE") {
        // Peran helper (proses perantara yang akan dibunuh).
        let script = format!("sleep 60 & echo $! > {pid_file}.grandchild; wait");
        let child = spawn_command_spec(&spec("sh", vec!["-c".into(), script]))
            .expect("helper spawn mock");
        std::fs::write(format!("{pid_file}.engine"), child.id().to_string()).unwrap();
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    let dir = std::env::temp_dir().join(format!("locus-qa-pdeath-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pid_file = dir.join("pids");
    let exe = std::env::current_exe().unwrap();
    let mut helper = std::process::Command::new(exe)
        .args([
            "--exact",
            "parent_death_kills_engine_and_grandchild",
            "--nocapture",
        ])
        .env("LOCUS_QA_HELPER_FILE", &pid_file)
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
    assert!(process_exists(engine_pid), "engine harus hidup sebelum kill");
    assert!(process_exists(grandchild_pid), "grandchild harus hidup");

    // SIGKILL helper: tidak ada handler yang bisa jalan; hanya
    // PDEATHSIG + watchdog yang bisa membersihkan grup.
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
            "orphan tersisa: engine {engine_pid} hidup={}, grandchild {grandchild_pid} hidup={}",
            process_exists(engine_pid),
            process_exists(grandchild_pid)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn cancel_token_terminates_group_from_other_thread() {
    use locus_engine::process_exists;
    let token = CancelToken::new();
    let worker_token = token.clone();
    let start = Instant::now();
    let handle = std::thread::spawn(move || {
        run_command_spec_with_cancel(
            &spec("sleep", vec!["60".into()]),
            &RunOptions {
                timeout: Duration::from_secs(60),
                max_output_bytes: 1024,
            },
            &worker_token,
        )
        .unwrap()
    });
    std::thread::sleep(Duration::from_millis(200));
    token.cancel();
    let out = handle.join().unwrap();
    assert!(out.cancelled, "harus cancelled: {out:?}");
    assert!(!out.timed_out);
    assert!(!out.success());
    assert!(start.elapsed() < Duration::from_secs(10), "cancel lambat");
    assert!(!process_exists(out.pid), "proses cancel harus mati");
}

#[test]
fn pre_cancelled_token_spawns_nothing() {
    let token = CancelToken::new();
    token.cancel();
    let out = run_command_spec_with_cancel(
        &spec("sleep", vec!["60".into()]),
        &RunOptions::default(),
        &token,
    )
    .unwrap();
    assert!(out.cancelled);
    assert_eq!(out.pid, 0);
}

#[test]
fn parser_errors_are_capped() {
    let mut stream = format!(
        "{{\"type\":\"error\",\"message\":\"{}\"}}\n",
        "x".repeat(MAX_ERROR_MESSAGE_BYTES * 4)
    );
    for i in 0..249 {
        stream.push_str(&format!("{{\"type\":\"error\",\"message\":\"e{i}\"}}\n"));
    }
    let s = parse_codex_jsonl(&stream);
    assert_eq!(s.errors.len(), MAX_ERROR_MESSAGES);
    assert_eq!(s.errors_dropped, 150);
    assert!(s.errors[0].len() <= MAX_ERROR_MESSAGE_BYTES);
}
