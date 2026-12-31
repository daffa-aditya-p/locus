//! Prompt + konteks memory tidak boleh ada di argv engine
//! (terlihat lewat `ps`/`/proc/<pid>/cmdline`): codex/agy lewat
//! stdin, opencode lewat tempfile `--file` 0600. Fake binary di
//! sini MOCK untuk runner, bukan bukti integrasi CLI asli.

use locus_engine::{
    run_command_spec, AgyAdapter, CodexAdapter, CommandSpec, EngineAdapter, HeadlessOpts,
    LaunchParams, OpenCodeAdapter, RunOptions, PROMPT_FILE_PLACEHOLDER,
};

const SECRET: &str = "RAHASIA-MEMORY-7f3a9c";

#[test]
fn headless_argv_never_contains_prompt_secret() {
    let prompt = format!("kerjakan tugas ini\nkonteks: {SECRET} \"kutip\" \\ miring");
    let specs = [
        AgyAdapter::new()
            .build_headless_command(&prompt, &HeadlessOpts::default())
            .unwrap(),
        CodexAdapter::new()
            .build_headless_command(&prompt, &HeadlessOpts::default())
            .unwrap(),
        OpenCodeAdapter::new()
            .build_headless_command(&prompt, &HeadlessOpts::default())
            .unwrap(),
    ];
    for spec in &specs {
        assert!(
            !spec.args.iter().any(|a| a.contains(SECRET)),
            "secret bocor ke argv {}: {:?}",
            spec.program,
            spec.args
        );
        assert!(
            !spec.notes.iter().any(|n| n.contains(SECRET)),
            "secret bocor ke notes {}",
            spec.program
        );
        // Debug spec (kalau ter-log) juga tidak boleh membocorkan.
        assert!(!format!("{spec:?}").contains(SECRET));
    }
    // Jalur masing-masing: agy+codex stdin, opencode prompt_file.
    assert!(specs[0].stdin_data.as_deref().unwrap().contains(SECRET));
    assert_eq!(specs[1].stdin_data.as_deref(), Some(prompt.as_str()));
    assert_eq!(specs[1].args.last().map(String::as_str), Some("-"));
    assert_eq!(specs[2].prompt_file.as_deref(), Some(prompt.as_str()));
    assert!(specs[2].args.iter().any(|a| a == PROMPT_FILE_PLACEHOLDER));
}

#[test]
fn agy_stdin_is_one_escaped_ndjson_user_event() {
    let spec = AgyAdapter::new()
        .build_headless_command("baris1\nbaris \"2\" \\ selesai", &HeadlessOpts::default())
        .unwrap();
    assert_eq!(
        &spec.args[..4],
        [
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json"
        ]
    );
    assert!(!spec.args.iter().any(|a| a == "-p" || a == "--print"));
    let stdin = spec.stdin_data.unwrap();
    // Tepat satu baris NDJSON + newline penutup; newline/quote/
    // backslash di prompt ter-escape, bukan memecah event.
    assert_eq!(stdin.matches('\n').count(), 1);
    assert!(stdin.ends_with('\n'));
    assert_eq!(
        stdin,
        "{\"event\":\"user\",\"message\":{\"content\":\"baris1\\nbaris \\\"2\\\" \\\\ selesai\"}}\n"
    );
}

#[test]
fn interactive_initial_prompt_argv_carries_ps_warning() {
    let params = LaunchParams {
        initial_prompt: Some("halo".into()),
        ..Default::default()
    };
    for spec in [
        AgyAdapter::new().build_interactive_command(&params),
        CodexAdapter::new().build_interactive_command(&params),
    ] {
        assert!(spec.args.iter().any(|a| a == "halo"), "{}", spec.program);
        assert!(
            spec.notes.iter().any(|n| n.contains("ps")),
            "{} tanpa peringatan ps: {:?}",
            spec.program,
            spec.notes
        );
    }
    // opencode: prompt awal diabaikan total, tidak masuk argv.
    let spec = OpenCodeAdapter::new().build_interactive_command(&params);
    assert!(!spec.args.iter().any(|a| a == "halo"));
}

#[cfg(unix)]
fn spec_for(program: &str) -> CommandSpec {
    CommandSpec::new(program.to_string())
}

#[cfg(unix)]
#[test]
fn stdin_delivered_to_cat_including_over_64kib_no_deadlock() {
    // >64KiB: lebih besar dari buffer pipe; cat menggemakan
    // sambil kita menulis — deadlock bila tulis sinkron.
    let prompt = format!("{SECRET}-{}", "x".repeat(256 * 1024));
    let mut spec = spec_for("/bin/cat");
    spec.stdin_data = Some(prompt.clone());
    let out = run_command_spec(
        &spec,
        &RunOptions {
            timeout: std::time::Duration::from_secs(10),
            max_output_bytes: 1024 * 1024,
        },
    )
    .unwrap();
    assert!(out.success(), "status {:?}", out.status_code);
    assert_eq!(out.stdout, prompt.as_bytes());
}

#[cfg(unix)]
#[test]
fn stdin_broken_pipe_when_child_exits_early_fails_the_run() {
    let mut spec = spec_for("/bin/true");
    spec.stdin_data = Some("y".repeat(1024 * 1024));
    let out = run_command_spec(&spec, &RunOptions::default()).unwrap();
    // Prompt tidak terkirim utuh: exit 0 anak bukan sukses.
    assert!(out.stdin_failed);
    assert!(!out.success());
}

#[cfg(unix)]
#[test]
fn prompt_file_is_0600_content_correct_and_deleted_after_run() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "locus-prompt-privacy-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("fake-opencode");
    // Mock: cetak isi file prompt, mode-nya, lalu path-nya.
    std::fs::write(
        &bin,
        "#!/bin/sh\ncat \"$2\"\necho\nstat -c %a \"$2\" 2>/dev/null || stat -f %Lp \"$2\"\necho \"path=$2\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut spec = spec_for(&bin.to_string_lossy());
    spec.args = vec!["--file".into(), PROMPT_FILE_PLACEHOLDER.into()];
    spec.prompt_file = Some(format!("instruksi {SECRET}"));
    let out = run_command_spec(&spec, &RunOptions::default()).unwrap();
    assert!(out.success(), "stderr: {}", out.stderr_lossy());
    let stdout = out.stdout_lossy();
    let mut lines = stdout.lines();
    assert_eq!(lines.next(), Some(format!("instruksi {SECRET}").as_str()));
    assert_eq!(lines.next(), Some("600"), "mode file prompt: {stdout}");
    let path = lines
        .next()
        .and_then(|l| l.strip_prefix("path="))
        .expect("mock mencetak path");
    assert!(
        !std::path::Path::new(path).exists(),
        "file prompt harus terhapus setelah run: {path}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn prompt_file_placeholder_mismatch_and_wrong_runner_are_refused() {
    // prompt_file tanpa placeholder: isi tidak akan sampai engine.
    let mut spec = spec_for("/bin/true");
    spec.prompt_file = Some("rahasia".into());
    assert!(run_command_spec(&spec, &RunOptions::default()).is_err());
    // Placeholder tanpa prompt_file.
    let mut spec = spec_for("/bin/true");
    spec.args = vec![PROMPT_FILE_PLACEHOLDER.into()];
    assert!(run_command_spec(&spec, &RunOptions::default()).is_err());
    // spawn lepas tidak punya pemilik cleanup tempfile.
    let mut spec = spec_for("/bin/true");
    spec.args = vec![PROMPT_FILE_PLACEHOLDER.into()];
    spec.prompt_file = Some("rahasia".into());
    assert!(locus_engine::spawn_command_spec(&spec).is_err());
    // stdin_data + stdio interaktif/inherit: ditolak, bukan dibuang.
    let mut spec = spec_for("/bin/true");
    spec.stdin_data = Some("rahasia".into());
    assert!(locus_engine::run_command_spec_interactive(&spec).is_err());
}
