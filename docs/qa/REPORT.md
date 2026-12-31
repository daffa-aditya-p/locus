# LOCUS massive QA report — 2026-12-31

Baseline `d214685`: 116 tests, clippy 2 unused-dep warnings.
After QA: **206 tests passed, 0 failed, clippy 0 warnings**, 53 local
commits on main (Indonesian messages, no Co-Authored-By), not pushed
(parent pushes with user credential). Details: [BUGS.md](BUGS.md),
[TEST-MATRIX.md](TEST-MATRIX.md), [BENCHMARKS.md](BENCHMARKS.md),
[LIMITATIONS.md](LIMITATIONS.md).

## Team / method

7 parallel finders in isolated worktrees/scopes (Agentic+UX, Memory,
Engine, Concurrency/Core, Security, Herdr+Cross-platform,
Reliability+Performance), finder fixes only inside its file scope;
2 round-2 fixers for cross-scope P0/P1; 1 independent reviewer
(finder != verifier) who falsified 3 claims; 2 audit-round-2 fixers
for reviewer P1/P2. Mock/fake engines = fault injection only, never
agentic evidence. Authenticated engines unavailable = BLOCKED.

Environment honesty: codex 0.164.0-alpha.9 present unauthenticated,
agy/opencode absent, gh unauthenticated, Herdr reinstalled headless
(app 0.1.21/hc 0.1.23/TUI 0.9.5, install-script sha256 matched wave-2
doc), age v1.4.0 in /tmp. VM ~1.5 vCPU shared; /tmp tmpfs filled by
parallel agents mid-run (target dirs moved, noted by agents).

## Headline bugs fixed

P0: approval gate could be disabled by config (`require_approval=[]`
→ Allow all sensitive) and was never wired into `launch` at all.
Now: hard floor in policy, single-use target-bound grants, `launch`
requires `--approve` (worker and coordinator), explicit sandbox/cwd,
summary printed before spawn.

P1: cap-2 not enforced at launch and status lied (0/2 while 3 ran);
later split-brain between in_progress tasks and live launches —
now unified accounting with bound-task dedup. Memory budget
2048/4096 unenforced (export was 10,066 tokens); secrets stored
plaintext in memory DB/backup (redaction rewritten after reviewer
found env/JSON/URL/JWT/Stripe/ASIA + unicode-index bypasses);
fake-schema/malicious-trigger/expression-index restore damaging or
bloating live DB; engine grandchild orphans on timeout/exit and
interactive-launch orphans on locus kill (PDEATHSIG+watchdog, unix);
fallback circular ran engine twice; flag injection via model/session;
MCP env-key TOML injection; dependency-gate bypass + false completion
in TaskQueue; cubic task insert (97.5s→0.19s @2000); quadratic CLI
task load (add 21.5s@10k → O(n)); mods trusting schema 999/future
timestamps; install.sh ignoring LOCUS_HOME; CI floating actions +
unvalidated release assets.

## Results by area

- Agentic/UX: fresh-HOME real flow verified; depends/start/launch
  --task added; worker fixture work BLOCKED (no auth); false-summary
  detection FAILED (open design).
- Memory: corpus 100/1k/10k/100k correctness 200/200 each; budgets,
  isolation, redaction, consolidation, age backup verified;
  common-word search 100k p50 162ms open.
- Engine: parser fuzz no panics; soft-deny verdict; probe distrusts
  failed output; cancel token; real codex auth-failure = 401
  reconnect loop (timeout load-bearing).
- Concurrency: property 12k ops invariants; multi-process 50/50 no
  lost update; same-repo isolation FAILED (no worktree/snapshot).
- Security: red team above; prompt-injection/command-injection/
  duplicate-key attacks failed against defenses (verified).
- Herdr: real headless check/layout/mods/state/dormant verified;
  screenshot BLOCKED.
- Reliability: kill/corrupt/disk-full/read-only/backup faults;
  restore atomic + safety backup; doctor honest.
- Performance: binary 3.0MB, status 3.6ms, CLI RSS ~10.7MiB (not app
  RSS), soak 60s stable; sequential probe timeouts open.
- Cross-platform: CI pinned + assets/smoke jobs (not yet run on
  GitHub); Windows lock race + PATHEXT open.

## Independent review

Reviewer verdict on first integration: not pushable — REV-01
interactive orphan, REV-02 redaction bypasses, REV-03 cap
split-brain (all P1), plus REV-04/05/06 P2. All fixed in audit
round 2 with regression tests; suite 206/206. Remaining reviewer
P3s recorded in BUGS.md (duplicate-start manual edit, --help lock
skip, search --all-namespaces scope, config typo silence, watchdog
pid-reuse window, backup rename fallback race, no dir fsync).

## Round 3 (2026-12-31, base 2ba6e2e)

6 parallel fixers in isolated worktrees, integrated by cherry-pick
(13 commits incl. merge fix), suite 206→271 passed 0 failed 1 ignored
(303 after review fixes),
clippy 0. Closed: QA-AG-11 verifier gate (`locus verify`: claimed
files must be git-changed, declared test command rerun by verifier
under --approve, fake claim/files/output/test-report rejected in real
git fixtures; `task done` needs latest PASS or marked
--force-unverified); CORE-X1 same-repo isolation (per-task worktree /
bounded snapshot, merge-back --approve with conflict pre-check,
`launch --isolate`); memory budgets wired into headless launch
(2048/4096 enforced on rendered block, provenance, redaction,
namespace scope, --no-memory; export-core budget too); Windows lock
stale-claim race (atomic rename claim + ownership token) and PATHEXT
(env order, .com, .cmd/.bat shim spawn) — Windows compile still
awaits CI, no target in VM; PERF-02 parallel probe (doctor hang
30.06→5.11s, launch --timeout is probe+run total 15→5.09s, github
30→15.02s); QA-MEM-11 two-phase FTS search (100k common-word p50
109.3→96-103ms same corpus; exact-bm25 floor ~90-96ms, schema
unchanged after detail=column etc. measured worse). BLOCKED items
unchanged: authenticated engines, Herdr visual, gh success, laptop
numbers. Independent review (finder != verifier) then falsified
several claims: P1 snapshot merge wrote outside source via symlinked
parent dir (+hardlink victim); P2 verifier WEAK downgrade in git
repos (GIT_DIR/PATH), evidence not rechecked after test, lifecycle/
dependency bypass, subdir path escape; forged worktrees.toml records
drove remove/merge; probing ran engines in invoker cwd with full env
(test pollution reproduced); memory title could close the delimiter
block; Windows lock 30s age-break could break live locks during long
snapshot holds; remove silently discarded ignored/mode/excluded
work. All fixed in 13 review-fix commits with regression tests
(303 passed, clippy 0, no pollution). Residuals honestly kept:
verifier has no baseline (stale dirty file + trivial test passes;
evidence consistency only, PASS no expiry, assignee unenforced
without --agent); Windows lock rename-claim window narrowed, not
eliminated, and Windows compile still awaits CI; snapshot merge
TOCTOU narrowed not eliminated; FTS at exact-bm25 floor.

## Blockers / next

Authenticated engine + gh, Herdr GUI, laptop measurements, Windows
machine. Design decisions: age CLI, inbox sender. (Verifier gate, worktree
isolation, memory launch wiring done round 3.) Laptop checklist in LIMITATIONS.md.
