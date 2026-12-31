# QA test matrix — 2026-12-31
VERIFIED real / PARTIAL / MOCK-TESTED fault-injection only / BLOCKED / FAILED.

Counts: baseline 116 passed, clippy 2 warnings → after QA 206 passed
0 failed, clippy 0. New: qa_agentic, qa_reliability, qa_fix_cli,
qa_rev_cli, qa_core, qa_security, qa_engine, qa_fix_engine,
qa_rev_engine, memory regressions. Skipped: none in cargo suite.
Blocked not run: authenticated engines, gh success, Herdr GUI,
real Windows/macOS, laptop numbers, age passphrase.

| Feature | Status |
|---|---|
| init/doctor/agents/status/board/kanban/summary/state | VERIFIED |
| task add/list/done/cancel/start/depends, inbox, memory CRUD/backup/restore/consolidate | VERIFIED |
| memory budgets 2048/4096 | VERIFIED crate / PARTIAL product (CLI never calls retrieve_for) |
| cap-2 + approval launch | MOCK-TESTED (fake engine; flock/grant real) |
| Michie autonomous routing | PARTIAL manual assignment only |
| worker fixture work (Sweet/Suro/Alexandra/Dipan) | BLOCKED no auth engine |
| wrong-output detection | FAILED false summary accepted |
| interrupted cleanup | MOCK-TESTED PDEATHSIG/watchdog |
| codex probe/auth-fail/parser | VERIFIED unauth; authenticated BLOCKED |
| agy/opencode | MOCK-TESTED / real BLOCKED |
| Herdr mods/layout/plugin/state/dormant | VERIFIED headless; visual BLOCKED |
| GitHub PR/issues | PARTIAL unauth verified, success BLOCKED |
| age encrypted backup | VERIFIED API / FAILED CLI surface |
| Windows/macOS | PARTIAL CI only, lock race OPEN |
| same-repo isolation | FAILED |

Reproduce:
  export PATH=$HOME/.cargo/bin:$PATH
  cargo test --workspace && cargo clippy --workspace --all-targets
  cargo build --release -p locus-cli
  H=$(mktemp -d); ./target/release/locus --home $H init
  ./target/release/locus --home $H launch --agent sweet --headless --prompt x
  # refused without --approve, summary printed, nothing spawned
  scripts/measure.sh target/release/locus
