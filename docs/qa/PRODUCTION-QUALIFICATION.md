# Production qualification — 2026-12-31

Branch `kualifikasi-produksi`, base `ddbec4a` (303 tests); round 1:
309 passed. Round 2 (main, base `a58886d`): **342 passed, 0 failed,
1 ignored, clippy 0** (`cargo test`, `cargo clippy --all-targets
-- -D warnings`).
Verdict: **release candidate / partial — NOT production-ready.**
Statuses: VERIFIED / PARTIAL / MOCK-TESTED / BLOCKED / FAILED.

## Agentic execution gate — BLOCKED (exact credential needed)

Env check (names only, values never read): no OPENAI/ANTHROPIC/
GEMINI/GOOGLE/GROQ/OPENROUTER API key set; `codex` present but
unauthenticated; `agy`/`opencode` absent. No credential extracted,
no auth bypassed.

Implemented and ready: `engine = "api"` real OpenAI-compatible
`POST /chat/completions` (`crates/locus-engine/src/api.rs`) over
HTTPS via system curl (TLS verification on). Key from env var
*named* by `LOCUS_EXTERNAL_API_KEY_ENV`, passed via curl stdin
config — never argv/file/log/body. http only loopback; endpoint
userinfo refused. Text-only, no tool loop (stated in approval
summary). Identity (label/role/specialty/personality/language/
skills) injected headless (system role for API, delimited preamble
for CLI engines); memory block (2048/4096, namespace-scoped,
redacted) in same request. MOCK-TESTED: loopback server test +
manual CLI run (identity + pinned memory in request, auth header
present, key absent from body/output). Transport proof, not
provider E2E.

Unblock with ONE of: authenticated codex/agy/opencode login, or
`LOCUS_EXTERNAL_API_ENDPOINT=https://…/v1` +
`LOCUS_EXTERNAL_API_KEY_ENV=<NAME>` + `<NAME>=<key>` +
`LOCUS_EXTERNAL_API_MODEL=<model>`. Then laptop procedure:
coordinator → worker → brief → real engine → artifact →
`locus verify` → memory → termination.

## Identity / display name — VERIFIED

Coordinator is a role: stable `id`+`role`+`memory_namespace` are
identity; `name`/`display_name` presentational. Default id
`coordinator`, empty name → `Coordinator`; set → `Name —
Coordinator`. `locus agents rename <id> [name]` changes only the
display name (canonical config rewrite, comments dropped, stated
in help). Legacy personal id/name/namespace load verbatim; label
gains role suffix; memory/tasks/permissions unchanged. Workers
same rule. No personal name in runtime/UI/routing (only legacy
test fixtures, historical docs, LICENSE). Herdr agents mod renders
roster solely from state.json.

## Capability matrix

| Requirement | Path | Status |
|---|---|---|
| init/doctor/agents/status/board/kanban/summary/state | CLI; doctor warns unwired keys | VERIFIED |
| Task lifecycle/depends/cap-2 | CLI store + launch slots (core TaskQueue test-only) | VERIFIED |
| Launch approval | hard floor, single-use grant, --approve | MOCK-TESTED |
| Approval push/merge/PR/etc in-run | PATH shims in launch block 8/10 sensitive kinds pending one-time grant (`locus approval list/grant/deny`); outside_scope via sandbox; spending unenforced; absolute-path/unshimmed bypass, agent with write access to LOCUS home can forge grant (same-uid limit) | PARTIAL |
| Identity/personality/skills | headless injection; interactive none | PARTIAL |
| Memory CRUD/search/budgets/backup/restore/delete/consolidate | SQLite FTS5 + age CLI | VERIFIED |
| Markdown source of truth | SQLite store, export-core only | FAILED |
| Verifier gate | rerun tests, git-changed files; no baseline | PARTIAL |
| Same-repo isolation | worktree/snapshot merge --approve | VERIFIED |
| codex | probe + JSONL parser wired (turn.failed/usage) | PARTIAL/BLOCKED auth |
| agy/opencode | docs adapters, binaries absent | MOCK-TESTED/BLOCKED |
| api | chat-completions adapter | MOCK-TESTED/BLOCKED credential |
| Autonomous coordinator routing | `locus coordinate [--dry-run]`: deterministic specialty-overlap routing, cap/deps/idle enforced, assignment messages; engine launch still separate approved step, no LLM routing | PARTIAL |
| Messaging/handoff | `locus message send/list`, persistent messages.toml, coordinator-sees-all visibility + per-task cap | VERIFIED |
| MCP spawn/allowlist | `launch --mcp` + `locus mcp list/render`: <home>/mcp-servers.toml, enabled+allowlist only, codex `-c` overrides, agy/opencode workspace config file (refuse existing, removed after); engine spawns servers; live engine unverified | PARTIAL/BLOCKED auth |
| Herdr mods | read-only viewer, HOME hardcoded | PARTIAL/BLOCKED visual |
| GitHub | gh wrapper, unauth only | PARTIAL/BLOCKED |
| Metrics | only when stream reports usage | PARTIAL |
| Windows/macOS | CI; lock race narrowed | PARTIAL |
| Supply chain | SHA-pinned actions, Cargo.lock, cargo-audit CI, scripts/sbom.py (26 components), secret scan clean outside fixtures | VERIFIED local |

## Adversarial workers — PARTIAL

Rejected deterministically: fake file claim (clean tree), fake
test report (rerun), claim-only done, symlink/submodule/mode-only
evidence, post-test tampering. Not covered: semantic correctness,
fake citations, plausible-but-wrong artifact — human review.

## Mutation testing (manual)

cap 2→99 KILLED; token estimator /4→/40 KILLED; grant replay
KILLED; namespace isolation KILLED; backup exists-guard
SURVIVED-equivalent (hard-link create-or-fail still refuses).
Round 2: shim push classification removed KILLED; memory trust
default agent→user KILLED; coordinator cap >=→> KILLED.

## Performance (VM, not laptop)

Release binary 3,522,168 B; version 2.6 ms, status 4.6 ms,
doctor 215 ms median; CLI peak RSS 8.5 MiB. Soak 2,323
status+state pairs/15 s, 0 errors; status OK under 512 MiB
ulimit. Idle Herdr/engine RAM/CPU UNMEASURED. FTS 100k
common-word p50 ~96–103 ms. Tokenizer chars/4 heuristic;
provider counts may differ.

## Production walkthrough — VERIFIED (clean env)

env -i release: init → rename → task → edit → verify PASS → done;
fake claim → FAIL → done refused; backup written. No mock path in
release binary.

## Remaining gates

Authenticated engine E2E (incl. MCP/shim/stream-json live); Herdr
visual; laptop numbers; spending enforcement; human-presence
proof; CI (parent pushes).

## Audit round incorporation (security/reliability/reviewer)

Fixed after independent audits: checkpoint completion bypass,
cloneable approval grant, identity delimiter forgery, API key
backslash/globbing/fallback semantics, bidi display names, engine
env allowlist (passthrough opt-in), grant bound to prompt hash/
task/mode/model/timeout, installer SHA256SUMS verification +
link/traversal archive rejection, encrypted-backup temp 0600.
Round 2 fixed: prompt+memory out of headless argv (codex stdin,
agy stream-json stdin, opencode 0600 prompt tempfile + --file;
interactive initial prompt still argv, noted in spec), memory-add
default trust=agent (--trust user needs --yes, self-asserted in
provenance), coordinator presence lock so state.json shows working
during launch, restore validates the copy + carries source WAL +
refuses busy dest (idle other connection undetectable in WAL),
home lock inode-replacement verification + wider coverage
(github/message/coordinate/approval/memory-backup), one bytes/4
token estimator in core (memory re-exports), verify runner via
engine process guard (setsid/PDEATHSIG/group kill incl. leftovers),
worktree write-ahead crash journal with per-op recovery,
atomic-write parent-dir fsync (unix).
Still open: self-asserted --approve/--trust user (no human-presence
proof), shim bypass via absolute path, spending unenforced,
opencode prompt on disk 0600 during run + attachment semantics
unverified live, agy stream-json/codex resume-stdin unverified
live, setsid-escaping grandchildren, Windows shim/lock limits.
These keep the verdict at candidate.
