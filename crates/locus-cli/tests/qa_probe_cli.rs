//! QA-PERF-02 (round 3) CLI wiring: doctor probes engines in
//! parallel and headless `launch --timeout` bounds probe + run.
//! Fake hanging binaries are fault injection only. Bounds are
//! generous (loaded VM): they prove "not the sequential sum".

#[cfg(unix)]
mod unix_probe_cli {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempHome(PathBuf);
    impl TempHome {
        fn new(tag: &str) -> TempHome {
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "locus-qa-probe-cli-{tag}-{}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            TempHome(path)
        }
    }
    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Fakebin dir where every named binary hangs on any argv.
    fn hanging_binaries(home: &Path, names: &[&str]) -> PathBuf {
        let dir = home.join("fakebin");
        fs::create_dir_all(&dir).unwrap();
        for name in names {
            let path = dir.join(name);
            fs::write(&path, "#!/bin/sh\nsleep 30\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    fn locus(home: &Path, bin_dir: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_locus"))
            .arg("--home")
            .arg(home)
            .args(args)
            .env_remove("LOCUS_HOME")
            .env_remove("LOCUS_EXTERNAL_API_ENDPOINT")
            .env("HOME", home)
            .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn combined(out: &Output) -> String {
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    /// 3 hanging engines: doctor costs ~one 5s probe budget, not
    /// 3x10s sequential (30.1s measured before the fix).
    #[test]
    fn doctor_probes_hanging_engines_in_parallel() {
        let h = TempHome::new("doctor");
        let bin_dir = hanging_binaries(&h.0, &["agy", "codex", "opencode"]);
        let start = Instant::now();
        let out = locus(&h.0, &bin_dir, &["doctor"]);
        let wall = start.elapsed();
        let text = combined(&out);
        assert!(text.contains("engine agy"), "{text}");
        assert!(text.contains("engine opencode"), "{text}");
        // Binary hang bukan "installed" sehat: capability UNKNOWN.
        assert!(text.contains("present, capabilities unknown"), "{text}");
        assert!(!text.contains("installed, version"), "{text}");
        assert!(
            wall < Duration::from_secs(10),
            "doctor with 3 hanging engines took {wall:?} (sequential was 30s)"
        );
    }

    /// `--timeout 2` with a binary hanging on probe AND run: total
    /// wall stays ~2s. Before: 10s probe + 2s run, outside budget.
    #[test]
    fn launch_timeout_bounds_probe_plus_run() {
        let h = TempHome::new("launch");
        let bin_dir = hanging_binaries(&h.0, &["agy"]);
        let init = locus(&h.0, &bin_dir, &["init"]);
        assert!(init.status.success(), "{}", combined(&init));
        let start = Instant::now();
        let out = locus(
            &h.0,
            &bin_dir,
            &[
                "launch",
                "--approve",
                "--headless",
                "--prompt",
                "kerja",
                "--timeout",
                "2",
                "--cwd",
                h.0.to_str().unwrap(),
            ],
        );
        let wall = start.elapsed();
        let text = combined(&out);
        assert!(
            text.contains("timeout: 2s total"),
            "summary must state total-budget semantics: {text}"
        );
        assert!(text.contains("timed out"), "{text}");
        assert!(
            wall < Duration::from_secs(5),
            "launch --timeout 2 took {wall:?} (probe used to add 10s)"
        );
    }
}
