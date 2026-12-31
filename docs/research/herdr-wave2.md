# Herdr wave 2: real install + validation on this VM

Date: 2026-12-31. Base: `main` b57632b. Method: downloaded the three
install scripts named in `docs/research/herdr-audit.md`, read them in full
before running anything, then ran them into an isolated prefix
`/tmp/herdr-wave2/home` (fake `HOME`). Nothing was installed system-wide,
no sudo, no blind `curl | sh`. All servers started for the test were
stopped afterwards. Repo assets were not edited; fixes were proven only
on copies under `/tmp`.

Headline: **all three Herdr programs install and run headless on this VM**
(Ubuntu 24.04.5, x86_64, no `DISPLAY`/`WAYLAND_DISPLAY`, no Vulkan ICD).
Our TUI assets validate as-is. Our app layout has exactly two schema
errors. All eight app mods fail `herdr-app check` for one entry-point
reason, and a corrected probe mod passes — so the fix recipe below is
verified, but **no LOCUS mod or layout has been seen rendering in a real
window** (screenshot is not implemented headless, see §6).

## 1. Install: method, versions, evidence

Before: `which herdr herdr-app hc` → nothing on PATH.

Scripts (downloaded, inspected, sha256 of the script files):

| Script | URL (from audit) | sha256 |
|---|---|---|
| app | https://releases.herdr.dev/app/install.sh | `b636d66cf54eb42e16e47fb2be419a9ff2ded0dc1ecc3db46fb2cc193dda92c2` |
| core | https://releases.herdr.dev/core/install.sh | `9d29a920d796d11b00fde9ab0958b616179d88acc25edf0fde8b574bde0227d2` |
| TUI | https://herdr.dev/install.sh | `bf83668c944cff30b3365eee5a4fe15ff61a4b749ab0c73b98e7a203f70893dd` |

What inspection showed: all three fetch a release manifest and verify
the tarball/binary sha256 from that manifest before installing. Prefix
control: core honours `HC_INSTALL_DIR` and `HC_VERSION` (pin); TUI
honours `HERDR_INSTALL_DIR` (no version pin in the script — latest
manifest only); app hardcodes `$HOME/.local/bin` +
`${XDG_DATA_HOME:-$HOME/.local/share}/herdr-app`, so a fake `HOME`
redirects it fully. The app script pipes the core installer only if no
core exists yet; installing core first avoided that nested fetch.

Manifests fetched first (`releases.herdr.dev/core/latest.json`,
`.../app/latest.json`, `herdr.dev/latest.json`):

- herdr-core **0.1.23** (generation 1), linux-x86_64 sha256
  `c2779a183d8dae5183e08a3492b7fcb24e95d5da26386428365a884a9c02066d`
- herdr-app **0.1.21** (`core_min` 0.1.11), linux-x86_64 sha256
  `bcd5055b2309268cdd9e7fa4b6ddfa3e3abc5c6ffb133dcbe61cea44a4a51d35`
- Herdr TUI **0.9.5** (protocol 22), linux-x86_64 sha256
  `14d9e8bc8b4a9e0118d77c32266f76d461f09b40342eb23752960bd89f59929d`

Exact commands run (all exit 0):

```sh
mkdir -p /tmp/herdr-wave2/home/.local/bin
HC_VERSION=0.1.23 HC_INSTALL_DIR=/tmp/herdr-wave2/home/.local/bin \
  sh /tmp/herdr-wave2/scripts/core-install.sh
# hc 0.1.23 installed into /tmp/herdr-wave2/home/.local/bin/herdr-core.

HERDR_INSTALL_DIR=/tmp/herdr-wave2/home/.local/bin \
  sh /tmp/herdr-wave2/scripts/tui-install.sh
# > detected linux/x86_64 ... downloading v0.9.5...
# > installed herdr to /tmp/herdr-wave2/home/.local/bin/herdr

HOME=/tmp/herdr-wave2/home XDG_DATA_HOME=/tmp/herdr-wave2/home/.local/share \
  sh /tmp/herdr-wave2/scripts/app-install.sh
# Installing Herdr 0.1.21 for linux-x86_64... Herdr is installed.
```

Version output (headless, all rc 0): `hc 0.1.23`, `herdr 0.9.5`,
`herdr-app 0.1.21`. `--help` works for all three. Sizes: `herdr` 29 MB,
`herdr-core` 8.3 MB, whole fake home 136 MB.

## 2. License: Apache-2.0 verified from source artifacts

- **App**: the release tarball ships `LICENSE` (201 lines) beginning
  "Apache License / Version 2.0, January 2004", plus a 21,850-line
  `THIRD-PARTY-NOTICES`.
- **Core**: `hc --licenses` first line: "hc (herdr-core) is Apache-2.0.
  It includes the software below." (then bundled components, e.g.
  Ghostty libghostty-vt MIT.)
- **TUI**: https://github.com/herdrdev/herdr (audit URL) reports
  "License: Apache License 2.0 (Apache-2.0)", root `LICENSE` file, and
  README "Herdr is licensed under the Apache License 2.0."

No license mismatch. Audit's Apache-2.0 claim is confirmed for all three.

## 3. Schema / API surfaces that actually exist (headless)

All run with `HOME=/tmp/herdr-wave2/home`, `HERDR_APP_HOME=$HOME/.config/herdr-app`:

- `hc schema` → rc 0, 74,508 bytes of JSON Schema (stderr note:
  "hc: no systemd user manager here: the core ends with whatever started
  it" — it auto-started a core server; `hc server status` then reported
  version 0.1.23, `hc ls` → `{"hidden_finished":0,"terminals":[]}`,
  `hc exec "echo locus-probe"` → `locus-probe`).
- `herdr api schema --json` → rc 0, 272,578 bytes, `"protocol": 22`,
  `"schema_version": 1`. No server needed.
- `herdr --default-config` → rc 0, 380 lines.
- `herdr-app commands` → rc 0, 20,214 bytes, 81 commands with arg names.
  Works with no window, as the audit guessed.
- `herdr-app --skill` (15,001 bytes) and `hc --skill` (22,734 bytes)
  print the agent guides.
- Starting bare `herdr-app` headless generated the full app home
  (`AGENTS.md` 94,860 bytes / 1,516 lines, `herdr.d.ts` 31,256 bytes,
  `gpui-kit.d.ts` 797,752 bytes, shipped `layouts/{main,terminals,win98}.json`,
  24 shipped mods, `keys.json`, `settings.json`) and the process stayed
  up: `herdr-app status`/`ls` answered over its socket
  (`"layout":"main","errors":[]`). So the generated `herdr.d.ts` the
  audit lacked is now available locally at
  `/tmp/herdr-wave2/home/.config/herdr-app/herdr.d.ts` (ephemeral; copy
  it out before /tmp is cleaned if wanted — it is regenerated on start).
- `herdr-app shot` → rc 2, exact error:
  `herdr-app: cannot save screenshot: render_to_image not implemented for this platform`.
  No visual verification is possible on this VM.

## 4. App mods: all 8 FAIL check; exact reason + verified fix recipe

`herdr-app check herdr/app/mods/<name>/` for each of locus-agents,
locus-board, locus-inbox, locus-inspector, locus-kanban,
locus-statusbar, locus-summary, locus-topbar → **rc 1, every one**:

```
WARN  herdr_app::mods: check: mod exec'd `cat ~/.locus/state.json`; the child runs for real
view class has no render(cx) method
check failed: .../herdr/app/mods/locus-agents/
```

(locus-topbar additionally logs 8×
`ERROR herdr_shell::runtime: a callback was registered outside a snapshot build`
— its `on_click` handlers are registered during the wrong phase.)

Side effect to know: `herdr-app check <repo mod folder>` writes
`jsconfig.json` and `gpui-kit.d.ts` (~830 KB) into that folder. The
copies it wrote into the repo were removed again; run future checks on
copies, or expect those generated files.

Real API (from generated `herdr.d.ts` + installed `AGENTS.md` §"A mod"
+ shipped mods) vs what our mods assume:

| Ours (all 8 mods) | Real 0.1.21 API |
|---|---|
| `export function render()` + `export default render` | `import { View, div } from "gpui-kit"`, `export default class X extends View { init(props, cx) {} render(cx) {} }` |
| `import * as kit from "gpui-kit"`, `kit.div()`, `.flex()` | Named imports; `div()` from gpui-kit, `v_flex()`/`h_flex()` from `"gpui-base"`; no `.flex()` in the documented builder set |
| `.child(c)` / `.children([c])` guessed | Both real: `.child("text")`, `.children(array)` |
| `herdr.exec("cat ~/.locus/state.json")` then argv-array fallback | `exec(command: string, args?: string[], options?) : Promise<{code, stdout, stderr}>` — shell-string form is not the contract (check still ran it and warned); argv-array-as-first-arg is wrong type. Better: `readTextFile(home() + "/.locus/state.json") : Promise<string \| null>` |
| Load state once at module top level | Module code is shared across copies; state/host calls belong in `init`. Refresh: `cx.timer.every(ms, cb)` + `cx.spawn(async (cx) => {...; cx.notify()})`. No `setTimeout`. Guard check-time side effects with `checking()` |
| `run("mod.open", { mod: name })` | `run("mod.open", { name })` (required arg `name`; toggles overlay) |
| `run("layout.set", { name: "locus" })` | `layout.set` takes `{ layout }` (a tree, personal layouts); to show a layout use `run("layout.switch", { name: "locus" })` |
| `spaces()` / `terminals()` / `props()` guarded | All exist with those names; `spaces(): SpaceInfo[]`, `props(): any` |

`mod.json` files: `place` (`left/right/top/bottom/none`), bare-number
`size`, and `focusable` are all correct per installed guide
(`{ "place": "right" | ... | "none", "size": 320 }`). Shipped mods all
use `"place": "none"`; panel mods opened via `mod.open` may also want an
`overlay` spec (`{"kind":"dialog","width":560}` / popup shapes exist in
shipped mod.json files) — untested for ours.

Verified fix recipe: a probe mod written in /tmp with the real pattern
(View class, `init` + `cx.timer.every(3000, ...)`, `readTextFile(home()
+ "/.locus/state.json")`, `checking()` guard, `run("mod.open", {name})`,
`v_flex`/`h_flex`/`div().child(...)`) → `check passed`, rc 0. A shipped
mod (`workspace-status`) also passes. So the entry-point/API fixes above
are sufficient for `check`; rendering in a window is still unproven.

## 5. App layout: two schema errors, then it applies

Copied `herdr/app/layouts/locus.json` + the 8 mods into the fake app
home, started `herdr-app` headless, `herdr-app do layout.switch --name locus`
→ `{"ok":true}`, but `herdr-app status` reported (also in
`layout.error` file):

```
layouts/locus.json was not applied: invalid type: sequence, expected a map of layout options at line 6 column 13
```

Fix 1 (on the /tmp copy only): root `options` is a **map**, not a list;
each entry uses `"kind"` not `"type"`, and choices are
`[{"value": "...", "label": "..."}]`:

```json
"options": {
  "show_inspector": { "kind": "switch", "label": "Show inspector", "default": true },
  "default_view": { "kind": "choice", "label": "Default view", "default": "Terminal",
    "choices": [{ "value": "Terminal", "label": "Terminal" }, "..."] }
}
```

Next error after fix 1:

```
layouts/locus.json was not applied: data did not match any variant of untagged enum Content at line 116 column 1
```

Fix 2: block `content` is not `{kind, name}`. Real variants (installed
guide + shipped `main.json`): `{ "mod": "<folder>", "props": {...} }`,
`{ "terminal": "t7" }`, `{ "tab": "active" }`, `{ "agent": "focused" }`.
There is **no way to bind a block to a named "Michie" terminal** in the
layout file — `{ "tab": "active" }` (shown tab's panes) or
`{ "agent": "focused" }` are the options; a specific terminal needs its
core address (`t7`-style), which is runtime state, not layout config.

After both fixes on the /tmp copy: `layout.switch` ok, `status` →
`"layout":"locus","errors":[]`. Node `type/id/size {px|weight}/min/max/
gap/resizable` and root `title` were accepted. That proves the layout
**parses and applies** in the real binary; with the current broken mods
inside it, panels cannot render correctly (callback errors in the app
log), and no screenshot is possible headless — so layout *loading* is
verified, layout *appearance* is not.

## 6. TUI stack: validates as-is

- `herdr plugin link herdr/tui/plugin/locus` → rc 0, manifest accepted
  verbatim: all 5 `[[actions]]` and both `[[panes]]` parsed
  (`id/title/command` field names are correct; panes default
  `"placement":"overlay"`). Only warning:
  `manifest does not declare platforms; platform support unknown`.
  `min_herdr_version = "0.7.0"` is satisfied by 0.9.5.
- `herdr plugin list` shows it enabled. `plugin action list` needs a
  running server (`server_not_running` error otherwise); with
  `herdr server` running headless it lists all 5 actions.
- Our `herdr/tui/config.toml` copied to the fake
  `~/.config/herdr/config.toml`: server started, `herdr server
  reload-config` → `{"diagnostics":[],"status":"applied"}`. The only
  log warning was the expected one: tab-bar command
  `locus status --oneline` exited 127 (no `locus` binary on that PATH).
  So `status_indicators`, `tab_bar_right`, and both
  `[ui.sidebar.*] rows` shapes are accepted by 0.9.5.

## 7. Verified vs unverified

Verified by running the real binaries (versions in §1):

- Install into a /tmp prefix, headless, all three programs; version and
  help output; manifest sha256 verification inside each installer.
- Apache-2.0 for app (shipped LICENSE), core (`hc --licenses`), TUI
  (repo license field + README).
- `hc schema`, `herdr api schema --json`, `herdr-app commands`,
  `--skill` guides, generated `AGENTS.md`/`herdr.d.ts`/`gpui-kit.d.ts`.
- Core server lifecycle headless: auto-start, `server status`, `ls`,
  `exec`, `server stop` → `{"stopped":true}`.
- All 8 LOCUS mods fail `herdr-app check` (entry point); corrected
  probe mod passes. `mod.json` field shapes are correct.
- LOCUS layout fails with the two exact errors in §5; with both fixes
  it applies (`errors: []`).
- TUI plugin manifest links and lists; TUI config fragment applies
  with zero diagnostics.
- `herdr-app check` writes `jsconfig.json` + `gpui-kit.d.ts` into the
  checked folder; `herdr-app shot` is unimplemented headless.

Not verified / still unknown:

- Anything visual: real window rendering (needs desktop session +
  Vulkan per audit; this VM has neither), mod appearance, click
  behaviour, pinch/zoom, terminal-in-layout behaviour.
- Whether fixed mods render correctly once the View-class rewrite is
  done — `check` loads/renders once, it is not a visual check.
- Overlay behaviour of board/inbox/kanban/summary via `mod.open`
  (needs `overlay` in mod.json? untested), state.json live refresh
  feel, OSC 7501 status from real agents, multi-machine, Windows paths.
- Update behaviour, telemetry defaults in practice, long-run resource
  use. App/TUI installers have no version pin (core does:
  `HC_VERSION`); pinning strategy for LOCUS is still a decision.

## 8. What the user must do on the laptop

1. Install (inspect scripts first, as here): app+core and/or TUI per
   §1 URLs. Record `herdr-app --version`, `hc --version`,
   `herdr --version` — if they differ from 0.1.21 / 0.1.23 / 0.9.5,
   re-check the API notes above against the installed
   `~/.config/herdr-app/AGENTS.md` + `herdr.d.ts` (regenerated on
   every app start; they are the source of truth for that version).
2. Apply the two layout fixes (§5) and the mod rewrite (§4) — or let
   Muse do it in the repo first; either way run
   `herdr-app check` on a **copy** of each mod (it writes generated
   files into the folder) until all 8 pass.
3. Copy layout + mods into `~/.config/herdr-app/{layouts,mods}/`,
   switch with `layout.switch` / ctrl-shift-l, confirm
   `herdr-app status` shows `"layout":"locus","errors":[]`, then
   actually look at it / `herdr-app shot` — the visual check only the
   laptop can do. Decide center block: `{tab:"active"}` vs
   `{agent:"focused"}` (no named-terminal binding exists).
4. State honesty test with/without `~/.locus/state.json` (missing →
   unavailable, stale → STALE banner) once mods use
   `readTextFile(home() + "/.locus/state.json")` + `cx.timer` refresh.
5. TUI (if used): merge config fragment, `herdr plugin link`, add
   `platforms` to the manifest to silence the one warning, ensure
   `locus` CLI is on PATH for the tab-bar command and plugin actions.

## 9. Fix applied in repo (2026-12-31, follow-up)

The §4/§5/§6 fixes are now in the repo assets (no commit by this agent;
parent integrates). Same binaries as §1 (`/tmp/herdr-wave2/home` install
reused). Files changed: `herdr/app/mods/*/main.js` + `mod.json` (all 8),
`herdr/app/layouts/locus.json`, `herdr/tui/plugin/locus/herdr-plugin.toml`,
and this section. Nothing else.

### Mods rewritten to the real API

Each mod is now `export default class X extends StateView` where a local
`StateView extends View` (gpui-kit) owns the state cache: `init` guards
`checking()` (no timers, no state read during `herdr-app check`), then
`cx.timer.every(3000, …)` + `cx.spawn` re-reads
`readTextFile(home() + "/.locus/state.json")` and `cx.notify()`. UI uses
`v_flex`/`h_flex` (gpui-base), `div()` (gpui-kit), `theme()` colors.
Intent/content preserved from the broken versions, including the honesty
rules: missing/null = "unavailable" (never 0/idle), >120 s = STALE banner
with timestamp, missing state ≠ empty inbox/board. Changes beyond the
API port:

- Topbar views (Terminal/Board/Inbox/Kanban/Summary) run
  `layout.select {stack: "locus-center", child: …}` against the new
  center stack (below) instead of `mod.open`/`layout.set`. PR / Issues /
  Settings remain muted placeholders with no click handler.
- Agents sidebar rows are clickable: `setShared("locus.selected_agent", id)`;
  inspector selection order is props → shared → `state.selected_agent_id`
  → first agent. Status dot uses theme `working/blocked/done/idle/unknown`.
  Terminal count is live `terminals().length`, labelled as Herdr's.
- Board/Kanban render real side-by-side columns; unknown task states are
  listed below the columns, never dropped.
- Board/Kanban/Summary show the `state.github` snapshot honestly:
  counts are "open PRs/issues in snapshot" with `fetched_at` and a
  fetch-limit note (never totals); `null` list = "unavailable", `[]` =
  really empty; non-`ok` status shows status + `detail`, and any
  carried-over lists only as "last-known snapshot from … (not current)".
  Summary also lists PR/issue titles (draft/review/labels/author when
  present). Logic unit-checked in node against 6 cases (no state, no
  section, ok-empty, ok-items, unauthenticated+last-known,
  unavailable+null) — outputs match the schema rules.
- `mod.json`: `place`/`size`/`focusable` kept; added `title` to all 8;
  board/kanban/inbox/summary gained `overlay: {kind:"dialog", …}`
  (860×0.85 / 560×0.8) and a `palette` entry (`mod.open {name}`), so they
  also open as dialogs from the command palette, not only in the stack.

### Layout fixed

`options` is now a map; the one option kept is `show_inspector`
(`kind:"switch"`, default true) with a real `set.off` patch hiding
`locus-inspector`. The old `default_view` choice was dropped: option
patches cannot change block content, so it could only ever be a
non-functional preference — the topbar stack switcher is the real
mechanism. Block contents use the real variants (`{"mod": name}`,
`{"tab": "active"}`). Center is a `stack` (`locus-center`, active
`locus-center-terminal`) with Terminal/Board/Inbox/Kanban/Summary
children. **Limitation, unchanged from §5: no layout binding to a named
"Michie" terminal exists** — Terminal shows the active tab's panes
(`{"tab":"active"}`); a specific terminal would need its runtime core
address (`t7`-style), which is not layout config.

### TUI plugin platforms

Added top-level `platforms = ["linux", "macos"]` (windows not claimed:
locus CLI untested there). Empirically: appending `platforms` at the end
of the file puts it inside the last `[[panes]]` table and the warning
stays; top-level (before any `[[section]]`) removes it. Header comment
updated from UNVERIFIED to the §6 evidence; `min_herdr_version = "0.7.0"`
kept as declared floor (only 0.9.5 tested).

### Verification (exact outputs, /tmp copies only)

`herdr-app check` writes `jsconfig.json` + `gpui-kit.d.ts` (~830 KB) into
the checked folder, so checks ran on copies in `/tmp/locus-check/`; the
repo mod folders contain only `main.js` + `mod.json` (decision: generated
files are not committed — they are regenerated by Herdr and version-tied
to the installed app). All 8:

```
check passed: /tmp/locus-check/locus-agents    rc=0
check passed: /tmp/locus-check/locus-board     rc=0
check passed: /tmp/locus-check/locus-inbox     rc=0
check passed: /tmp/locus-check/locus-inspector rc=0
check passed: /tmp/locus-check/locus-kanban    rc=0
check passed: /tmp/locus-check/locus-statusbar rc=0
check passed: /tmp/locus-check/locus-summary   rc=0
check passed: /tmp/locus-check/locus-topbar    rc=0
```

Layout: copied layout + 8 mods into the fake app home, wrote a sample
`~/.locus/state.json` there (illustrative values, incl. an `ok` github
section), started `herdr-app` headless. `layout.switch` main → locus:
`{"ok":true}`; `herdr-app status` → `"layout":"locus","errors":[]`.
`layout.select` for each of the 5 center children: `{"ok":true}` rc 0,
status still `errors: []`. `mod.open {name:"locus-board"}` opened the
dialog overlay (`"overlays":["frame-welcome","locus-board"]`,
`errors: []`); a second `mod.open` toggled it closed. So the fixed mods
load, render (headless), refresh on timers, and switch inside the real
binary with no status errors — still **not** a visual check (§3: no
screenshot headless; appearance/click feel remain laptop-only).

One log warning to know: on layout switch the app logs
`WARN herdr_shell::engine::quickjs::scheduler: a reload stranded script
tasks that will never settle (1 cx.timer.every(ms, fn)); re-register
background work from init()`. This is teardown of the old layout's mod
copies, not a broken refresh: a heartbeat probe (app-home copy of
locus-statusbar appending a timestamp via `exec` each refresh) beat
3× in 7 s before a main→locus round-trip and kept beating after it
(6 total after a further 7 s), `errors: []`. Timers are registered in
`init()` exactly as the installed guide's example does.

TUI plugin: `herdr plugin link` on a /tmp copy of the final manifest →
rc 0, `"platforms":["linux","macos"]`, no `warnings` field;
`herdr plugin list` → `locus (LOCUS) enabled` with no warning. (First
attempt caught a real bug: the rewritten manifest initially dropped the
summary action's `command` line and link failed with
`missing field 'command'`; fixed and re-verified.)

All processes stopped afterwards (`herdr-app` killed, `hc server stop`
→ `{"stopped":true}`, no herdr processes left).
