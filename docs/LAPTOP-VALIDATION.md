# Laptop validation checklist

Purpose: turn LOCUS's design targets into evidence on the one machine
that matters — the user's laptop. Known so far: **Intel i5-13420H**;
RAM, GPU, and OS are **not yet recorded**. Fill this in during a real
session and keep the results (versions, outputs, measurements) with the
report template at the bottom. Anything not checked stays "unverified"
in [`LIMITATIONS.md`](LIMITATIONS.md).

How to use: work top to bottom, tick boxes, paste command output into
the report. If a step fails, record the exact error and stop that branch
— a recorded failure is a successful validation result.

## 0. Record the machine

- [ ] OS + version (e.g. Windows 11 24H2 / Ubuntu 24.04 / macOS …):
- [ ] CPU: i5-13420H (confirm; note P/E core count if shown)
- [ ] RAM total / typically free:
- [ ] GPU (integrated/discrete, model, driver version if Linux — Vulkan
      matters for the Herdr app):
- [ ] Disk free space:
- [ ] Shell(s) used (PowerShell / bash / zsh / …):
- [ ] Rust toolchain: `rustc --version`, `cargo --version`
- [ ] Git: `git --version`

## 1. Choose and install the Herdr stack

LOCUS primary = **app + core**; secondary = **TUI**. They do not share
agents/config — validate the one you will actually use first.

- [ ] Decide stack: app+core / TUI (record why)
- [ ] Install per [`INSTALL.md`](INSTALL.md) (note exact method used:
      installer script / brew / mise / DMG; read scripts before piping)
- [ ] Record versions: `herdr-app --version`, `hc --version`,
      `herdr --version` (whichever exist; "not found" is a result)
- [ ] First launch opens without error; note any Vulkan/desktop-session
      warnings (Linux) or missing-`sh` warnings (Windows core)
- [ ] Locate config homes and confirm they exist:
      `~/.config/herdr-app/`, `~/.config/herdr-core/config.toml`,
      `~/.config/herdr/config.toml` — on Windows, **find and record the
      actual app-home path** (unknown in the audit)
- [ ] (App) Read the installed `AGENTS.md` guide; save copies of
      `herdr.d.ts` + `gpui-kit.d.ts` and default `keys.json` /
      `settings.json` for the mod-API unknowns
- [ ] (Core/TUI) Capture schema: `hc schema` or
      `herdr api schema --json` (save output; note socket/endpoint paths
      if discoverable)
- [ ] Telemetry setting checked (app: Settings → Privacy) and set
      deliberately

## 2. Build LOCUS and first run

- [ ] `cargo build --release` succeeds; record build time and any
      warnings that matter
- [ ] Record binary size (`ls -lh target/release/` / `dir`) + OS/arch +
      commit — this replaces the TBD in the docs
- [ ] `locus init` creates `~/.locus/`; list what it actually created
- [ ] `locus doctor` output pasted into report; every "missing" item is
      either installed or accepted as a known gap
- [ ] `locus launch` opens the LOCUS workspace in Herdr

## 3. Layout and mods render (app stack)

- [ ] LOCUS layout (from `herdr/` — see path) installed into the app
      home; note install method actually used (copy/link/clone)
- [ ] Layout renders: Coordinator pane, worker area, roster/status visible,
      no blank/broken blocks
- [ ] Mods load without errors (`herdr-app status` clean; no `.error`
      files); `herdr-app check` result recorded for all 8 mods — run it
      on **copies**, it writes `jsconfig.json` + `gpui-kit.d.ts` into
      the folder it checks (headless baseline 2026-12-31: 8/8 pass on
      herdr-app 0.1.21, layout applies with `errors: []`; the visual
      check is the part only this laptop can do — `herdr-app shot` is
      unimplemented on Linux and Xvfb needs `libxkbcommon-x11.so.0`)
- [ ] `state.json` flow works: change LOCUS state (queue a task) and
      watch the mod update; note latency and mechanism that worked
- [ ] Unknown metrics render as "unavailable", never as invented numbers
- [ ] State honesty: delete `~/.locus/state.json` → every panel says
      unavailable (not empty/zero); restore with an old `updated_at` →
      STALE banner; `schema_version: 999` → "unsupported schema_version"
      and no data; fresh state → panels recover within ~3 s
- [ ] Keyboard navigation: command palette, layout switch, sidebar
      toggle, pane focus (app chords from installed `keys.json`; TUI:
      `ctrl+b` prefix family) — record what actually works and any
      conflicts with engine TUI keys (`Shift+Tab`, leader keys, …)
- [ ] Resize/zoom/split panes; close and reopen the window — terminals
      in core survive, layout restores

(TUI stack instead: sidebar rows/status render, plugin loads, socket
API responds, detach/reattach works.)

## 4. Engine CLIs: versions + probe

For each engine you intend to use (`agy` / `codex` / `opencode` / API):

- [ ] Installed? Path (`which`/`where`), `--version` output recorded
- [ ] Signed in via the engine's own flow (LOCUS never handles
      credentials); note account type if it affects modes (e.g. `agy`
      auto mode availability)
- [ ] `locus doctor` probe matrix matches reality: headless mode, JSON
      events, resume-by-id, model flag, sandbox, config injection —
      spot-check at least one flag from `--help` by hand
- [ ] Interactive launch inside a Herdr pane: native TUI renders,
      alt-screen/mouse/paste work, exit restores the terminal cleanly
- [ ] Headless one-shot on a throwaway prompt: structured output parsed,
      session id captured, status reported honestly
- [ ] Approval behaviour: a task needing approval blocks and surfaces;
      denying it does not proceed; (`agy`) soft-deny case recognised as
      not-success despite exit 0
- [ ] Sandbox reality check: read-only/review profile actually cannot
      write; note `agy` sandbox availability, opencode's lack of one
- [ ] Daemon check: after exiting the engine TUI, does a background
      server/session remain? Record process names; test isolation flags
      (`agy --no-server`, `codex --no-daemon`, `opencode --standalone`)

## 5. Spawn a worker end-to-end

- [ ] Give the coordinator a small real task (e.g. edit a file in a scratch repo,
      run its tests)
- [ ] Worker spawns on demand in its own pane/workspace; profile and
      namespace are the intended ones
- [ ] Checkpoint created before edits (record mechanism: worktree /
      snapshot); diff presented after; VERIFY checks run and recorded
- [ ] Approval gate fires for a gated action (e.g. commit/push/external
      send) and blocks until answered
- [ ] Summary + checks record return to the coordinator; task reaches DONE only
      after verification
- [ ] Queue a third task while 2 workers run: it waits QUEUED, starts
      when a slot frees (max-2 cap proven, not assumed)
- [ ] Cancel a running task: worker process tree dies, task CANCELLED,
      no orphans
- [ ] Failure path: kill a worker mid-task or force an engine error;
      fallback/retry does **not** duplicate an already-verified side
      effect

## 6. Zero-dormant check

The headline promise. With LOCUS idle (workspace open, no tasks):

- [ ] Process list captured (Windows: Task Manager / `tasklist`;
      Linux/macOS: `ps aux | grep -Ei 'locus|agy|codex|opencode|mcp'`)
- [ ] No worker processes, no MCP servers, no skill processes remain
- [ ] Engine daemons: none, or explicitly listed with the isolation
      decision recorded
- [ ] After closing the Herdr window: what remains running (core?) is
      listed and understood; after full stop: nothing LOCUS-related
      remains

## 7. Memory persistence

- [ ] Tell the coordinator a fact worth remembering; confirm it lands in the
      right Markdown namespace under `~/.locus/`
- [ ] Restart LOCUS (and Herdr): fact is recalled in a new session
- [ ] FTS5 search finds an older task/note by keyword; results are real
      stored text, bounded in count/size
- [ ] Namespace isolation: a company/PKL-namespace note does **not**
      surface in a personal task, and vice versa
- [ ] Budget behaviour: oversized memory write errors/consolidates
      instead of silently truncating (if implemented)

## 8. Backup and restore

- [ ] Backup of `~/.locus/` created; note method and whether `age`
      encryption was actually applied (tool + key present?) — do not
      claim encryption that did not happen
- [ ] Restore into a scratch location (not over live state first);
      LOCUS reads restored memory/config correctly
- [ ] Restore-over-live requires approval and behaves as documented
- [ ] Key custody noted (where the `age` identity lives, separately
      from the backup)

## 9. Idle RAM / CPU measurement

Targets (not claims): LOCUS supplementary idle RAM **30–100 MB**, idle
CPU **< 1%**, zero dormant. Measure, don't eyeball:

1. Reboot or close heavy apps; open Herdr + LOCUS workspace; no tasks.
2. Wait 2 minutes for startup transients to settle.
3. Record per-process RAM + CPU over ~60 s:
   - Windows: Task Manager → Details (Working set / CPU), or
     `Get-Process` in PowerShell sampled a few times.
   - Linux: `ps -o pid,comm,rss,%cpu` for the relevant PIDs, or
     `top -b -n 3`; RSS in KB → MB.
   - macOS: Activity Monitor (Memory / % CPU) or `ps -o pid,comm,rss,%cpu`.
4. Separate the numbers: Herdr app, herdr-core/TUI server, LOCUS
   processes, engine daemons (should be none). LOCUS supplementary =
   LOCUS's own processes only.
5. Repeat with 1 and 2 workers running a real task; record peak.
6. Note machine state (other apps open, power plan) — measurements
   without context are not evidence.

- [ ] Idle numbers recorded and compared against targets (pass/fail
      stated plainly)
- [ ] 1-worker and 2-worker numbers recorded

## 10. Report template

Copy, fill, and attach outputs. File it wherever the project tracks
validation (issue/PR/notes) and update `LIMITATIONS.md` item by item.

```markdown
# LOCUS laptop validation report

- Date:
- Tester:
- Machine: OS/version, CPU i5-13420H (confirmed?), RAM, GPU, disk free
- Herdr stack + versions (herdr-app / hc / herdr):
- LOCUS commit + binary size + build time:
- Engines (name, version, path, signed-in): agy / codex / opencode / API

## Results
- Install + first run: pass/fail + notes
- Layout/mods render + state.json: pass/fail + notes
- Keyboard navigation: pass/fail + conflicts found
- Engine probe accuracy: pass/fail + mismatches
- Worker end-to-end (spawn/checkpoint/verify/gates/queue/cancel): pass/fail
- Fallback no-duplicate: pass/fail/not tested
- Zero dormant (process list attached): pass/fail + daemons found
- Memory persistence + namespace isolation: pass/fail
- Backup/restore (+ age encryption actually used?): pass/fail
- Idle RAM/CPU (LOCUS supplementary / Herdr / total): numbers vs targets
- 1-worker / 2-worker peak RAM/CPU: numbers

## Failures and surprises
- (exact errors, screenshots/log excerpts, steps to reproduce)

## Unknowns resolved
- (e.g. Windows app-home path, mod API facts, daemon behaviour)

## Still unverified
- (carry-over list for LIMITATIONS.md)
```
