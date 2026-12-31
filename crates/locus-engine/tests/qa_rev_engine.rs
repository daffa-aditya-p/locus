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
    }
}

/// QA-REV-06: timeout absurd lewat API tidak boleh panic overflow
/// setelah spawn; di-clamp ke MAX_RUN_TIMEOUT dan proses selesai normal.
#[test]
fn rev06_huge_timeout_via_api_does_not_panic() {
    let out = run_command_spec(
        &spec("sh", vec!["-c".into(), "echo halo".into()]),
        &RunOptions {
            timeout: Duration::from_secs(u64::MAX),
            max_output_bytes: 1024,
        },
    )
    .expect("run dengan timeout u64::MAX");
    assert!(out.success(), "status {:?} timed_out={}", out.status_code, out.timed_out);
    assert!(out.stdout_lossy().contains("halo"));
}
