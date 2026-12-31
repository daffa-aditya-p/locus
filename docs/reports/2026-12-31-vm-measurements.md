# Measurement report — 2026-12-31, build VM (not user laptop)

Host: Linux x86_64 VM, ~0.5 GiB RAM available at build time, rustc 1.101.0.
Herdr, agy, opencode not installed here; codex-cli 0.164.0-alpha.9 present.

- `cargo test --workspace -j2`: 81 tests passed (core 40, engine 24,
  memory 11, cli 6) + 1 doc-test, 0 failed.
- clippy: not run — component not installed in this toolchain.
- Release build: `cargo build --release -p locus-cli -j2` in 1m25s.
- Binary size: 2,860,920 bytes (stripped, thin LTO).
- Startup `locus --help`: median 1.3 ms over 20 runs (min 1.2, max 2.6),
  python3 subprocess loop via scripts/measure.sh.
- Peak RSS `locus doctor`: 24,992 KB (getrusage RUSAGE_CHILDREN ru_maxrss, single run).
- Idle RSS/CPU: not measurable — locus CLI is short-lived (no daemon),
  process exits before /proc sampling; zero dormant processes by design
  for the CLI itself. Engine/Herdr idle cost not measured (not installed).
- Targets (30-100 MB supplementary idle, CPU <1%) remain targets,
  to verify on the user laptop per docs/LAPTOP-VALIDATION.md.

## Wave 2 rerun (same VM, after wave-2 changes)

- `cargo test --workspace -j2`: 114 tests passed (cli 13+2 crash,
  core 40+7 property, engine 8+3+24, memory 11+5, +1 doc-test), 0 failed.
- clippy: `cargo clippy --workspace --all-targets -j2 -- -D warnings`
  exit 0 (components installed locally in wave 2; CI lint job added).
  fmt gate deliberately not added (tree not rustfmt-clean; see ci.yml).
- Release binary: 2,910,392 bytes (was 2,860,920 wave 1).
- Startup `locus --help`: median 1.3 ms / 20 runs (min 1.2, max 1.9).
- RSS/idle: still not measurable for short-lived CLI; targets remain
  targets. Herdr headless install existed in /tmp during wave 2 but
  its idle cost was not measured — no number claimed.
- Concurrent `task add` x20: 20/20 tasks persisted (home lock; was 9/20
  before the fix, per hardening-wave2.md).
