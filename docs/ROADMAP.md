# LOCUS roadmap

Sequence, not dates. A stage is done when its evidence exists — tests,
a recorded validation run, a measured number — not when the code merely
exists. Status as of 2026-12-31 wave 2: **Herdr verified headless
(mods check + layout apply), codex JSONL partially captured
(unauthenticated), GitHub data via gh implemented (auth pending),
hardening tests + clippy/audit CI added; visual/laptop/authenticated
verification still open** (see [`LIMITATIONS.md`](LIMITATIONS.md),
`docs/research/*-wave2.md`).

## 1. Research / audit

- [x] Herdr audit — app+core vs TUI stacks, layouts/mods, APIs, unknowns
      ([`research/herdr-audit.md`](research/herdr-audit.md))
- [x] Hermes Agent audit — mechanisms worth borrowing, heavy parts to
      reject ([`research/hermes-agent-audit.md`](research/hermes-agent-audit.md))
- [x] Engine CLIs audit — `agy` / `codex` / `opencode` surfaces, adapter
      implications, open questions
      ([`research/engine-clis-audit.md`](research/engine-clis-audit.md))
- [x] Eko workflow notes — coordinator+workers inspiration, with
      secondary-source caveats
      ([`research/eko-workflow.md`](research/eko-workflow.md))
- [ ] Confirm Eko workflow details from the user's own viewing
      (transcript was not accessible; §2B items are unconfirmed)
- [ ] Decide `agy` ToS posture against current Google terms before
      enabling it by default (see [`SECURITY.md`](SECURITY.md))

## 2. Core, memory, engine, assets (in progress, parallel)

- [ ] `crates/locus-core/` — task lifecycle state machine, queue with
      max-2 concurrency, approval gates, checkpoint/fallback with
      no-duplicate side effects, Herdr adapter boundary (see path)
- [ ] `crates/locus-memory/` — Markdown source of truth, SQLite FTS5
      index, namespaces (incl. isolated company/PKL), budgets, bounded
      retrieval (see path)
- [ ] `crates/locus-engine/` — capability probing, interactive PTY
      passthrough, headless contract with VERIFY, adapters for
      `agy` / `codex` / `opencode` / API (see path)
- [ ] `crates/locus-cli/` — `locus init` / `doctor` / `launch` and
      day-to-day commands; flags finalised and documented (see path)
- [ ] `herdr/` — layout + mods for the app stack (roster, queue,
      blocked/approval badges, honest metrics), TUI assets if pursued
      (see path)
- [ ] `profiles/` — Coordinator (Indonesian default) + Sweet / Suro /
      Alexandra / Dipan worker profiles (see path)
- [ ] `skills/` — starter on-demand skills with progressive disclosure
      (see path)
- [ ] `mcp/` — allowlisted MCP definitions, spawn-on-demand lifecycle
      (see path)
- [ ] Docs: README, INSTALL, ARCHITECTURE, SECURITY, LIMITATIONS,
      LAPTOP-VALIDATION, ROADMAP, LICENSE (this set; kept honest as
      evidence arrives)

## 3. Integration

- [ ] End-to-end on a dev machine: `locus init` → `doctor` → `launch`
      → Coordinator delegates → worker runs → checkpoint/verify → DONE
- [x] `state.json` flow proven against the real Herdr mod API headless
      (real `herdr.d.ts`; 8/8 mods `herdr-app check`, layout applies;
      visual rendering still laptop-only — herdr-wave2.md)
- [ ] Approval gates proven against real engines, incl. the `agy`
      soft-deny-exit-0 case
- [ ] Fallback proven: forced engine failure retries without duplicating
      verified side effects
- [ ] Zero-dormant proven by process list, incl. engine daemon
      isolation (`--no-server` / `--no-daemon` / `--standalone`)
- [ ] Skills/MCP discovery verified live per engine; MCP teardown after
      task confirmed
- [ ] Backup/restore drill, with `age` encryption actually applied and
      a restore from encrypted backup

## 4. Laptop validation

- [ ] Run [`LAPTOP-VALIDATION.md`](LAPTOP-VALIDATION.md) on the user's
      laptop (i5-13420H; record RAM/GPU/OS)
- [ ] Record binary size, idle RAM/CPU vs targets (30–100 MB
      supplementary, < 1% CPU), 1-/2-worker peaks
- [ ] Resolve unknowns: mod API, Windows paths if applicable, engine
      daemon/exit-code behaviour, keyboard conflicts
- [ ] Update [`LIMITATIONS.md`](LIMITATIONS.md) item by item from the
      validation report — only with evidence

## 5. Packaging — simple install, simple launch

- [ ] Prebuilt release binary (per-OS) so Rust is not required to run
      LOCUS; checksums published
- [ ] One-command install path documented and tested from a clean
      machine/VM
- [ ] `locus doctor` guides a new user from missing Herdr/engine to a
      working setup without guesswork
- [ ] Update path tested (LOCUS, Herdr, engines) incl. re-probing after
      engine/Herdr upgrades
- [ ] Uninstall verified against what `init` actually created

## Later / explicitly not now

- [x] GitHub issues/PRs via `gh --json` + cached state.json section
      (authenticated run pending user `gh auth login`)
- [ ] Other inbox integrations (Slack/Teams/Jira only
      if a real need survives contact with daily use)
- [ ] Board/Kanban view beyond roster + queue, if status list proves
      insufficient
- [ ] Self-customization by asking an agent to edit LOCUS config/layout
      — only with diff preview, approval, schema validation, rollback
- [ ] TUI-stack parity, if the app stack proves limiting
- [ ] Multi-machine Herdr use with LOCUS
- Not planned: messaging gateways, mobile apps, cron scheduler, browser
  automation, voice, external memory providers, >2 concurrent workers
  by default. (Hermes has these; LOCUS deliberately does not.)
