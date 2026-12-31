# Hardening — wave 2

> **Integration update (parent, wave 2):** all 4 bugs below were fixed before commit — TOML depth caps (key 32 / array 64), `assign` cap check, memory `add` under BEGIN IMMEDIATE, CLI home lock for task/inbox/memory/state (20 parallel adds now persist 20/20; kill -9 lock released by kernel via flock on Unix — dead-pid check on Windows; the original dead-pid-only check had no macOS liveness test, so a killed holder wedged the next command there until fixed). Clippy derivable-impls fixed via derive(Default), so CI clippy gate has no allows. Property test exclusion removed + regression test added.


Scope: CI lint/audit gates, property/fuzz-ish tests, SQLite contention,
crash recovery, encrypted-backup behavior. No `src/` changes in this
wave (other agents own engine/cli; core/memory `src/` untouched) — bugs
found are reported below with reproductions, not fixed here.

Base: `main` at `b57632b`. Toolchain: rustc/cargo 1.101.0;
`rustup component add clippy rustfmt` succeeded in this VM
(clippy 0.1.101, rustfmt 1.12.0-stable), so both gates were checked
locally before any CI change.

## CI decisions (`.github/workflows/ci.yml`)

### Clippy: gate added, one documented allow

`cargo clippy --workspace --all-targets -- -D warnings` on the base
tree fails with exactly **2 warnings**, both
`clippy::derivable-impls` (manual `Default` impls):
`crates/locus-core/src/lifecycle.rs:185` (`LifecycleState`) and
`crates/locus-core/src/task.rs:49` (`Priority`). Nothing else in the
workspace warns.

Fixing those is a `src/` change owned by another agent, so the new
`lint` job runs:

```
cargo clippy --workspace --all-targets -j2 -- -D warnings -A clippy::derivable-impls
```

Verified exit 0 locally, including the new hardening tests (clippy
caught one `manual_range_patterns` in them during development; fixed).
The allow and its removal condition are commented in the workflow.
Once the two impls become `#[derive(Default)]` + `#[default]`, delete
the `-A` and the gate is plain `-D warnings`. Ubuntu-only job,
standard runner, `contents: read` unchanged, actions pinned to major
tags as in the existing file (`dtolnay/rust-toolchain@stable` with
`components: clippy`).

### rustfmt: gate NOT added (tree is not clean)

`cargo fmt --all -- --check` on the base tree: exit 1, **129 diff
hunks across 12 files** (cli `main.rs` 43, memory `lib.rs` 27, engine
`lib.rs` 18, engine tests 9, core `config.rs` 9, …; 1750 lines of
diff). Gating fmt now would make CI red until someone reformats, and
mass-reformatting in this wave would bury other agents' in-flight
diffs. Decision: no fmt gate yet; the workflow comment records the
one-step path — a single deliberate `cargo fmt --all` commit by the
integrator, then add `rustfmt` to the lint job's components and a
`cargo fmt --all -- --check` step. The three new test files in this
wave are rustfmt-clean individually (checked with `rustfmt --check`).

### cargo audit: gate added, not run locally

`cargo-audit` is not installed in this VM, and compiling it from
source here (`cargo install cargo-audit`) is heavy for this machine's
available RAM, so the audit itself was **not executed locally**; an
attempted cross-check of the 36 registry packages in `Cargo.lock`
against the OSV API timed out and was not retried. The new `audit`
job therefore gets its first real verification on its first CI run —
if it goes red, that is a genuine RustSec advisory against the locked
set, not a broken gate.

Implementation choice: `taiki-e/install-action@v2` with
`tool: cargo-audit` (prebuilt binary, same major-tag pinning style as
the rest of the file), then plain `cargo audit`, which fails the job
on any known vulnerability. Deliberately not `rustsec/audit-check`:
that action reports through a GitHub check run and needs
`checks: write` plus a token; this workflow stays `contents: read`
and secret-free. Unmaintained/yanked warnings print but do not fail
(cargo audit default); `--deny warnings` would be a separate policy
decision.

## New tests

All deterministic (fixed seeds, hand-rolled xorshift64*, no new
crates), bounded to run in ~2s total locally.

### `crates/locus-core/tests/hardening_property.rs` (6 tests)

- **Generated TOML round-trip** (600 docs): random tables, sections,
  nested tables, arrays of tables, hostile strings (quotes, `#`, `=`,
  newlines, control chars, unicode), `i64::MIN/MAX`. Serialize with a
  test-local serializer → `parse_toml` → value must be identical.
- **Mutated TOML** (4000 mutations of a seed doc: delete/insert/
  replace/duplicate-slice): parser never panics; every successful
  parse round-trips through serialize→parse unchanged; error line
  numbers are in range. A coverage guard asserts >100 mutations still
  parse, so the round-trip half cannot go vacuous.
- **Garbage TOML** (4000 random strings): same no-panic/round-trip
  assertions.
- **Config round-trip** (300 configs): `default_locus` with hostile
  strings in workspace/agent fields, random budgets/caps;
  `to_toml_string` → `from_toml_str` must be equal. One intentional
  normalization found: `model = Some("")` (or whitespace) parses back
  as `None` (`config.rs` `agent_from_table`, covered by its own
  tests), so the doc comment claiming `to_toml_string` "round-trips
  to an equal config" is only true modulo that case. Test normalizes
  before comparing; doc wording is the integrator's to fix.
- **Lifecycle sequences** (2000 × 40 random transitions):
  `transition_to` succeeds iff `can_transition_to`, failures leave
  state unchanged and report the right `from`/`to`, no
  self-transitions, no dead ends, `parse(as_str())` round-trips, and
  every state can reach `Dormant` (BFS over `allowed_next`).
- **Queue operation sequences** (120 rounds × 160 random ops, cap 2,
  coordinator `michie`): insert (sometimes pre-active, sometimes with
  dependencies), start, transition, complete, cancel, fail, recover,
  requeue, start_next, assign, remove. After **every** op:
  `active_worker_count() <= cap`, count agrees with a manual recount,
  ids and `created_seq`s unique and positive. After every **rejected**
  op: queue snapshot (id/state/assignee/checkpoint) is unchanged.
  One exclusion, documented in the test: assigning an *active* task to
  a non-coordinator is skipped because of bug 2 below.

### `crates/locus-memory/tests/hardening_contention.rs` (5 tests)

Semantics under test are the crate's stated ones: WAL +
`busy_timeout = 5000ms` + `synchronous = NORMAL`, so concurrent
writers on separate connections serialize inside SQLite and no
`SQLITE_BUSY` escapes at this scale. Tests fail loudly rather than
retrying if that stops holding.

- **Threads**: 8 threads × 25 unique entries (~1 KiB bodies), each
  with its own `MemoryStore` on the same file, released by a barrier.
  All adds succeed; final count 200; `integrity_check` ok; FTS search
  saturated at the 50 limit.
- **Same-title contention**: 8 threads × 20 updates of one
  `(namespace, title)`. Converges to exactly 1 row holding some
  writer's body, integrity ok. (Returned-id correctness under this
  race is bug 3 — deliberately not asserted until fixed.)
- **Processes**: parent re-execs the test binary 4× (env-var child
  mode), 25 entries each. All children exit 0; final count 100;
  integrity ok.
- **Plain backup/restore**: `backup_to` round-trip into a diverged
  store; second backup to the same path returns `BackupExists`;
  restoring a garbage file errors and leaves the live DB untouched
  (count and integrity verified after).
- **Encrypted backup / age**: `age` is **not on PATH in this VM**
  (`which age` empty; `apt-cache policy age` shows no candidate), and
  nothing was installed. The backup API does exist
  (`backup_encrypted_to_recipient` / `restore_encrypted_with_identity`,
  plus passphrase variants). The test branches on `age_available()`:
  absent → asserts `EncryptedBackupUnavailable` and that no
  destination file is left behind; present (with `age-keygen`) →
  real recipient-encrypt → ciphertext starts with
  `age-encryption.org`, plaintext marker absent from ciphertext →
  identity-restore → entries and integrity verified. The present-age
  path has therefore **not** been executed in this VM; it will run
  wherever age is installed (developer machines; CI runners do not
  ship age by default, so CI will exercise the unavailable path).

### `crates/locus-cli/tests/hardening_crash.rs` (2 tests)

- **Kill mid-mutation** (48 iterations): init a temp home, seed a
  task, then repeatedly spawn `task add` (rewrites `tasks.toml` then
  `state.json`) or `state` (rewrites `state.json`), kill after a
  seeded 0–2 ms delay (`Child::kill` = SIGKILL/TerminateProcess,
  portable, no cfg needed), reap, then assert: `state.json` is valid
  JSON (test-local depth-capped validator) with `schema_version: 1`,
  `config.toml` parses as a `Config`, `tasks.toml`/`inbox.toml` parse
  as TOML, and the CLI recovers unaided (`status` and `state` exit
  0). Seed task must survive all 48 kills. Passed 5/5 repeat runs.
  This validates the tmp+rename `atomic_write` design for process
  crashes. It does **not** cover OS/power loss: `atomic_write` never
  fsyncs the file or directory, so rename atomicity is not a
  durability guarantee across power failure (see limitations).
- **Idempotent init + missing snapshot**: second `init` keeps config
  and tasks; deleting `state.json` is regenerated by `state`, and
  `status` works without it.

## Bugs found (not fixed here — `src/` owned by others)

### 1. TOML parser stack-overflows on deeply nested input (abort, not error)

`parse_toml` recursion (`Cursor::parse_value`/`parse_array`,
`insert_dotted`, `ensure_table`, `into_public`) has no depth limit.
A hostile or accidental `config.toml` aborts the whole process:

```
$ python3 -c "open('config.toml','w').write('x = ' + '['*20000 + ']'*20000)"
$ locus --home . status
thread 'main' has overflowed its stack
fatal runtime error: stack overflow, aborting   # exit 134
```

Depth 4000 parses; 20000 aborts (debug build; threshold is
stack-size dependent). A 20000-segment dotted key
(`a.a.a.… = 1`) aborts the same way. Expected: `ConfigError` with a
line number. Fix direction: depth cap (e.g. 128) in `parse_value`,
`parse_key_path`/`insert_dotted`, and section paths, or explicit
stack. The property tests bound nesting depth ≤3 and mutation growth
so they don't trip this; add a regression test with the fix.

### 2. `TaskQueue::assign` can break the worker cap

`insert`/`start`/`transition` cap-check, but `assign` does not.
Reassigning an *active coordinator* task (exempt) to a worker while
the cap is full pushes active workers over the cap. Verified with a
temporary probe test (removed after):

```
cap=2, sweet+suro Working (2 active), michie Working (exempt)
assign("c", Some("sweet"))  ->  active_worker_count() == 3
```

Fix direction: in `assign`, if the task is active, currently
coordinator-exempt, and the new assignee is not, require a free slot
(`QueueError::ConcurrencyLimit`). The queue property test skips this
one op shape and says why; tighten it when fixed.

### 3. Concurrent same-title `add` returns id 0 / `created=true` wrongly

`MemoryStore::add` SELECTs for an existing `(namespace, title)`,
upserts, and when the SELECT saw no row reports
`last_insert_rowid()`. A writer that loses the insert race upserts
(update path) on a connection whose `last_insert_rowid` is still 0,
so `AddOutcome { id: 0, created: true }` is returned for a row
another connection created. Reproduced by the same-title contention
test's first version: `add returned id 0, but no such entry exists`.
No data loss or corruption — the row itself converges correctly —
but callers trusting the returned id (e.g. to pin or delete) act on
a nonexistent entry. Fix direction: single
`INSERT … ON CONFLICT … RETURNING id` (and derive `created` from a
pre-check inside the same statement/transaction), or re-SELECT the
id after upsert. Same read-then-write shape means the trust-downgrade
check is also racy in principle (inferred from code, not reproduced):
an external-trust writer could pass the check against a stale read
and overwrite a user-trust entry via the upsert. The
`RETURNING`/transaction fix closes both.

### 4. Concurrent CLI mutations silently lose updates (no interprocess lock)

`task add` (likewise inbox/state writers) is read-modify-write of
`tasks.toml` with atomic rename but no locking, and `next_id` is
derived from the file contents. Reproduced:

```
$ locus init
$ for i in $(seq 1 20); do locus task add "race task $i" & done; wait
$ grep -c '^\[\[tasks\]\]' tasks.toml
9        # 11 of 20 adds silently lost; files themselves never torn
```

Memory writes don't have this problem (SQLite). Fix direction: an
advisory lock file around home mutations (e.g. `flock`-style via a
lockfile crate or `OpenOptions::create_new` spinlock with stale
detection), or move tasks/inbox into SQLite. Until then, concurrent
`locus` invocations against one home are unsafe for task/inbox
mutation — worth stating in user-facing docs.

## Limitations / not covered

- **Power-loss durability**: no fsync in `atomic_write`; crash test
  covers process kill only.
- **age-present path unexecuted** in this VM (age absent); the test
  is real where age exists but has only run its unavailable branch
  here.
- **cargo audit unexecuted** locally (see CI section); first CI run
  is the verification.
- **Windows/macOS**: tests are written portably (`Child::kill`,
  `std::env::temp_dir`, no Unix-only APIs) but were only run on
  Linux here; CI matrix is the check. The process-contention test
  re-execs the test binary, which works on all three.
- Property tests are seeded fuzzing, not coverage-guided fuzzing;
  they bound input size/depth to stay fast and to avoid bug 1.

## Verification

```
cargo test -p locus-core -p locus-memory -p locus-cli -j2
# locus-cli:    13 unit + 2 hardening_crash
# locus-core:   40 unit + 6 hardening_property + 1 doc
# locus-memory: 11 unit + 5 hardening_contention
# total: 78 passed, 0 failed (~5s wall including build; new tests ~2s)

cargo clippy --workspace --all-targets -j2 -- -D warnings -A clippy::derivable-impls
# exit 0

cargo fmt --all -- --check   # exit 1, 129 hunks / 12 files (base tree)
rustfmt --check <3 new test files>   # clean
```

Note: during this wave other agents had in-flight edits in the
working tree (notably `crates/locus-cli/src/main.rs`); the crash
tests and clippy gate above also passed against that tree, but the
fmt/clippy counts quoted are from the clean `b57632b` base.
