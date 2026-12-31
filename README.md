# LOCUS

**One workspace. Multiple minds.**

> LOCUS adalah harness agen AI personal yang ringan — satu koordinator,
> beberapa worker spesialis, dan satu workspace yang rapi. Bukan platform
> raksasa: cukup untuk kerja harian, dan berhenti total saat tidak dipakai.

LOCUS is a lightweight, personal AI agent harness written in Rust, built on
[Herdr](https://herdr.dev/) as its terminal/workspace runtime. One
coordinator-role agent talks with you and delegates to named worker
agents that only exist while they have work. When nothing is running,
nothing of LOCUS should be running either.

Repository: <https://github.com/daffa-aditya-p/locus>

## Status — read this first

**Release candidate / partial — not production-ready.** The
deterministic core (tasks, memory, approval-gated launch, verifier,
isolation) is tested; authenticated-engine E2E and Herdr visual
verification are still blocked. See
[`docs/qa/PRODUCTION-QUALIFICATION.md`](docs/qa/PRODUCTION-QUALIFICATION.md)
for the capability matrix and exact blockers.

The research audits in [`docs/research/`](docs/research/) are based on
vendor documentation (plus local `--help` output for one `codex` build).
No Herdr binary was installed or run during the audit, and `agy` /
`opencode` were not present locally to test. Anything in these docs that
sounds like a capability is a **design target** until
[`docs/LAPTOP-VALIDATION.md`](docs/LAPTOP-VALIDATION.md) has been run on a
real machine and the results recorded. See
[`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) for the honest list.

## Why

Daily AI users end up juggling many terminals, sessions, and agent CLIs
with no shared memory and no single place that shows who is doing what.
LOCUS centralizes that into one workspace:

- **One entry point.** You talk to the coordinator (display name configurable; `Coordinator` by default). It plans,
  delegates, tracks, and reports back. Workers are spawned per task.
- **Named, persistent identities, ephemeral processes.** Each worker has a
  profile and memory namespace that persist on disk, but its process only
  runs while it has a task (zero dormant).
- **Small by design.** Max **2 workers concurrently**. A queue, not a
  swarm. Sized for one student's laptop, not a server fleet.
- **Memory you can read.** SQLite FTS5 store with Markdown export-core
  for search — no opaque vector store required, no LLM in the retrieval
  path.
- **Bring your engine.** Workers run on existing agent CLIs (`agy`,
  `codex`, `opencode`) or a direct API engine, behind one adapter
  boundary. LOCUS does not reimplement an agent loop per provider.
- **No fake metrics.** Token/cost/status numbers are shown only when an
  engine actually reports them. Otherwise the UI says "unavailable",
  never an estimate dressed up as a measurement.

Inspiration: Eko Kurniawan Khannedy's "Programmer Wajib Punya AI Agent
Harness" workflow (coordinator + workers on a terminal workspace) and
mechanisms studied from Hermes Agent (bounded Markdown memory, FTS5
recall, progressive-disclosure skills, delegation contract) — concepts
only, reimplemented small in Rust. See the audits:
[`docs/research/eko-workflow.md`](docs/research/eko-workflow.md),
[`docs/research/hermes-agent-audit.md`](docs/research/hermes-agent-audit.md),
[`docs/research/herdr-audit.md`](docs/research/herdr-audit.md),
[`docs/research/engine-clis-audit.md`](docs/research/engine-clis-audit.md).

## Architecture at a glance

```
                        ┌─────────────────────────────────────────┐
                        │              Herdr (runtime)            │
                        │  app + herdr-core (primary)             │
                        │  Herdr TUI (secondary, separate stack)  │
                        │  spaces / tabs / panes / mods / layout  │
                        └──────────────▲──────────────────────────┘
                                       │ CLI / socket API
                                       │ state.json -> mods (read)
                        ┌──────────────┴──────────────────────────┐
   You ──── chat ─────► │  Coordinator (role; name configurable)                   │
                        │  locus-cli  +  locus-core               │
                        │  task queue (max 2 running)             │
                        │  approvals · checkpoints · fallback     │
                        └──────┬───────────────────┬──────────────┘
                               │ spawn on demand   │ spawn on demand
                    ┌──────────▼─────────┐ ┌───────▼────────────┐
                    │  Worker process    │ │  Worker process    │
                    │  (engine adapter)  │ │  (engine adapter)  │
                    │  agy | codex |     │ │  agy | codex |     │
                    │  opencode | API    │ │  opencode | API    │
                    └──────────┬─────────┘ └───────┬────────────┘
                               │  exits when done  │
                        ┌──────▼───────────────────▼──────────────┐
                        │  locus-memory                           │
                        │  Markdown notes + SQLite FTS5 index     │
                        │  namespaces: user / project / agent /   │
                        │  task  (+ isolated company/PKL space)   │
                        │  config + state under ~/.locus/         │
                        └─────────────────────────────────────────┘

   Idle = no worker processes, no dormant MCP servers.
   Only Herdr itself (and optionally a tiny LOCUS status writer) remains.
```

Herdr is actually three separate programs that do not share agents or
config: the desktop **app** (`herdr-app`), its headless runtime
**herdr-core** (`hc`), and the original **TUI** (`herdr`). LOCUS targets
**app + core as primary** (layouts and mods live there) and the **TUI as
secondary**. Mixing concepts between the stacks does not work; see
[`docs/research/herdr-audit.md`](docs/research/herdr-audit.md) §0.

Components in this repo (each owned and documented in its own path):

| Path | What it is |
|---|---|
| `crates/locus-core/` | Coordinator logic, task lifecycle, queue, approvals — see path |
| `crates/locus-memory/` | Markdown + SQLite FTS5 memory — see path |
| `crates/locus-engine/` | Engine adapters (`agy` / `codex` / `opencode` / API) — see path |
| `crates/locus-cli/` | The `locus` command-line entry point — see path |
| `herdr/` | Herdr layout/mod assets shipped by LOCUS — see path |
| `profiles/` | Agent profile definitions — see path |
| `skills/` | On-demand skills — see path |
| `mcp/` | MCP server definitions, spawned on demand — see path |

## The team

| Name | Role | Notes |
|---|---|---|
| **Coordinator** (display name configurable) | Coordinator | Your single entry point. Plans, delegates, tracks, reports. Default language: **Indonesian** (technical terms in English where precise). |
| **Sweet** | Worker | Spawned on demand; profile in `profiles/` — see path. |
| **Suro** | Worker | Spawned on demand; profile in `profiles/` — see path. |
| **Alexandra** | Worker | Spawned on demand; profile in `profiles/` — see path. |
| **Dipan** | Worker | Spawned on demand; profile in `profiles/` — see path. |

At most **2 workers run at the same time**; additional tasks queue. Worker
specializations are defined by their profiles, not hardcoded here, so this
table intentionally does not invent them.

## Quickstart

> ⚠️ The CLI is built and unit-tested, but steps are **unverified**
> end-to-end on a real Herdr/engine install — see
> [`docs/INSTALL.md`](docs/INSTALL.md) and
> [`docs/LAPTOP-VALIDATION.md`](docs/LAPTOP-VALIDATION.md).

1. Install Herdr (app + core). Per-OS commands from the audit are in
   [`docs/INSTALL.md`](docs/INSTALL.md).
2. Build LOCUS from source:

   ```sh
   cargo build --release
   ```

3. Initialize, check the environment, and launch:

   ```sh
   locus init                 # ~/.locus: config, memory.db, state.json
   locus doctor               # probe engines/Herdr/age/gh honestly
   locus agents               # roster + dormant status
   locus task add "…" --assignee sweet --priority high
   locus task add "…" --assignee suro --depends t-1
   locus task start t-1       # todo -> in_progress (deps + cap checked)
   locus verify t-1 --cwd . --claim "…" --files src/a.rs \
       --test-cmd "cargo test" --approve   # evidence gate: PASS marks done
   locus task done t-1 --summary "…"   # refused without PASS verdict;
                                       # --force-unverified marks UNVERIFIED:
   locus memory add --namespace shared --title "…" --body "…"
   locus memory search "…" --agent sweet   # or --all-namespaces
   locus status --oneline     # one line for Herdr TUI tab_bar_right
   locus launch --approve     # coordinator on its engine chain
   locus launch --agent sweet --approve --task t-1 --headless --prompt "…"
   ```

   Notes from a fresh-home walkthrough: the default roster's engine
   chain is `agy` with a `claude` fallback that has no LOCUS adapter
   yet, so `launch` fails honestly until `agy` is installed **or**
   you edit `engine` in `~/.locus/config.toml` (e.g. to `codex` if
   that is the CLI you have). `locus doctor` exits 0 when things are
   merely missing/unavailable; it exits 1 for a broken config,
   tasks/inbox file, or memory DB, so scripts must read its output,
   not just `$?`.
   Launching any agent (worker or coordinator) requires explicit
   `--approve`: without it, `locus launch` prints the exact
   agent/engine-chain/cwd/sandbox that would run and spawns
   nothing. `--cwd DIR` defaults to the current directory;
   `--sandbox read-only|workspace-write` defaults to
   workspace-write (codex `-s`, agy `--sandbox`; opencode has no
   OS sandbox and the summary says so). Worker launches enforce
   the max-2 cap; `--task ID` binds a launch to a task and marks
   it in_progress. Memory search requires `--agent ID` or explicit
   `--all-namespaces`; `memory restore` and `memory add --pinned`
   require `--yes` (restore first writes an automatic
   `memory-pre-restore-*.db` safety backup).

   `locus --help` / `locus <command> --help` list the full surface
   (task/inbox/memory/board/kanban/summary/github/state). State lives
   under `~/.locus/` (override with `$LOCUS_HOME` or `locus --home DIR`).

`locus doctor` is intended to probe what is actually installed (Herdr
stack, engine CLIs and their versions/capabilities) and report gaps
instead of assuming. Configuration and state live under `~/.locus/`.

## Design principles

1. **Lightweight.** One small Rust binary plus Herdr. No gateway zoo, no
   always-on daemon of our own, no bundled browser. Resource figures in
   [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) are **targets**, not
   measurements.
2. **Zero dormant.** Workers, MCP servers, and skills load on demand and
   exit when done. Idle means idle — verifiable in your process list.
3. **Approvals before consequences.** Shell commands, writes outside the
   workspace, commits/pushes, external sends, installs, and anything
   touching company/PKL data require explicit approval. A prompt is not a
   security boundary; enforcement lives in code and process isolation.
   See [`docs/SECURITY.md`](docs/SECURITY.md).
4. **No fake metrics.** If an engine does not report tokens/cost/status,
   LOCUS shows "unavailable". Exit code 0 alone never counts as success —
   effects are verified (e.g. diff, files, tests).
5. **Capability detection, not version trust.** Engine CLIs change flags
   fast. LOCUS probes `--version`/`--help` and degrades explicitly rather
   than passing flags "because the docs said so".
6. **Memory you can export.** SQLite FTS5 is the store today;
   `memory export-core` renders bounded Markdown. (Markdown-as-source
   with rebuildable index is a design target, not current behavior.)
7. **Simple install, simple launch.** The goal is: install Herdr, build
   or download `locus`, `locus init`, `locus launch`. Not yet achieved or
   verified — it is the packaging target in
   [`docs/ROADMAP.md`](docs/ROADMAP.md).

## Documentation

- [`docs/INSTALL.md`](docs/INSTALL.md) — prerequisites, Herdr install,
  build, first run, update, uninstall.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — components, lifecycle,
  queue, fallback/checkpoints, memory, security boundaries, targets.
- [`docs/SECURITY.md`](docs/SECURITY.md) — approval gates, isolation,
  secrets, mod trust, open questions.
- [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) — what is not verified or
  not built. Read before trusting anything above.
- [`docs/LAPTOP-VALIDATION.md`](docs/LAPTOP-VALIDATION.md) — checklist to
  verify LOCUS on a real laptop and report results.
- [`docs/ROADMAP.md`](docs/ROADMAP.md) — build sequence and status.
- [`docs/research/`](docs/research/) — source audits (Herdr, Hermes
  Agent, engine CLIs, Eko workflow) with evidence and unknowns.

Docs are primarily in English; the coordinator defaults to Indonesian in
conversation.

## License

MIT — see [`LICENSE`](LICENSE). Herdr is Apache-2.0; Hermes Agent is MIT
and LOCUS borrows concepts only, no code.
