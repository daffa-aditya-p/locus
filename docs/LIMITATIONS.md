# LOCUS limitations — the honest list

LOCUS is early. This page exists so nobody — including future us —
mistakes a design target for a verified capability. Items move off this
list only with recorded evidence (see
[`LAPTOP-VALIDATION.md`](LAPTOP-VALIDATION.md)), not optimism.

## Not verified on real installs

- **No real Herdr install has been tested.** The audit VM had no
  `herdr`, `hc`, or `herdr-app` binary. Every Herdr capability in these
  docs is **observed in documentation**, not run. Layout rendering, mod
  behaviour, `herdr-app do` without a window, helper report-back
  timing, draft-wait interaction, reboot/crash restore, and
  multi-machine SSH behaviour are all untested.
- **Herdr mod API is unverified.** The complete API lives in generated
  `herdr.d.ts` / `gpui-kit.d.ts` files beside a real install; they were
  not fetched. Beyond guide examples, the mod surface — including how a
  mod reliably reads/watches LOCUS's `state.json` — is **unknown**.
  Default `keys.json` and the full `settings.json` schema are likewise
  unknown. Windows location of the Herdr app home is unknown; exact
  socket/endpoint paths for core/TUI are unknown.
- **Herdr-core API is preview (protocol generation 1, version 0.x).**
  It may change; app/TUI API stability policy is unknown. LOCUS must
  re-probe after Herdr updates and may break until adapted.
- **`agy` and `opencode` are not locally verified.** Neither binary was
  present during the audit; all claims about them are documentation-only.
  `codex` was present only as `codex-cli 0.164.0-alpha.9`, and only
  `--version`/`--help` were run — older than current public docs, so
  documented behaviour may differ from any given install.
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
  them.** LOCUS shows "unavailable" rather than estimating. Which
  engines report what, in which mode, is itself partly unverified.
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

- **Windows is untested** — LOCUS itself, the Herdr app home path,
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
  up; not implemented/verified yet. Assume unencrypted until a restore
  drill proves otherwise.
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
