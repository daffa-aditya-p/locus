//! Tests use FAKE binaries (shell scripts on unix, .bat files on
//! Windows, in a temp dir) acting as agy/codex/opencode. These are
//! MOCKS for adapter/probe/process logic — NOT real-integration
//! evidence against the actual CLIs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use locus_engine::fallback::{AttemptOutcome, FallbackOutcome};
use locus_engine::mcp::{McpRenderError, McpServer, McpTransport};
use locus_engine::process::{process_exists, run_command_spec, RunOptions};
use locus_engine::{
    adapter_for, render_mcp_config, AgyAdapter, Checkpoint, CodexAdapter, CommandSpec,
    EngineAdapter, EngineKind, ExternalApiAdapter, FallbackChain, HeadlessOpts, LaunchParams,
    OpenCodeAdapter, PermissionPreference, ResumeMode, SandboxPreference,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "locus-engine-test-{}-{tag}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Write a MOCK executable (not a real engine CLI): a `#!/bin/sh`
/// script on unix, an equivalent `.bat` file on Windows (which cannot
/// execute extensionless shell scripts). `cfg!(windows)` rather than
/// `#[cfg]` so both branches type-check on every platform; std spawns
/// `.bat`/`.cmd` files through cmd.exe itself.
fn fake_binary(dir: &Path, name: &str, sh_script: &str, bat_script: &str) -> PathBuf {
    if cfg!(windows) {
        let path = dir.join(format!("{name}.bat"));
        fs::write(&path, bat_script).unwrap();
        path
    } else {
        let path = dir.join(name);
        fs::write(&path, sh_script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }
}

fn mock_agy(dir: &Path) -> PathBuf {
    fake_binary(
        dir,
        "agy",
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --version) echo 'agy 1.6.0' ;;\n\
           --help) echo 'usage: agy -p --print --output-format --continue --conversation --sandbox --mode mcp' ;;\n\
           -p) echo '{\"status\":\"SUCCESS\",\"response\":\"ok\"}' ;;\n\
           *) echo \"mock agy: $@\" ;;\n\
         esac\n",
        "@echo off\r\n\
         if \"%~1\"==\"--version\" (echo agy 1.6.0& exit /b 0)\r\n\
         if \"%~1\"==\"--help\" (echo usage: agy -p --print --output-format --continue --conversation --sandbox --mode mcp& exit /b 0)\r\n\
         if \"%~1\"==\"-p\" (echo {\"status\":\"SUCCESS\",\"response\":\"ok\"}& exit /b 0)\r\n\
         echo mock agy: %*\r\n",
    )
}

fn mock_codex(dir: &Path) -> PathBuf {
    fake_binary(
        dir,
        "codex",
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --version) echo 'codex-cli 0.164.0-alpha.9' ;;\n\
           --help) echo 'usage: codex exec resume fork mcp --json -s --sandbox' ;;\n\
           exec) echo '{\"type\":\"thread.started\"}' ;;\n\
           *) echo \"mock codex: $@\" ;;\n\
         esac\n",
        "@echo off\r\n\
         if \"%~1\"==\"--version\" (echo codex-cli 0.164.0-alpha.9& exit /b 0)\r\n\
         if \"%~1\"==\"--help\" (echo usage: codex exec resume fork mcp --json -s --sandbox& exit /b 0)\r\n\
         if \"%~1\"==\"exec\" (echo {\"type\":\"thread.started\"}& exit /b 0)\r\n\
         echo mock codex: %*\r\n",
    )
}

fn mock_opencode(dir: &Path) -> PathBuf {
    fake_binary(
        dir,
        "opencode",
        "#!/bin/sh\n\
         case \"$1\" in\n\
           --version) echo 'opencode 2.7.0' ;;\n\
           --help) echo 'usage: opencode run --format --continue --session --auto mcp' ;;\n\
           run) echo '{\"type\":\"text\",\"part\":\"ok\"}' ;;\n\
           *) echo \"mock opencode: $@\" ;;\n\
         esac\n",
        "@echo off\r\n\
         if \"%~1\"==\"--version\" (echo opencode 2.7.0& exit /b 0)\r\n\
         if \"%~1\"==\"--help\" (echo usage: opencode run --format --continue --session --auto mcp& exit /b 0)\r\n\
         if \"%~1\"==\"run\" (echo {\"type\":\"text\",\"part\":\"ok\"}& exit /b 0)\r\n\
         echo mock opencode: %*\r\n",
    )
}

// ------------------------------------------------------------- probe (mocks)

#[test]
fn mock_agy_probe_parses_version_and_help_tokens() {
    let dir = temp_dir("agy-probe");
    let caps = AgyAdapter::new()
        .with_binary_path(mock_agy(&dir))
        .probe();
    assert!(caps.installed);
    assert_eq!(caps.version.as_deref(), Some("agy 1.6.0"));
    assert!(caps.headless && caps.json_output && caps.session_resume && caps.mcp && caps.sandbox);
    assert!(caps.notes.iter().any(|n| n.contains("soft-denies")));
}

#[test]
fn mock_codex_probe_parses_capabilities() {
    let dir = temp_dir("codex-probe");
    let caps = CodexAdapter::new()
        .with_binary_path(mock_codex(&dir))
        .probe();
    assert!(caps.installed);
    assert_eq!(caps.version.as_deref(), Some("codex-cli 0.164.0-alpha.9"));
    assert!(caps.headless && caps.json_output && caps.session_resume && caps.mcp && caps.sandbox);
}

#[test]
fn mock_opencode_probe_detects_v2_and_no_sandbox() {
    let dir = temp_dir("oc-probe");
    let caps = OpenCodeAdapter::new()
        .with_binary_path(mock_opencode(&dir))
        .probe();
    assert!(caps.installed && caps.headless && caps.json_output && caps.session_resume && caps.mcp);
    assert!(!caps.sandbox, "opencode has no OS sandbox per audit");
    assert!(caps.notes.iter().any(|n| n.contains("v2 detected")));
    assert!(caps.notes.iter().any(|n| n.contains("NO OS sandbox")));
}

#[test]
fn probe_missing_binary_reports_not_installed() {
    let caps = AgyAdapter::new()
        .with_binary_path("/nonexistent/definitely-not-agy")
        .probe();
    assert!(!caps.installed);
    assert_eq!(caps.version, None);
    assert!(!caps.headless);
}

// ------------------------------------------------------------- command building

#[test]
fn agy_headless_uses_stream_json_stdin_mode_sandbox() {
    let opts = HeadlessOpts {
        model: Some("gemini-x".into()),
        sandbox: SandboxPreference::Enabled,
        permission: PermissionPreference::Plan,
        print_timeout_secs: Some(60),
        ..Default::default()
    };
    let spec = AgyAdapter::new()
        .build_headless_command("do the thing", &opts)
        .unwrap();
    assert_eq!(spec.program, "agy");
    // Prompt via stdin NDJSON stream-json, bukan argv -p.
    assert_eq!(
        spec.args,
        vec![
            "--input-format", "stream-json", "--output-format", "stream-json",
            "--model", "gemini-x", "--mode", "plan", "--sandbox",
        ]
    );
    assert_eq!(
        spec.stdin_data.as_deref(),
        Some("{\"event\":\"user\",\"message\":{\"content\":\"do the thing\"}}\n")
    );
    assert!(spec.prompt_file.is_none());
    // --print-timeout tidak diteruskan di mode stream-json (UNKNOWN).
    assert!(spec.notes.iter().any(|n| n.contains("--print-timeout")));
    assert!(spec.notes.iter().any(|n| n.contains("soft-deny")));
}

#[test]
fn agy_interactive_is_direct_binary_with_prompt_interactive() {
    let params = LaunchParams {
        initial_prompt: Some("hello".into()),
        resume: ResumeMode::Session("conv-123".into()),
        ..Default::default()
    };
    let spec = AgyAdapter::new().build_interactive_command(&params);
    assert_eq!(spec.program, "agy"); // no wrapping shell: native terminal preserved
    assert_eq!(spec.args, vec!["--conversation", "conv-123", "-i", "hello"]);
}

#[test]
fn codex_headless_exec_json_explicit_readonly_default() {
    let spec = CodexAdapter::new()
        .build_headless_command("review this", &HeadlessOpts::default())
        .unwrap();
    assert_eq!(spec.args, vec!["exec", "--json", "-s", "read-only", "-"]);
    assert_eq!(spec.stdin_data.as_deref(), Some("review this"));
}

#[test]
fn codex_headless_workspace_write_and_resume() {
    let opts = HeadlessOpts {
        sandbox: SandboxPreference::WorkspaceWrite,
        resume: ResumeMode::Session("sess-uuid".into()),
        ..Default::default()
    };
    let spec = CodexAdapter::new()
        .build_headless_command("continue", &opts)
        .unwrap();
    assert_eq!(
        spec.args,
        vec!["exec", "resume", "sess-uuid", "--json", "-s", "workspace-write", "-"]
    );
    assert_eq!(spec.stdin_data.as_deref(), Some("continue"));
    assert!(spec.notes.iter().any(|n| n.contains("exec resume")));
}

#[test]
fn codex_interactive_resume_last_with_prompt() {
    let params = LaunchParams {
        resume: ResumeMode::ContinueLast,
        initial_prompt: Some("go".into()),
        ..Default::default()
    };
    let spec = CodexAdapter::new().build_interactive_command(&params);
    assert_eq!(spec.program, "codex");
    assert_eq!(spec.args, vec!["resume", "--last", "go"]);
}

#[test]
fn opencode_headless_run_format_json_auto() {
    let opts = HeadlessOpts {
        permission: PermissionPreference::Auto,
        model: Some("anthropic/claude-x".into()),
        ..Default::default()
    };
    let spec = OpenCodeAdapter::new()
        .build_headless_command("build it", &opts)
        .unwrap();
    // Prompt di prompt_file (--file placeholder), argv hanya
    // instruksi pendek tetap.
    assert_eq!(
        &spec.args[..8],
        ["run", "--format", "json", "--model", "anthropic/claude-x", "--auto", "--file", "{locus_prompt_file}"]
    );
    assert!(spec.args[8].contains("file terlampir"));
    assert_eq!(spec.prompt_file.as_deref(), Some("build it"));
    assert!(spec.stdin_data.is_none());
    assert!(spec.notes.iter().any(|n| n.contains("UNKNOWN")));
}

#[test]
fn opencode_sandbox_preference_is_noted_not_faked() {
    let opts = HeadlessOpts {
        sandbox: SandboxPreference::ReadOnly,
        ..Default::default()
    };
    let spec = OpenCodeAdapter::new()
        .build_headless_command("x", &opts)
        .unwrap();
    assert!(!spec.args.iter().any(|a| a.contains("sandbox")));
    assert!(spec.notes.iter().any(|n| n.contains("NO OS sandbox")));
}

#[test]
fn external_api_describes_required_env_and_no_binary() {
    let adapter = ExternalApiAdapter::new().with_endpoint_configured(false);
    assert_eq!(adapter.binary_name(), None);
    let caps = adapter.probe();
    assert!(!caps.installed && !caps.headless);
    assert_eq!(
        adapter.required_env_vars(),
        vec![
            "LOCUS_EXTERNAL_API_ENDPOINT",
            "LOCUS_EXTERNAL_API_KEY_ENV",
            "LOCUS_EXTERNAL_API_MODEL"
        ]
    );
    // Not a spawnable process: headless runs via api::run_api_turn.
    assert!(adapter
        .build_headless_command("task", &HeadlessOpts::default())
        .is_none());
    let configured = ExternalApiAdapter::new().with_endpoint_configured(true);
    assert!(configured.probe().headless);
    assert!(adapter_for(EngineKind::ExternalApi).binary_name().is_none());
}

// ------------------------------------------------------------- fallback

#[test]
fn fallback_primary_success_never_tries_next() {
    let chain = FallbackChain::new(vec![EngineKind::Codex, EngineKind::Agy]);
    let mut calls = Vec::new();
    let out = chain.run_with_fallback(Checkpoint::new("cp1"), |engine, _cp| {
        calls.push(engine);
        AttemptOutcome::Success("done")
    });
    assert_eq!(calls, vec![EngineKind::Codex]);
    match out {
        FallbackOutcome::Success { engine, value, attempts, .. } => {
            assert_eq!(engine, EngineKind::Codex);
            assert_eq!(value, "done");
            assert_eq!(attempts, 1);
        }
        other => panic!("expected Success, got {other:?}"),
    }
}

#[test]
fn fallback_failure_before_side_effects_checkpoints_then_tries_next() {
    let chain = FallbackChain::new(vec![EngineKind::Codex, EngineKind::Agy]);
    let mut checkpoints = Vec::new();
    let out = chain.run_with_fallback_checkpointed(
        |engine| {
            checkpoints.push(engine);
            Checkpoint::new(format!("cp-{}", engine.as_str()))
        },
        |engine, _cp| match engine {
            EngineKind::Codex => AttemptOutcome::FailedBeforeSideEffects {
                error: "binary missing".into(),
            },
            _ => AttemptOutcome::Success(42),
        },
    );
    // checkpoint taken before EACH attempt
    assert_eq!(checkpoints, vec![EngineKind::Codex, EngineKind::Agy]);
    match out {
        FallbackOutcome::Success { engine, value, attempts, checkpoint } => {
            assert_eq!(engine, EngineKind::Agy);
            assert_eq!(value, 42);
            assert_eq!(attempts, 2);
            assert_eq!(checkpoint.id, "cp-agy");
        }
        other => panic!("expected Success, got {other:?}"),
    }
}

#[test]
fn fallback_side_effects_started_never_retries_on_another_engine() {
    let chain = FallbackChain::new(vec![
        EngineKind::Codex,
        EngineKind::Agy,
        EngineKind::OpenCode,
    ]);
    let mut calls = Vec::new();
    let out: FallbackOutcome<()> =
        chain.run_with_fallback(Checkpoint::new("snap-1"), |engine, _cp| {
            calls.push(engine);
            AttemptOutcome::SideEffectsStarted {
                error: "edited files then crashed".into(),
            }
        });
    assert_eq!(calls, vec![EngineKind::Codex], "no duplicate execution");
    match out {
        FallbackOutcome::NeedsRecovery { engine, checkpoint, attempts, .. } => {
            assert_eq!(engine, EngineKind::Codex);
            assert_eq!(checkpoint.id, "snap-1");
            assert_eq!(attempts, 1);
        }
        other => panic!("expected NeedsRecovery, got {other:?}"),
    }
}

#[test]
fn fallback_all_clean_failures_exhausted_and_empty_chain() {
    let chain = FallbackChain::new(vec![EngineKind::Codex, EngineKind::Agy]);
    let out: FallbackOutcome<()> =
        chain.run_with_fallback(Checkpoint::new("cp"), |_, _| {
            AttemptOutcome::FailedBeforeSideEffects { error: "nope".into() }
        });
    match out {
        FallbackOutcome::Exhausted { errors, attempts, .. } => {
            assert_eq!(attempts, 2);
            assert_eq!(errors.len(), 2);
        }
        other => panic!("expected Exhausted, got {other:?}"),
    }
    let empty: FallbackOutcome<()> =
        FallbackChain::new(vec![]).run_with_fallback(Checkpoint::new("cp"), |_, _| {
            AttemptOutcome::Success(())
        });
    assert!(matches!(empty, FallbackOutcome::EmptyChain { .. }));
}

// ------------------------------------------------------------- process (mocks)

#[test]
fn mock_headless_run_captures_json_stdout() {
    let dir = temp_dir("run-json");
    let bin = mock_codex(&dir);
    let spec = CommandSpec {
        program: bin.to_string_lossy().into_owned(),
        args: vec!["exec".into(), "--json".into(), "hi".into()],
        env: vec![],
        cwd: None,
        notes: vec![],
        env_clear: false,
        stdin_data: None,
        prompt_file: None,
    };
    let out = run_command_spec(&spec, &RunOptions::default()).unwrap();
    assert!(out.success());
    assert!(out.stdout_lossy().contains("thread.started"));
    assert!(!process_exists(out.pid), "child reaped after normal exit");
}

#[test]
fn mock_failing_binary_reports_exit_code() {
    let dir = temp_dir("run-fail");
    let bin = fake_binary(
        &dir,
        "failer",
        "#!/bin/sh\necho oops >&2\nexit 3\n",
        "@echo off\r\necho oops 1>&2\r\nexit /b 3\r\n",
    );
    let spec = CommandSpec {
        program: bin.to_string_lossy().into_owned(),
        args: vec![],
        env: vec![],
        cwd: None,
        notes: vec![],
        env_clear: false,
        stdin_data: None,
        prompt_file: None,
    };
    let out = run_command_spec(&spec, &RunOptions::default()).unwrap();
    assert_eq!(out.status_code, Some(3));
    assert!(!out.success());
    assert!(out.stderr_lossy().contains("oops"));
}

#[test]
fn mock_sleeping_binary_timeout_kills_group_and_reaps_child() {
    let dir = temp_dir("run-timeout");
    // Mock that also spawns a grandchild in the same group.
    let bin = fake_binary(
        &dir,
        "sleeper",
        "#!/bin/sh\nsleep 30 &\nwait\n",
        // ping is the portable batch sleep; the timeout kill ends cmd.exe.
        "@echo off\r\nping -n 31 127.0.0.1 >nul\r\n",
    );
    let spec = CommandSpec {
        program: bin.to_string_lossy().into_owned(),
        args: vec![],
        env: vec![],
        cwd: None,
        notes: vec![],
        env_clear: false,
        stdin_data: None,
        prompt_file: None,
    };
    let opts = RunOptions {
        timeout: Duration::from_millis(300),
        max_output_bytes: 4096,
    };
    let out = run_command_spec(&spec, &opts).unwrap();
    assert!(out.timed_out);
    assert!(
        !process_exists(out.pid),
        "child pid {} must be gone after timeout kill+wait",
        out.pid
    );
}

#[test]
fn mock_output_capture_is_bounded_with_truncation_flag() {
    let dir = temp_dir("run-cap");
    let bin = fake_binary(
        &dir,
        "chatty",
        "#!/bin/sh\ni=0; while [ $i -lt 500 ]; do echo 0123456789; i=$((i+1)); done\n",
        "@echo off\r\nfor /L %%i in (1,1,500) do echo 0123456789\r\n",
    );
    let spec = CommandSpec {
        program: bin.to_string_lossy().into_owned(),
        args: vec![],
        env: vec![],
        cwd: None,
        notes: vec![],
        env_clear: false,
        stdin_data: None,
        prompt_file: None,
    };
    let opts = RunOptions {
        timeout: Duration::from_secs(10),
        max_output_bytes: 100,
    };
    let out = run_command_spec(&spec, &opts).unwrap();
    assert!(out.success());
    assert_eq!(out.stdout.len(), 100);
    assert!(out.stdout_truncated);
    assert!(!out.stderr_truncated);
}

// ------------------------------------------------------------- MCP rendering

#[test]
fn mcp_codex_renders_toml_dialect() {
    let servers = vec![
        McpServer::stdio("fs", "npx", vec!["-y".into(), "server-fs".into()]),
        McpServer {
            name: "remote".into(),
            transport: McpTransport::Http {
                url: "https://example.invalid/mcp".into(),
                bearer_token_env_var: Some("REMOTE_MCP_TOKEN".into()),
                headers: vec![],
            },
        },
    ];
    let out = render_mcp_config(EngineKind::Codex, &servers).unwrap();
    assert!(out.contains("[mcp_servers.fs]"));
    assert!(out.contains("command = \"npx\""));
    assert!(out.contains("args = [\"-y\", \"server-fs\"]"));
    assert!(out.contains("[mcp_servers.remote]"));
    assert!(out.contains("bearer_token_env_var = \"REMOTE_MCP_TOKEN\""));
}

#[test]
fn mcp_opencode_renders_v2_json_and_refuses_unknown_env_field() {
    let servers = vec![McpServer::stdio("fs", "npx", vec!["server-fs".into()])];
    let out = render_mcp_config(EngineKind::OpenCode, &servers).unwrap();
    assert!(out.contains("\"mcp\": {\"servers\":"));
    assert!(out.contains("\"command\": [\"npx\", \"server-fs\"]"));

    let with_env = vec![McpServer {
        name: "fs".into(),
        transport: McpTransport::Stdio {
            command: "npx".into(),
            args: vec![],
            env: vec![("K".into(), "V".into())],
        },
    }];
    assert!(matches!(
        render_mcp_config(EngineKind::OpenCode, &with_env),
        Err(McpRenderError::Unknown(_))
    ));
}

#[test]
fn mcp_agy_renders_mcpservers_json_with_server_url() {
    let servers = vec![McpServer::http("remote", "https://example.invalid/mcp")];
    let out = render_mcp_config(EngineKind::Agy, &servers).unwrap();
    assert!(out.contains("\"mcpServers\""));
    assert!(out.contains("\"serverUrl\": \"https://example.invalid/mcp\""));
}

#[test]
fn mcp_external_unsupported_and_bad_name_rejected_and_escaping() {
    let servers = vec![McpServer::stdio("fs", "npx", vec![])];
    assert!(matches!(
        render_mcp_config(EngineKind::ExternalApi, &servers),
        Err(McpRenderError::Unsupported(_))
    ));
    let bad = vec![McpServer::stdio("x]\n[evil", "npx", vec![])];
    assert!(matches!(
        render_mcp_config(EngineKind::Codex, &bad),
        Err(McpRenderError::InvalidName(_))
    ));
    let quoted = vec![McpServer::stdio("fs", "cmd\"with\\quote", vec![])];
    let out = render_mcp_config(EngineKind::Agy, &quoted).unwrap();
    assert!(out.contains("cmd\\\"with\\\\quote"), "JSON escaped: {out}");
}

#[test]
fn api_turn_against_loopback_server_sends_identity_and_auth() {
    // MOCK-TESTED transport only: a local loopback HTTP server, not a
    // real provider. Proves request shape, auth header presence, and
    // response parsing; provider E2E still needs a real credential.
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        // Read headers, then body per Content-Length.
        let mut header_end = None;
        while header_end.is_none() {
            let n = stream.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
            header_end = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
        }
        let header_end = header_end.unwrap();
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let len: usize = headers
            .lines()
            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
            .unwrap_or(0);
        while buf.len() < header_end + len {
            let n = stream.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
        }
        let body = String::from_utf8_lossy(&buf[header_end..header_end + len]).to_string();
        let resp = r#"{"model":"mock-1","choices":[{"message":{"content":"halo"}}],"usage":{"prompt_tokens":5,"completion_tokens":1}}"#;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            resp.len(),
            resp
        );
        (headers, body)
    });
    std::env::set_var("LOCUS_TEST_API_KEY_X", "dummy-loopback-key");
    let config = locus_engine::ApiConfig {
        endpoint: format!("http://127.0.0.1:{port}/v1/chat/completions"),
        model: "mock-1".into(),
        key_env_name: "LOCUS_TEST_API_KEY_X".into(),
    };
    let out = locus_engine::run_api_turn(
        &config,
        "You are Uji — Coordinator",
        "memory: Pixel",
        std::time::Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(out.content, "halo");
    assert_eq!(out.input_tokens, Some(5));
    let (headers, body) = server.join().unwrap();
    assert!(headers.to_ascii_lowercase().contains("authorization: bearer dummy-loopback-key"));
    assert!(body.contains("Uji") && body.contains("Pixel"));
    assert!(!body.contains("dummy-loopback-key"), "key must not be in body");
}
