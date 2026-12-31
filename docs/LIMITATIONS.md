# LOCUS limitations — the honest list

LOCUS is early. This page exists so nobody — including future us —
mistakes a design target for a verified capability. Items move off this
list only with recorded evidence (see
[`LAPTOP-VALIDATION.md`](LAPTOP-VALIDATION.md)), not optimism.

## Not verified on real installs

- **Herdr verified headless only (wave 2, 2026-12-31).** Real installs
  ran in the VM (herdr-app 0.1.21, hc/herdr-core 0.1.23, herdr TUI
  0.9.5; Apache-2.0 verified from source): all 8 LOCUS mods pass
  `herdr-app check`, the layout applies (`errors: []`), center-stack
  select and mod.open dialog work, TUI plugin links clean. Evidence:
  [`research/herdr-wave2.md`](research/herdr-wave2.md). Still
  **unverified**: visual rendering/appearance and click feel (headless
  VM, `herdr-app shot` unimplemented on this platform), `herdr-app do`
  without a window in real use, helper report-back timing, draft-wait,
  reboot/crash restore, multi-machine SSH. No named-terminal layout
  binding exists upstream (center is `{"tab":"active"}`), so "Coordinator
  always in center" is not enforceable by layout alone. Windows app
  home location remains unknown.
- **Herdr-core API is preview (protocol generation 1, version 0.x).**
  It may change; app/TUI API stability policy is unknown. LOCUS must
  re-probe after Herdr updates and may break until adapted.
- **`agy` and `opencode` are not locally verified.** Neither binary was
  present during the audit; all claims about them are documentation-only.
  `codex` (`codex-cli 0.164.0-alpha.9`, unauthenticated in VM) was run
  headless in wave 2: real `exec --json` JSONL captured for
  `thread.started`/`turn.started`/error shapes, and it reconnect-loops
  instead of failing fast on auth (LOCUS process timeout is
  load-bearing; stdin must be closed). `agent_message` text and
  `turn.completed.usage` token fields are **documented-schema only,
  unverified** until an authenticated run — parser labels them so.
  Evidence: [`research/codex-wave2.md`](research/codex-wave2.md).
- **Engine unknowns that block confident adapters** (engine audit §5.6):
  `agy` shared-server attach/isolate behaviour, headless exit codes for
  auth/quota/timeout, project-level settings path, ACP surface;
  codex exec approval-decline exit code, unknown-model behaviour,
  effective-model reporting; opencode V2 TUI flags, `run --format json`
  event schema + exit codes, per-invocation config override,
  `.agents/skills` discovery in V2, headless `ask`-permission behaviour.
  All engines: signal handling, orphaned MCP/shell children on kill,
  daemon persistence after TUI exit, concurrent sessions in one
  workspace.
- **`agy` ToS position is unresolved** for third-party launchers. See
  [`SECURITY.md`](SECURITY.md). LOCUS must not ship `agy` support as a
  default until this is deliberately decided against current terms.

## Metrics and resource claims

- **Token/cost/status metrics are unavailable until engines report
  them.** LOCUS shows "unavailable" rather than estimating. Codex
  usage parsing exists but is unverified against an authenticated run
  (above); cost is never derived from tokens by LOCUS.
- **Resource figures are targets, not measurements:** idle supplementary
  RAM 30–100 MB, idle CPU < 1%, zero dormant processes. No LOCUS build
  has been measured on the user's laptop (i5-13420H; RAM/GPU/OS not yet
  recorded). Binary size is TBD until a real release build is measured.
- **Zero dormant is threatened by engine daemons.** All three engines
  may keep background servers/sessions alive after their TUI exits.
  Until isolation flags are verified live per engine/version, "nothing
  running when idle" is a goal with a known hole, checked by process
  list during validation.
- Exit code 0 does not prove success (`agy` soft-deny). LOCUS's VERIFY
  step mitigates but cannot prove a negative for every side effect.

## Platform and scope limits

- **Windows is CI-tested only** (ubuntu/windows/macos green at wave-1
  head; wave-2 changes await their CI run) — no real Windows machine,
  the Herdr app home path,
  `sh`-on-PATH requirements for herdr-core, and engine install locations
  (e.g. `agy`'s Windows path is unconfirmed) are all open.
- **Linux app stack needs a desktop session + working Vulkan driver**
  (per Herdr docs). Headless/SSH-only use may force the TUI stack, whose
  LOCUS support is secondary.
- **Max 2 concurrent workers** is a deliberate cap. LOCUS will feel slow
  for embarrassingly parallel work; that trade is intentional (laptop
  load, cost, attention).
- **Memory retrieval is keyword FTS5**, not semantic search. No
  embeddings, no external memory provider, bounded results. It will miss
  paraphrases a vector store would catch.
- **No messaging gateways, mobile apps, cron scheduler, browser
  automation, or voice** — explicitly not replicated from Hermes.
  Scheduling/inbox integrations (GitHub/Slack/Teams/Jira) are not built;
  the Eko workflow notes behind them are partly secondary-source and
  unconfirmed (no transcript was accessible).
- **opencode has no sandbox** and permissive defaults; LOCUS isolation
  is the only safety layer there. `agy`'s sandbox is a no-op where
  unavailable. Engine safety postures are not equivalent and LOCUS does
  not pretend otherwise.
- **Backup encryption depends on `age`** being installed with a key set
  up. Wave 2: plain backup/restore tested; `age` absent in VM (no apt
  candidate), so the encrypted round-trip test exists but is
  **unexecuted** here — it runs where age+age-keygen exist. Assume
  unencrypted until a restore drill on the laptop proves otherwise.
- **GitHub PR/issue data needs the user's `gh auth login`.** `locus
  github` uses real `gh --json` data and caches it for state.json
  mods, but unauthenticated gh fails even for public repos (verified,
  exit 4); the authenticated success path is fixture-tested only.
- **Herdr mods/plugins are unsandboxed.** LOCUS cannot make third-party
  mods safe; it can only refuse to auto-install them and keep
  enforcement out of mod-rendered UI.
- **Single-user, single-laptop assumptions.** No multi-user auth, no
  team sharing model, no hosted service. Multi-machine Herdr use is
  documented upstream but untested with LOCUS.
- **CLI surface is under construction.** `locus init` / `doctor` /
  `launch` are intended command names; flags, output formats, and config
  schema are not final and may change without notice at this stage.

## What would change this list

Running [`LAPTOP-VALIDATION.md`](LAPTOP-VALIDATION.md) on the user's
laptop and recording results (versions, process lists, measurements,
screenshots/log excerpts) — then updating this page item by item with
the evidence. Until then: **early, unverified, targets labelled as
targets.**
