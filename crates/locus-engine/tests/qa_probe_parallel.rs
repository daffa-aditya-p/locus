//! QA-PERF-02 (round 3): probe timeouts must not add up.
//! Before: probe_binary gave `--version` AND `--help` the full 5s
//! each (10s per hanging engine) and doctor probed 3 engines
//! sequentially = 30.1s measured. Now one total budget per engine
//! and `probe_all` probes in parallel.
//!
//! Fake binaries are fault injection only (sleep/echo), never
//! evidence about real engine CLIs. Timing bounds are generous:
//! this VM runs several agents in parallel, so assertions prove
//! "not N x budget", not exact wall time.

#[cfg(unix)]
mod unix_probe_parallel {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use locus_engine::{
        probe_all_with_binaries, AgyAdapter, CodexAdapter, EngineAdapter, EngineKind,
    };

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn fake(tag: &str, body: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("locus-qa-probe-{}-{tag}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mock");
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    const HANG: &str = "#!/bin/sh\nsleep 30\n";

    /// 3 hanging engines, 400ms budget each: parallel wall time is
    /// ~1 budget, decisively not 3 budgets (sequential would be
    /// >= 1.2s of pure timeout before any load slack).
    #[test]
    fn probe_all_hanging_engines_cost_one_budget_not_three() {
        let entries: Vec<(EngineKind, Option<PathBuf>)> =
            [EngineKind::Agy, EngineKind::Codex, EngineKind::OpenCode]
                .iter()
                .map(|k| (*k, Some(fake("hang", HANG))))
                .collect();
        let budget = Duration::from_millis(400);
        let start = Instant::now();
        let results = probe_all_with_binaries(&entries, budget);
        let wall = start.elapsed();
        assert_eq!(results.len(), 3);
        // Order preserved = input order.
        assert_eq!(results[0].0, EngineKind::Agy);
        assert_eq!(results[1].0, EngineKind::Codex);
        assert_eq!(results[2].0, EngineKind::OpenCode);
        for (_, caps) in &results {
            assert!(caps.installed, "binary exists, it just hangs");
            assert_eq!(caps.version, None);
            assert!(!caps.headless, "help timed out: capability UNKNOWN");
        }
        assert!(
            wall < budget * 2 + Duration::from_millis(800),
            "3 hanging probes took {wall:?}; parallel budget {budget:?} \
             (sequential would exceed 3 budgets)"
        );
    }

    /// A fast engine next to a hanging one returns its real
    /// capabilities; the hang does not poison or reorder results.
    #[test]
    fn probe_all_fast_engine_unaffected_by_hanging_neighbour() {
        let fast = fake(
            "fast",
            "#!/bin/sh\ncase \"$1\" in \
             --version) echo 'codex-cli 9.9';; \
             --help) echo 'usage: codex exec resume mcp --json -s --sandbox';; \
             esac\n",
        );
        let entries = vec![
            (EngineKind::Agy, Some(fake("hang2", HANG))),
            (EngineKind::Codex, Some(fast)),
            (EngineKind::ExternalApi, None),
        ];
        let start = Instant::now();
        let results = probe_all_with_binaries(&entries, Duration::from_millis(400));
        let wall = start.elapsed();
        assert_eq!(results[0].0, EngineKind::Agy);
        assert!(results[0].1.installed && results[0].1.version.is_none());
        assert_eq!(results[1].0, EngineKind::Codex);
        assert_eq!(results[1].1.version.as_deref(), Some("codex-cli 9.9"));
        assert!(results[1].1.headless && results[1].1.json_output);
        assert_eq!(results[2].0, EngineKind::ExternalApi);
        assert!(
            wall < Duration::from_millis(400) * 2 + Duration::from_millis(800),
            "wall {wall:?}"
        );
    }

    /// Deadline inside one probe: `--version` answers instantly,
    /// `--help` hangs. Total stays within the single budget
    /// (+ kill slack), not budget + another full timeout.
    #[test]
    fn probe_deadline_bounds_second_subcommand() {
        let bin = fake(
            "help-hangs",
            "#!/bin/sh\ncase \"$1\" in \
             --version) echo 'agy 9.9';; \
             --help) sleep 30;; \
             esac\n",
        );
        let budget = Duration::from_millis(400);
        let start = Instant::now();
        let caps = AgyAdapter::new()
            .with_binary_path(&bin)
            .with_probe_timeout(budget)
            .probe();
        let wall = start.elapsed();
        assert!(caps.installed);
        assert_eq!(caps.version.as_deref(), Some("agy 9.9"));
        assert!(!caps.headless, "help timed out: capability UNKNOWN");
        assert!(
            wall < budget + Duration::from_millis(900),
            "probe took {wall:?} for budget {budget:?}"
        );
    }

    /// `--version` hangs but `--help` answers: the half-budget cap
    /// on --version leaves room, so capabilities are still learned
    /// instead of the version hang eating the whole budget.
    #[test]
    fn probe_version_hang_does_not_starve_help() {
        let bin = fake(
            "version-hangs",
            "#!/bin/sh\ncase \"$1\" in \
             --version) sleep 30;; \
             --help) echo 'usage: agy -p --print --output-format --continue --sandbox mcp';; \
             esac\n",
        );
        let budget = Duration::from_millis(600);
        let start = Instant::now();
        let caps = AgyAdapter::new()
            .with_binary_path(&bin)
            .with_probe_timeout(budget)
            .probe();
        let wall = start.elapsed();
        assert!(caps.installed);
        assert_eq!(caps.version, None, "version timed out: UNKNOWN");
        assert!(
            caps.headless && caps.json_output && caps.sandbox,
            "help must still be probed after version hang: {caps:?}"
        );
        assert!(
            wall < budget + Duration::from_millis(900),
            "probe took {wall:?} for budget {budget:?}"
        );
    }

    /// Missing binaries and an empty list are instant, ordered.
    #[test]
    fn probe_all_missing_and_empty() {
        assert!(probe_all_with_binaries(&[], Duration::from_millis(100)).is_empty());
        let entries = vec![
            (
                EngineKind::Codex,
                Some(PathBuf::from("/nonexistent/definitely-not-codex")),
            ),
            (
                EngineKind::Agy,
                Some(fake("fast2", "#!/bin/sh\necho 'agy 1.0'\n")),
            ),
        ];
        let results = probe_all_with_binaries(&entries, Duration::from_millis(400));
        assert_eq!(results[0].0, EngineKind::Codex);
        assert!(!results[0].1.installed);
        assert_eq!(results[1].0, EngineKind::Agy);
        assert!(results[1].1.installed);
    }

    /// Fake yang mencatat pwd+env tiap pemanggilan ke file record
    /// (path absolut ditanam di script, karena cwd probe netral).
    fn recording_fake(tag: &str) -> (PathBuf, PathBuf) {
        let bin = fake(tag, "#!/bin/sh\nexit 0\n");
        let record = bin.parent().unwrap().join("record.txt");
        let script = format!(
            "#!/bin/sh\n{{ pwd; env; echo ---; }} >> '{}'\n\
             case \"$1\" in \
             --version) echo 'codex-cli 9.9';; \
             --help) echo 'usage: codex exec resume mcp --json -s --sandbox';; \
             esac\n",
            record.display()
        );
        fs::write(&bin, script).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        (bin, record)
    }

    /// Probe tidak jalan di cwd invoker dan tidak mewarisi env
    /// penuh: pwd adalah temp dir netral yang dibersihkan setelah
    /// probe, dan env hanya allowlist (+ TMP*/PWD probe, + var
    /// yang ditambah shell sendiri).
    #[test]
    fn probe_runs_in_neutral_cwd_with_minimized_env() {
        let (bin, record) = recording_fake("record");
        let caps = CodexAdapter::new()
            .with_binary_path(&bin)
            .with_probe_timeout(Duration::from_secs(5))
            .probe();
        assert!(caps.installed && caps.capabilities_known, "{caps:?}");
        assert!(caps.headless, "{caps:?}");
        let text = fs::read_to_string(&record).unwrap();
        let invoker = std::env::current_dir().unwrap();
        let invoker = invoker.canonicalize().unwrap_or(invoker);
        let mut pwds = Vec::new();
        for chunk in text.split("---\n").filter(|c| !c.trim().is_empty()) {
            let mut lines = chunk.lines();
            let pwd = lines.next().unwrap().trim().to_string();
            pwds.push(pwd.clone());
            assert_ne!(
                PathBuf::from(&pwd)
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from(&pwd)),
                invoker,
                "probe jalan di cwd invoker"
            );
            assert!(pwd.contains("locus-probe-"), "pwd bukan temp probe: {pwd}");
            assert!(
                !PathBuf::from(&pwd).exists(),
                "direktori probe tidak dibersihkan: {pwd}"
            );
            for line in lines {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                assert!(
                    matches!(
                        key,
                        "PATH"
                            | "PATHEXT"
                            | "HOME"
                            | "USERPROFILE"
                            | "APPDATA"
                            | "LOCALAPPDATA"
                            | "SystemRoot"
                            | "windir"
                            | "ComSpec"
                            | "LANG"
                            | "LC_ALL"
                            | "LC_CTYPE"
                            | "TMPDIR"
                            | "TEMP"
                            | "TMP"
                            | "PWD"
                            | "_"
                            | "SHLVL"
                    ),
                    "env {key} bocor ke probe:\n{text}"
                );
                if key == "PWD" || key == "TMPDIR" {
                    assert_eq!(value, pwd, "{key} harus direktori probe");
                }
            }
            assert!(chunk.contains("PATH="), "PATH hilang dari probe:\n{text}");
        }
        assert_eq!(pwds.len(), 2, "--version + --help tercatat:\n{text}");
    }

    /// Override cwd/env eksplisit dipakai apa adanya: cwd tidak
    /// dihapus, env persis yang diberikan (tetap di-clear dulu).
    #[test]
    fn probe_cwd_env_override_used_as_is() {
        let (bin, record) = recording_fake("record-override");
        let cwd = bin.parent().unwrap().join("probe-cwd");
        fs::create_dir_all(&cwd).unwrap();
        let caps = CodexAdapter::new()
            .with_binary_path(&bin)
            .with_probe_timeout(Duration::from_secs(5))
            .with_probe_cwd(&cwd)
            .with_probe_env(vec![
                (
                    "PATH".to_string(),
                    std::env::var("PATH").unwrap_or_default(),
                ),
                ("LOCUS_QA_MARKER".to_string(), "hadir".to_string()),
            ])
            .probe();
        assert!(caps.installed && caps.capabilities_known, "{caps:?}");
        assert!(cwd.exists(), "cwd override ikut terhapus");
        let text = fs::read_to_string(&record).unwrap();
        assert!(text.contains("LOCUS_QA_MARKER=hadir"), "{text}");
        let pwd = text.lines().next().unwrap().trim();
        assert_eq!(
            PathBuf::from(pwd).canonicalize().unwrap(),
            cwd.canonicalize().unwrap()
        );
    }

    /// Binary ada tapi --help gagal: installed, capability UNKNOWN
    /// (doctor tidak boleh melabeli ini "installed" sehat).
    #[test]
    fn probe_help_failure_capabilities_unknown() {
        let bin = fake(
            "help-fails",
            "#!/bin/sh\ncase \"$1\" in \
             --version) echo 'codex-cli 9.9';; \
             --help) echo rusak >&2; exit 3;; \
             esac\n",
        );
        let caps = CodexAdapter::new()
            .with_binary_path(&bin)
            .with_probe_timeout(Duration::from_secs(5))
            .probe();
        assert!(caps.installed, "{caps:?}");
        assert!(!caps.capabilities_known, "{caps:?}");
        assert_eq!(caps.version.as_deref(), Some("codex-cli 9.9"));
        assert!(!caps.headless);
    }
}
