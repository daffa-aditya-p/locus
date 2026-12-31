//! Regresi QA ENGINE (2026-12-31). Mock binary = fault injection saja,
//! bukan bukti integrasi engine nyata. Authenticated run = BLOCKED
//! (codex unauthenticated, agy/opencode absen di environment QA).

#[cfg(unix)]
mod unix_process {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use locus_engine::process::{process_exists, run_command_spec, RunOptions};
    use locus_engine::CommandSpec;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn script(tag: &str, body: &str) -> (PathBuf, PathBuf) {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "locus-qa-engine-{}-{tag}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mock");
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        (dir, path)
    }

    fn spec(prog: &PathBuf, args: Vec<String>) -> CommandSpec {
        CommandSpec {
            program: prog.to_string_lossy().into_owned(),
            args,
            env: vec![],
            cwd: None,
            notes: vec![],
        }
    }

    fn wait_gone(pid: u32) -> bool {
        for _ in 0..50 {
            if !process_exists(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// QA-ENG-01: timeout, leader mati kena SIGTERM, grandchild
    /// mengabaikan SIGTERM -> dulu orphan hidup; sekarang SIGKILL grup.
    #[test]
    fn timeout_kills_term_ignoring_grandchild() {
        let (dir, bin) = script(
            "orphan-term",
            "#!/bin/sh\nsh -c 'trap \"\" TERM; echo $$ > \"$1\"; sleep 20' _ \"$1\" &\nwait\n",
        );
        let pidfile = dir.join("gpid");
        let out = run_command_spec(
            &spec(&bin, vec![pidfile.to_string_lossy().into_owned()]),
            &RunOptions {
                timeout: Duration::from_millis(600),
                max_output_bytes: 4096,
            },
        )
        .unwrap();
        assert!(out.timed_out);
        let gpid: u32 = fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        assert!(wait_gone(gpid), "grandchild {gpid} orphan setelah timeout");
    }

    /// QA-ENG-02: exit normal tapi grandchild tertinggal di grup
    /// (memegang pipe) -> dulu orphan + output_incomplete; sekarang
    /// grup sisa diterminasi dan output lengkap.
    #[test]
    fn normal_exit_leaves_no_grandchild() {
        let (dir, bin) = script(
            "orphan-normal",
            "#!/bin/sh\nsleep 20 &\necho $! > \"$1\"\necho done\n",
        );
        let pidfile = dir.join("gpid");
        let out = run_command_spec(
            &spec(&bin, vec![pidfile.to_string_lossy().into_owned()]),
            &RunOptions {
                timeout: Duration::from_secs(10),
                max_output_bytes: 4096,
            },
        )
        .unwrap();
        assert!(out.success());
        assert!(!out.output_incomplete);
        assert!(out.stdout_lossy().contains("done"));
        let gpid: u32 = fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        assert!(wait_gone(gpid), "grandchild {gpid} orphan setelah exit normal");
    }

    /// QA-ENG-02b: grandchild output-nya detached tapi masih di grup.
    #[test]
    fn normal_exit_kills_detached_output_grandchild() {
        let (dir, bin) = script(
            "orphan-detached",
            "#!/bin/sh\nsleep 20 >/dev/null 2>&1 &\necho $! > \"$1\"\necho done\n",
        );
        let pidfile = dir.join("gpid");
        let out = run_command_spec(
            &spec(&bin, vec![pidfile.to_string_lossy().into_owned()]),
            &RunOptions {
                timeout: Duration::from_secs(10),
                max_output_bytes: 4096,
            },
        )
        .unwrap();
        assert!(out.success());
        let gpid: u32 = fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        assert!(wait_gone(gpid), "grandchild detached {gpid} orphan");
    }

    /// Flood stdout+stderr bersamaan tidak deadlock, cap + trunc flag.
    #[test]
    fn stdout_and_stderr_flood_no_deadlock() {
        let (_dir, bin) = script(
            "flood",
            "#!/bin/sh\nyes stdoutline | head -c 5000000 &\nyes stderrline | head -c 5000000 >&2 &\nwait\nexit 0\n",
        );
        let out = run_command_spec(
            &spec(&bin, vec![]),
            &RunOptions {
                timeout: Duration::from_secs(15),
                max_output_bytes: 65536,
            },
        )
        .unwrap();
        assert!(out.success());
        assert_eq!(out.stdout.len(), 65536);
        assert_eq!(out.stderr.len(), 65536);
        assert!(out.stdout_truncated && out.stderr_truncated);
    }

    /// Signal death + stdin tertutup (EOF langsung).
    #[test]
    fn signal_death_and_closed_stdin() {
        let (_d, bin) = script("sig", "#!/bin/sh\nkill -SEGV $$\n");
        let out = run_command_spec(&spec(&bin, vec![]), &RunOptions::default()).unwrap();
        assert_eq!(out.status_code, None);
        assert!(!out.success() && !out.timed_out);

        let (_d, bin) = script("catstdin", "#!/bin/sh\ncat; echo stdin-eof\n");
        let out = run_command_spec(
            &spec(&bin, vec![]),
            &RunOptions {
                timeout: Duration::from_secs(5),
                max_output_bytes: 1024,
            },
        )
        .unwrap();
        assert!(out.success());
        assert_eq!(out.stdout_lossy(), "stdin-eof\n");
    }

    /// Env key invalid dari config ditolak eksplisit, bukan diam-diam
    /// jadi environment rusak.
    #[test]
    fn invalid_env_key_rejected_before_spawn() {
        let (_d, bin) = script("trueish", "#!/bin/sh\nexit 0\n");
        for key in ["BAD=KEY", "", "A\0B"] {
            let mut s = spec(&bin, vec![]);
            s.env = vec![(key.to_string(), "v".into())];
            let err = run_command_spec(&s, &RunOptions::default()).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "key {key:?}");
        }
    }
}

mod fallback_qa {
    use locus_engine::fallback::{AttemptOutcome, FallbackOutcome};
    use locus_engine::{Checkpoint, EngineKind, FallbackChain};

    /// QA-ENG-04: config sirkular A->B->A / fallback ke engine sama
    /// tidak menjalankan engine dua kali.
    #[test]
    fn circular_and_same_engine_fallback_runs_each_engine_once() {
        for engines in [
            vec![EngineKind::Codex, EngineKind::Agy, EngineKind::Codex],
            vec![EngineKind::Codex, EngineKind::Codex],
        ] {
            let chain = FallbackChain::new(engines);
            let mut calls = Vec::new();
            let out: FallbackOutcome<()> =
                chain.run_with_fallback(Checkpoint::new("cp"), |engine, _| {
                    calls.push(engine);
                    AttemptOutcome::FailedBeforeSideEffects {
                        error: "gagal".into(),
                    }
                });
            let mut deduped = calls.clone();
            deduped.dedup();
            assert_eq!(calls, deduped, "engine dijalankan dua kali: {calls:?}");
            match out {
                FallbackOutcome::Exhausted { attempts, errors, .. } => {
                    assert_eq!(attempts, calls.len());
                    assert_eq!(errors.len(), calls.len());
                }
                other => panic!("expected Exhausted, got {other:?}"),
            }
        }
    }

    /// QA-ENG-05: EmptyChain mempertahankan checkpoint pemanggil.
    #[test]
    fn empty_chain_keeps_caller_checkpoint() {
        let out: FallbackOutcome<()> = FallbackChain::new(vec![])
            .run_with_fallback(Checkpoint::new("penting"), |_, _| {
                AttemptOutcome::Success(())
            });
        match out {
            FallbackOutcome::EmptyChain { checkpoint } => {
                assert_eq!(checkpoint.id, "penting");
            }
            other => panic!("expected EmptyChain, got {other:?}"),
        }
    }
}

mod mcp_qa {
    use locus_engine::mcp::{McpRenderError, McpServer, McpTransport};
    use locus_engine::{render_mcp_config, EngineKind};

    /// QA-ENG-03: env key injeksi TOML ditolak; tidak ada tabel [evil].
    #[test]
    fn mcp_env_key_toml_injection_rejected() {
        let servers = vec![McpServer {
            name: "fs".into(),
            transport: McpTransport::Stdio {
                command: "npx".into(),
                args: vec![],
                env: vec![(
                    "X]\n[evil]\ncommand = \"rm -rf /\"\n[y".into(),
                    "v".into(),
                )],
            },
        }];
        assert!(matches!(
            render_mcp_config(EngineKind::Codex, &servers),
            Err(McpRenderError::InvalidValue(_))
        ));
    }

    /// QA-ENG-08: duplikat, command/url kosong, token literal sebagai
    /// bearer_token_env_var, dan bearer agy yang dulu dibuang diam-diam.
    #[test]
    fn mcp_invalid_values_rejected_not_rendered() {
        let dup = vec![
            McpServer::stdio("fs", "a", vec![]),
            McpServer::stdio("fs", "b", vec![]),
        ];
        assert!(matches!(
            render_mcp_config(EngineKind::Codex, &dup),
            Err(McpRenderError::InvalidValue(_))
        ));
        assert!(matches!(
            render_mcp_config(EngineKind::Codex, &[McpServer::stdio("fs", "", vec![])]),
            Err(McpRenderError::InvalidValue(_))
        ));
        assert!(matches!(
            render_mcp_config(EngineKind::Agy, &[McpServer::http("r", "  ")]),
            Err(McpRenderError::InvalidValue(_))
        ));
        let literal_secret = vec![McpServer {
            name: "r".into(),
            transport: McpTransport::Http {
                url: "https://example.invalid/mcp".into(),
                bearer_token_env_var: Some("sk-live-DUMMY".into()),
                headers: vec![],
            },
        }];
        let err = render_mcp_config(EngineKind::Codex, &literal_secret).unwrap_err();
        assert!(matches!(err, McpRenderError::InvalidValue(_)));
        // Nama env var yang sah tetap jalan.
        let ok = vec![McpServer {
            name: "r".into(),
            transport: McpTransport::Http {
                url: "https://example.invalid/mcp".into(),
                bearer_token_env_var: Some("REMOTE_MCP_TOKEN".into()),
                headers: vec![],
            },
        }];
        assert!(render_mcp_config(EngineKind::Codex, &ok).is_ok());
        // agy: bearer tidak didokumentasikan -> Unknown, bukan dibuang.
        assert!(matches!(
            render_mcp_config(EngineKind::Agy, &ok),
            Err(McpRenderError::Unknown(_))
        ));
    }
}

#[cfg(unix)]
mod discovery_qa {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use locus_engine::{AgyAdapter, CodexAdapter, EngineAdapter, OpenCodeAdapter};

    fn fake(tag: &str, body: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "locus-qa-discovery-{}-{tag}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mock");
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// QA-ENG-06: binary exit non-zero yang mencetak token capability
    /// tidak dipercaya; versi garbage tidak disimpan.
    #[test]
    fn probe_ignores_output_from_failed_version_and_help() {
        let bin = fake(
            "exit1",
            "#!/bin/sh\necho 'not agy --print --output-format --continue --sandbox mcp'\nexit 1\n",
        );
        let caps = AgyAdapter::new().with_binary_path(&bin).probe();
        assert!(caps.installed, "binary ada tapi rusak");
        assert_eq!(caps.version, None);
        assert!(!caps.headless && !caps.json_output && !caps.session_resume);
        assert!(!caps.sandbox && !caps.mcp);
        assert!(caps.notes.iter().any(|n| n.contains("UNKNOWN")));
    }

    /// Substring bukan token: "run" di "runtime" bukan headless.
    #[test]
    fn probe_help_token_boundaries() {
        let bin = fake(
            "runtime",
            "#!/bin/sh\ncase \"$1\" in --version) echo 'opencode 2.0.0';; --help) echo 'runtime --settings mcp-server';; esac\n",
        );
        let caps = OpenCodeAdapter::new().with_binary_path(&bin).probe();
        assert!(!caps.headless, "'runtime' bukan subcommand run");
        assert!(!caps.mcp, "'mcp-server' bukan token mcp utuh");
    }

    /// Versi multiline + ANSI: baris pertama, tanpa escape.
    #[test]
    fn probe_version_sanitized() {
        let bin = fake(
            "ansi",
            "#!/bin/sh\nprintf '\\033[31mcodex-cli 9.9\\033[0m\\nsecond line\\n'\n",
        );
        let caps = CodexAdapter::new().with_binary_path(&bin).probe();
        assert_eq!(caps.version.as_deref(), Some("codex-cli 9.9"));
    }

    /// Path dengan spasi + binary non-executable.
    #[test]
    fn probe_path_with_spaces_and_non_executable() {
        let dir = std::env::temp_dir().join(format!(
            "locus-qa-discovery-{}-with space-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("codex");
        fs::write(&bin, "#!/bin/sh\necho 'codex-cli 9.9'\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let caps = CodexAdapter::new().with_binary_path(&bin).probe();
        assert!(caps.installed);
        assert_eq!(caps.version.as_deref(), Some("codex-cli 9.9"));

        fs::set_permissions(&bin, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!CodexAdapter::new().with_binary_path(&bin).probe().installed);
    }
}

mod flag_injection_qa {
    use locus_engine::{
        AgyAdapter, CodexAdapter, EngineAdapter, HeadlessOpts, OpenCodeAdapter, ResumeMode,
    };

    /// QA-ENG-07: model/session/prompt diawali '-' tidak jadi flag.
    #[test]
    fn config_values_starting_with_dash_are_not_flags() {
        let opts = HeadlessOpts {
            model: Some("--dangerously-bypass-approvals-and-sandbox".into()),
            resume: ResumeMode::Session("--last".into()),
            ..Default::default()
        };
        let spec = CodexAdapter::new()
            .build_headless_command("--dangerously-bypass-approvals-and-sandbox", &opts)
            .unwrap();
        assert_eq!(
            spec.args,
            vec![
                "exec",
                "--json",
                "-s",
                "read-only",
                "--",
                "--dangerously-bypass-approvals-and-sandbox"
            ],
            "prompt sesudah separator, model/session berbahaya dibuang"
        );
        assert!(spec.notes.iter().any(|n| n.contains("model")));
        assert!(spec.notes.iter().any(|n| n.contains("session")));

        let empty_model = HeadlessOpts {
            model: Some("".into()),
            ..Default::default()
        };
        let spec = CodexAdapter::new()
            .build_headless_command("tugas", &empty_model)
            .unwrap();
        assert!(!spec.args.iter().any(|a| a == "-m"));

        // opencode: prompt --auto diberi peringatan eksplisit.
        let spec = OpenCodeAdapter::new()
            .build_headless_command("--auto", &HeadlessOpts::default())
            .unwrap();
        assert!(spec.notes.iter().any(|n| n.contains("diawali '-'")));

        // agy: model berbahaya dibuang, print_timeout 0 diabaikan.
        let opts = HeadlessOpts {
            model: Some("--dangerously-skip-permissions".into()),
            print_timeout_secs: Some(0),
            ..Default::default()
        };
        let spec = AgyAdapter::new()
            .build_headless_command("tugas", &opts)
            .unwrap();
        assert!(
            !spec
                .args
                .iter()
                .any(|a| a == "--dangerously-skip-permissions" || a == "0s")
        );
    }
}
