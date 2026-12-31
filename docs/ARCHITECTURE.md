# LOCUS architecture

> Design document. LOCUS is early: components are being built in parallel
> and **nothing here is verified against a real Herdr install or real
> engine CLIs yet**. Numbers are labelled **TARGET** where they are goals,
> not measurements. Facts about Herdr/Hermes/engines come from the audits
> in [`research/`](research/); unknowns stay unknown.

## Overview

LOCUS is a lightweight Rust harness on top of Herdr. Herdr provides the
terminal/workspace runtime (persistent terminals, spaces/tabs/panes,
layouts, mods); LOCUS provides the coordinator, the task lifecycle, the
memory, and the engine adapters. LOCUS does not build its own PTY server,
multiplexer, or per-provider agent loop.

Two Herdr stacks exist and do not share agents or config (audit §0):

- **Primary: Herdr app (`herdr-app`) + herdr-core (`hc`).** Layouts and
  JavaScript mods live here; agents run in core and survive the window
  closing; status via the OSC 7501 protocol; automation via `hc` CLI
  (`--json`) and its OpenRPC socket API (**preview, 0.x**).
- **Secondary: Herdr TUI (`herdr`).** Terminal-native workspace manager
  with its own CLI/socket API, TOML config, and executable plugins.

LOCUS must detect which stack is actually installed and degrade cleanly
when neither is — never assume shared state between them.

## Components

| Component | Path | Responsibility |
|---|---|---|
| Core | `crates/locus-core/` | Coordinator-role logic, task model + lifecycle, queue/concurrency, approval gates, checkpoint/fallback policy, Herdr adapter boundary. See path for implementation. |
| Memory | `crates/locus-memory/` | Markdown source of truth + SQLite FTS5 index, namespaces, budgets, bounded retrieval, backup/restore support. See path. |
| Engine | `crates/locus-engine/` | Adapters for `agy` / `codex` / `opencode` / direct API: capability probing, interactive PTY passthrough, headless runs, status/metrics only as reported. See path. |
| CLI | `crates/locus-cli/` | The `locus` binary: `init`, `doctor`, `launch`, and day-to-day commands (surface under construction; flags not final). See path. |
| Herdr assets | `herdr/` | Layout JSON + mods (app stack) and/or TUI config/plugin assets shipped by LOCUS. See path. Mod API surface is **unverified** — the generated `herdr.d.ts` from a real install is the authority. |
| Profiles | `profiles/` | Coordinator + Sweet/Suro/Alexandra/Dipan profile definitions (role, engine preference, memory namespace, permissions). See path. |
| Skills | `skills/` | On-demand `SKILL.md` knowledge, progressive disclosure. See path. |
| MCP | `mcp/` | MCP server definitions, spawned on demand, allowlisted per profile/task. See path. |

Concept mapping LOCUS owns: LOCUS project/task/agent ↔ Herdr
space/tab/pane/terminal (app) or workspace/tab/pane (TUI), including ID
translation and persisting the mapping across restarts. Herdr restores
shells/layout after reboot, **not** agent work — LOCUS state under
`~/.locus/` is what makes work resumable.

## Task lifecycle state machine

Design target (states a task row moves through; exact names follow
`crates/locus-core/`):

```
                 ┌──────────┐
   intake ─────► │  QUEUED  │◄──────────────────────────────┐
                 └────┬─────┘                               │
              slot free (max 2 running)                     │ requeue
                 ┌────▼─────┐   approval needed   ┌─────────┴──────┐
                 │ STARTING ├────────────────────►│   BLOCKED /    │
                 └────┬─────┘                     │   APPROVAL     │
                 ┌────▼─────┐                     └─────────┬──────┘
                 │ RUNNING  │◄──── approved ────────────────┘
                 └──┬───┬───┘        denied ──► CANCELLED / FAILED
        worker done │   │ worker error / timeout / kill
              ┌─────▼┐ ┌▼────────┐
              │VERIFY│ │ FAILED  │── fallback (see below) ──► QUEUED
              └──┬───┘ └─────────┘    (new attempt, same task id)
          verified│  not verified ──► FAILED (with evidence)
              ┌───▼──┐
              │ DONE │
              └──────┘
   Any non-terminal state ── user cancel ──► CANCELLED (process tree killed)
```

Rules:

- **VERIFY is mandatory.** Exit code 0 is not success: `agy` soft-denies
  approval-needing tools and still exits 0 (audit), and codex/opencode
  exit semantics are partly unknown. Success = exit status **and**
  terminal status **and** verified effect (diff/files/tests as
  applicable) before a task may become DONE.
- **BLOCKED is a first-class state**, surfaced to the user (Herdr status
  `blocked`), not a silent hang. Approval prompts route back to Coordinator /
  the user, never auto-answered.
- Terminal states (DONE / FAILED / CANCELLED) keep their record: task id,
  attempt history, engine + probed version, checkpoint refs, checks run
  and exit codes, files changed — so reports rest on evidence, not on a
  worker's prose summary alone.

## Concurrency and queue

- **Max 2 workers running concurrently.** Hard cap, not a default to
  raise casually: it bounds laptop load, token spend, and the user's
  attention. (Contrast Hermes' default of 10 subagents, no ceiling —
  explicitly not replicated.)
- Additional tasks wait in QUEUED. Queue order policy (FIFO vs priority)
  is a core-crate decision — see `crates/locus-core/`; whatever it is, it
  must be visible in the UI/state, not hidden.
- The coordinator does not count as a worker slot, but it is
  also not a dormant daemon: see zero-dormant below.
- One worker process per running task. Workers get fresh context: goal +
  explicit context from Coordinator, profile, relevant memory slice, loaded
  skills. Only a summary + checks record returns to the coordinator.

## Fallback and checkpoints — no duplicate side effects

No engine offers a documented, stable external "checkpoint and roll back"
API (engine audit §5.4). LOCUS owns checkpointing itself:

1. **Before** a worker run that may edit: clean-tree check, then a LOCUS
   checkpoint (snapshot commit/stash or fresh git worktree), recorded
   against `(task_id, attempt)`.
2. **During:** record the engine session id from structured output
   (e.g. `conversation_id`, thread/session id) when the engine reports
   one; prefer resume-by-id over "most recent" (cwd-scoped and racy).
3. **After:** present diff + engine status together; VERIFY before DONE.
4. **Fallback** (engine error, quota, timeout, unverified result): the
   task may be retried as a new attempt — possibly on a different engine
   — from the checkpoint, **not** by replaying the failed attempt.
   Side-effecting steps already verified as done (a commit made, a file
   written, a message sent) are recorded in the task record and must not
   be executed twice; a retry resumes from the last verified checkpoint
   and re-checks effects before repeating any external action.
   Idempotency key: `(task_id, attempt, step)` in the task record.
5. Engine-native rewind/fork/compact are conveniences inside a TUI, not
   LOCUS rollback primitives. Hooks are complements, not gates:
   `agy` hooks **fail open**, codex hooks are trust-gated, opencode has
   no shell hooks (version-pinned TS plugins only).
6. Every headless run gets a LOCUS-side timeout and process-group
   termination that reaps MCP servers and shell children the engine
   spawned. Orphan behaviour per engine is **unknown** until live-tested.

## Memory: namespaces, budgets, bounded retrieval

Source of truth: **Markdown files** under `~/.locus/`. Index: **SQLite
FTS5** over those files and session/task records — rebuildable, and
retrieval returns real stored text with **no LLM in the retrieval path**
(Hermes lesson; its README's "LLM summarization" line is treated as
stale).

Namespaces (isolation boundaries, not just folders):

| Namespace | Contents | Who reads it |
|---|---|---|
| `user` | Profile/preferences about the user | Coordinator; workers only as an explicit slice |
| `project/<name>` | Per-project notes, decisions, state | Coordinator + workers assigned to that project |
| `agent/<name>` | Per-agent notes (Coordinator, Sweet, …) | That agent (+ Coordinator for coordination) |
| `task/<id>` | Task record, attempts, checks, summary | Coordinator; the assigned worker |
| `company` (PKL) | Internship/company data | **Isolated.** Never mixed into personal namespaces, never sent to an engine/provider without explicit approval. See [`SECURITY.md`](SECURITY.md). |

Budgets and bounds (design targets; exact numbers follow
`crates/locus-memory/`):

- Curated Markdown injected into a session is **hard-bounded** (Hermes
  uses ~2,200 chars for agent memory, ~1,375 for user profile — LOCUS
  adopts the mechanism, sized for itself). Overflow is an error the
  agent must resolve by consolidating, never silent truncation.
- Frozen snapshot per session: memory writes hit disk immediately but
  enter the prompt next session, keeping the prompt prefix stable.
- Retrieval ("RAG") is FTS5 keyword search with **bounded results**:
  top-k cap, per-result and total character caps, namespace filter
  mandatory. No unbounded context stuffing, no embedding service by
  default, no external memory provider.
- Memory writes from workers are proposals into their namespace; Coordinator
  (or the user, for sensitive namespaces) approves promotion into
  `user`/`project` curated files. Write-approval staging is the model.

## Skills and MCP — on demand only

- **Skills:** progressive disclosure. A tiny index (name + one-line
  description) may be visible; the full `SKILL.md` loads only when
  invoked; reference files only when needed. Skills live in `skills/`
  (see path) and are rendered/symlinked into each engine's discovery
  location (`.agents/skills/` covers codex + agy; opencode wants
  `.opencode/skills/`, V2 support unknown) — discovery must be verified
  live per engine, not assumed.
- **MCP:** servers defined in `mcp/` (see path) are **spawned when a task
  needs them and torn down after** — stricter than Hermes' startup
  discovery. Per-profile/per-task allowlists; tool filtering where the
  engine supports it. One LOCUS server definition renders into three
  engine dialects (agy `mcpServers`, codex `[mcp_servers.*]` TOML,
  opencode V1 vs V2 shapes differ). Secrets via environment-variable
  references only — never literal tokens in generated config.
- Neither skills nor MCP servers stay resident between tasks. If it is
  not in use, its process does not exist.

## `state.json` flow to Herdr mods

Herdr app mods are JavaScript describing native GPUI elements; they can
run programs, read files, and use the network — **trusted, unsandboxed
code** (audit §6a). LOCUS's intended data flow is deliberately one-way
and boring:

```
locus-core ──(atomic write: tmp + rename)──► ~/.locus/state.json
                                                    │ read / watch
                              Herdr mods (in herdr/)┘  render only:
                              team roster, task states, queue,
                              blocked/approval badges, metrics
                              ONLY if an engine reported them
```

- Schema is versioned; exact fields follow `crates/locus-core/` and
  `herdr/` (see paths). The complete mod API is **unverified** until
  checked against the generated `herdr.d.ts` of a real install, so the
  read/watch mechanism itself is a validation item, not a fact.
- `state.json` contains **no secrets** and **no invented metrics**:
  unknown token/cost/status is represented as absent/`null`, and mods
  render "unavailable".
- Mods render and may invoke documented Herdr/LOCUS commands for user
  clicks (focus a pane, open a task); they are never the enforcement
  point for approvals or security. Enforcement lives in `locus-core`.
- Writes are atomic and rate-limited (state changes, not a polling
  firehose) to keep idle cost near zero.

## Security boundaries (summary)

Full treatment in [`SECURITY.md`](SECURITY.md). Architecturally:

- **Prompt ≠ boundary.** Profile prompts and instructions guide models;
  they do not stop them. Boundaries are approval gates in core, process
  isolation (worktree/cwd, engine sandbox where available, LOCUS
  timeouts/kill), namespace isolation, and least-privilege config
  injection (per-invocation flags preferred over editing the user's
  engine config).
- **Engine trust differs:** codex has an OS sandbox; `agy` has a terminal
  sandbox (no effect if unavailable); opencode has **no sandbox** and
  permissive defaults — LOCUS isolation carries the whole safety story
  there. Auto-approve flags (`--dangerously-*`, `--auto`) only inside
  LOCUS-provided isolation and only on explicit user opt-in.
- **Capability probing** before invocation: locate binary, probe
  `--version`/`--help` (no auth, no model calls, short timeout), build a
  capability matrix, cache keyed by (path, version, mtime/size). Never
  pass a flag because docs said so. Degrade explicitly.
- **Interactive fidelity:** native TUIs get a real PTY passthrough (no
  output filtering, no key interception beyond an opted-in prefix).
  Shared-daemon caveat: all three engines may keep background
  servers/sessions alive after the TUI exits — attach vs isolate
  (`agy --no-server`, `codex --no-daemon`, `opencode --standalone`) is a
  per-engine decision, and daemon persistence directly threatens the
  zero-dormant guarantee until verified live.

## Resource targets (NOT measured)

These are **targets to validate**, not claims. No LOCUS build has been
measured on the user's laptop yet; see
[`LAPTOP-VALIDATION.md`](LAPTOP-VALIDATION.md) for the measurement method.

| Metric | TARGET | Notes |
|---|---|---|
| LOCUS supplementary idle RAM | **30–100 MB** | LOCUS's own footprint beyond Herdr itself (state writer/mods data), at idle with no workers. Herdr's own footprint is Herdr's, measured separately. |
| Idle CPU | **< 1%** | No polling loops; event/state-change driven. |
| Dormant processes | **Zero** | No worker, MCP, or skill processes between tasks. Engine daemons must be isolated or accounted for explicitly — unverified. |
| Concurrent workers | **Max 2** | Hard cap; rest queue. |
| Binary size | **TBD** | Record after first real release build; no claim until measured. |
| Startup | Simple: `locus launch` | One command to a working workspace is the goal; timing unmeasured. |

If validation shows a target is missed, the target or the design changes
in the open — the docs get corrected, not the measurement.
