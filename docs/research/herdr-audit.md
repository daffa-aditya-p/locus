# Herdr audit for LOCUS

Date: 2026-12-31. Method: fetched https://herdr.dev/ and https://herdr.dev/gallery/ plus docs/GitHub pages linked from them. No local install was tested.

Local check (this VM): `which herdr hc herdr-app` returned nothing (exit 1 for `which herdr`). So every capability below is **observed in documentation**, not verified by running Herdr. Inferences are labelled as such.

## 0. The critical distinction: three programs, not one

"Herdr" is currently three separate programs that do **not** share agents or config:

| Program | Binary | What it is | Repo |
|---|---|---|---|
| Herdr TUI (original) | `herdr` | Terminal multiplexer / workspace manager running inside your terminal, own background server | https://github.com/herdrdev/herdr |
| Herdr app (new desktop GUI) | `herdr-app` | Native desktop app for terminals/coding agents; window only | https://github.com/herdrdev/herdr-app |
| herdr-core | `hc` | Headless server that actually runs terminals/agents for the app; draws nothing | https://github.com/herdrdev/herdr-core |

Evidence: homepage FAQ says the app is "a new, separate program built on herdr-core. They don't share agents, so what runs in one doesn't show up in the other" vs Herdr TUI (https://herdr.dev/). App guide: "`herdr-app` controls this app; `hc` controls herdr-core" (https://github.com/herdrdev/herdr-app/blob/master/defaults/AGENTS.md). TUI docs live under https://herdr.dev/tui/ and https://herdr.dev/docs/ (which redirects into `/tui/docs/...`).

**Implication for LOCUS (inferred):** LOCUS must pick one stack. Layouts/mods belong to the app+core stack; plugins/socket-API/`config.toml` belong to the TUI stack. Mixing concepts (e.g. expecting a TUI plugin to appear in the app) will not work.

## 1. What Herdr is

- App: "A native app for running coding agents. They run in herdr-core, so they keep going when you close the window, and your agent can change any part of the app." (https://herdr.dev/)
- herdr-core: "terminals for coding agents"; `hc` "runs programs and coding agents in terminals that stay alive after you leave" (https://herdr.dev/core/ , https://github.com/herdrdev/herdr-core).
- TUI: "a terminal workspace manager. It keeps real terminal processes running and adds structure around them" — workspaces/tabs/panes, detach/reattach, agent state marking (https://herdr.dev/tui/docs/concepts/ , https://github.com/herdrdev/herdr).
- Both stacks: real terminals (no wrapping/replacing agent CLIs), multi-machine over SSH in one sidebar/list, agent status (working/blocked/done/idle) surfaced so you see who needs you (https://herdr.dev/ , https://herdr.dev/tui/).
- App also has phone clients (iPhone/iPad/Android via App Store/Google Play) talking directly to your machines over SSH/Tailscale, no account (https://herdr.dev/). Whether LOCUS needs this: UNKNOWN / out of scope here.

## 2. License

- All three: Apache License 2.0. Homepage: "The app, herdr-core and Herdr TUI are open source under Apache 2.0" (https://herdr.dev/). Each GitHub repo also reports Apache-2.0 (URLs in table above). `hc --licenses` prints bundled third-party licenses (https://github.com/herdrdev/herdr-core).

## 3. Install method and platforms

Observed install commands (not run here):

- App, Linux/macOS: `curl -fsSL https://releases.herdr.dev/app/install.sh | sh` (https://herdr.dev/ , https://github.com/herdrdev/herdr-app). Also macOS Apple Silicon: DMG download or `brew install --cask herdr-app`. Windows x64 PowerShell: `irm https://releases.herdr.dev/app/install.ps1 | iex` (Windows 10 1803+, needs curl+tar). App installer also installs herdr-core if missing.
- herdr-core alone, Linux/macOS: `curl -fsSL https://releases.herdr.dev/core/install.sh | sh`; Windows: `powershell -c "irm https://releases.herdr.dev/core/install.ps1 | iex"` (https://github.com/herdrdev/herdr-core).
- TUI: `curl -fsSL https://herdr.dev/install.sh | sh`, or `brew install herdr`, `mise use -g herdr`, Windows `powershell -ExecutionPolicy Bypass -c "irm https://herdr.dev/install.ps1 | iex"` (https://github.com/herdrdev/herdr).
- Build from source: app needs Rust 1.95.0 + Zig 0.16.0 + `just` (https://github.com/herdrdev/herdr-app); core needs Rust + Zig 0.16 + `just` (https://github.com/herdrdev/herdr-core); TUI is a Rust binary, `cargo build --release` (https://github.com/herdrdev/herdr).

Platforms:

- App: macOS (Apple silicon; Intel = build from source), Linux x86_64+arm64 (needs desktop session + working Vulkan driver), Windows x86_64 (https://herdr.dev/ , https://github.com/herdrdev/herdr-app).
- herdr-core: Linux/macOS x86_64+aarch64, Windows x86_64; Linux builds static; Windows templates/quoted shell commands need `sh` on PATH (e.g. Git for Windows) (https://github.com/herdrdev/herdr-core).
- TUI: "one binary for macOS, Linux, and Windows" (https://herdr.dev/tui/). Exact arch matrix for TUI: UNKNOWN from pages fetched.
- Remote machines join over SSH whatever they run (app/core) (https://herdr.dev/).

## 4. Config file format / location

Three different homes — do not conflate:

### 4a. Herdr app: `~/.config/herdr-app/` (plain files, mostly JSON + JS)

Layout, sidebar, tabs, keys, themes are plain files there; an `AGENTS.md` in that folder explains them to an agent (https://herdr.dev/). Observed tree (https://herdr.dev/ , https://github.com/herdrdev/herdr-app/blob/master/defaults/AGENTS.md):

```
~/.config/herdr-app/
├── AGENTS.md        # written by Herdr every start; the mod/layout guide
├── AGENTS.local.md  # person's own notes; never overwritten
├── settings.json    # fonts, theme, sounds, zoom, worktree dir, layout options
├── keys.json        # what every key does
├── programs.json    # how programs show (name, icon, tile)
├── layouts/<name>.json
├── mods/<name>/     # main.js + mod.json
└── themes/
```

Plus Herdr-managed state files (`view.json`, `shared.json`, `data/`, `layouts/.state/`, `frame/`, `icons/`) that must not be hand-edited. Edits apply live (within ~a second); invalid edit keeps last good version and writes `<name>.error`. Shipped layouts/mods are read-only and replaced on every start — clone before editing structure/code. `HERDR_APP_HOME` selects an alternate home/window (observed in guide). Windows location of the app home: **UNKNOWN** from official pages fetched (do not assume `%APPDATA%` or `%USERPROFILE%\.config`).

### 4b. herdr-core: `~/.config/herdr-core/config.toml`

TOML. Windows: `%APPDATA%\herdr-core\config.toml`, or `$XDG_CONFIG_HOME/herdr-core/config.toml` when set. Observed keys: `shell = ["nu"]` (argv list), `restore_screen`, `notes_quiet`, `draft_wait`, and `notes = false` (from `hc --help` text in docs). Changes apply without core restart for shell/draft settings (https://github.com/herdrdev/herdr-core , https://github.com/herdrdev/herdr-core/blob/master/docs/commands.md).

### 4c. Herdr TUI: `~/.config/herdr/config.toml`

TOML; Windows `%APPDATA%\herdr\config.toml`. Works with no config; `herdr --default-config` prints full defaults; `herdr server reload-config` reloads most UI settings without restarting panes. Invalid values fall back to safe defaults with a startup warning (https://herdr.dev/tui/docs/configuration/).

## 5. Layouts system (app only)

- A layout is one JSON file `layouts/<name>.json` = the whole window: a tree of nodes. Node types: `block` (content = mod / terminal / tab / agent), `row`, `column`, `stack` (one visible child + optional header). Node props include `id`, `size` (`px` or `weight`), `min`/`max`, `hidden`, background/border/radius/shadow/focus paint, `padding`, `gap`, `divider`, `resizable`, `floating`, root-only `titlebar`/`window_blur`/`title`/`preview`/`terminal_menu`/`link_handlers`/`toast`, and root `options` (switch/choice settings shown in Settings > Look, readable by mods via `layoutOptions()`) (https://github.com/herdrdev/herdr-app/blob/master/defaults/AGENTS.md).
- Built-in layouts: `main` ("Herdr"), `terminals` ("Terminals"), `win98` ("Herdr 98") (https://github.com/herdrdev/herdr-app). `layout.switch` (`ctrl-shift-l`) cycles; `layout.clone`/`mod.clone`, `layout.set`, `layout.toggle/show/hide/resize/select/reset` are app commands (https://github.com/herdrdev/herdr-app/blob/master/docs/commands.md).
- Sharing: layouts at herdr.dev/layouts, mods at herdr.dev/mods; a shared layout folder contains `layouts/<name>.json` + needed `mods/<name>/` + `RECIPE.md` + `preview.png`; share via public GitHub repo with topic `herdr-layout` / `herdr-mod` (guide URL above). Gallery (https://herdr.dev/gallery/) shows many community layouts/mods (PR panels, inbox sidebars, quota status bars, themes) — evidence the system is expressive, not evidence any specific gallery item is installable/maintained.
- TUI has no equivalent whole-window layout file; it has declarative tab layout export/apply over the socket API (see §7) and sidebar row layouts in TOML (see §10).

## 6. Mods / plugins system

### 6a. App mods: JavaScript, GPUI, trusted code

- Format: `mods/<name>/main.js` (view) + `mod.json` (first placement: `place` right/left/top/bottom/none, `size`; also `focusable`, `palette` entries, `overlay` size, `link_handlers`), optional `link.js`, extra `*.js`/`*.svg` modules (guide URL above; https://github.com/herdrdev/herdr-app/blob/master/docs/mods.md).
- Language/API: JavaScript describing native GPUI elements via **gpui-kit** (`div()`, flex, `.on_click`) — "There's no DOM: the script describes, Rust draws." No HTML/CSS/webview/Node APIs/`setTimeout`. Mods import from `"herdr"` (data + commands: e.g. `spaces()`, `terminals()`, `run(name,args)`, `exec`, `fetch`, `theme()`, `props()`, shared/per-mod state) and `"gpui-kit"`/`"gpui-base"`. Full API for the installed version is in generated `herdr.d.ts` + `gpui-kit.d.ts` beside the installed guide — **those .d.ts files were not fetched here, so the complete mod API surface is UNKNOWN** beyond examples in the guide.
- Lifecycle: hot reload on save; broken save keeps old version + error in `herdr-app status`; `herdr-app check <mod folder>` loads/renders once (does not replace visual check). Copies stay alive while their block is in the layout, timers keep running hidden.
- Power/trust: "Mods can run programs, read files and use the network. Only install code you trust." / "Mods are trusted code, not sandboxed extensions" (https://github.com/herdrdev/herdr-app/blob/master/docs/mods.md , https://github.com/herdrdev/herdr-app). Project mods can live in a repo's `.herdr/mods/<name>/main.js`; Herdr asks before copying them in (guide).
- Homepage claims "1972 mods" (https://herdr.dev/) — marketing count, not independently verified.

### 6b. TUI plugins: any executable, TOML manifest, CLI is the API

- Format: directory with `herdr-plugin.toml` manifest (`id`, `name`, `version`, `min_herdr_version` required; `platforms`, `[[build]]`, `[[startup]]`, `[[actions]]`, `[[events]]`, `[[panes]]`, `[[link_handlers]]`; commands are argv arrays, no shell expansion) (https://herdr.dev/tui/docs/plugins/).
- Language: anything runnable — Bash, JS/Node, Lua, Rust binary, Python, Go, Bun, PowerShell. "There is no separate plugin SDK… The entire Herdr CLI is the plugin API." Plugins call back via `HERDR_BIN_PATH` (portable) or raw socket (`HERDR_SOCKET_PATH`). Runtime env includes `HERDR_PLUGIN_ID/ROOT/CONFIG_DIR/STATE_DIR/CONTEXT_JSON` etc.
- Install: `herdr plugin install owner/repo[/subdir]` (GitHub shorthand, preview + confirm, `--yes`, `--ref` pin), `herdr plugin link /path` for local dev, `plugin list/update/uninstall/unlink`, `plugin action invoke`, `plugin pane open`, `plugin log list`. No sandbox; runs as your user (same URL).
- Plugin v1 limits: no runtime action registration, no native non-terminal UI; actions/hooks/panes/link handlers are manifest-declared.

## 7. Automation: CLI / socket / API

All three stacks are automatable; surfaces differ.

### herdr-core (`hc`) — CLI + OpenRPC socket API

- CLI (generated reference): https://github.com/herdrdev/herdr-core/blob/master/docs/commands.md . Core verbs: `hc run [--bg] [--name X] [--on machine] <cmd|template> [task]`, `hc ls [--all] [--label k=v]`, `hc get/attach/read/kill/rm/label/keep`, `hc send <t> <text>`, `hc keys`, `hc interrupt`, `hc wait [--output X] [--children]`, `hc put <t> <file>`, `hc machine add|ls|login|update|rename|rm`, `hc events`, `hc exec`, `hc file read|write|edit`, `hc templates`, `hc server start|stop|status|restart`, `hc update`, `hc connect`, `hc schema`. `--json` output (default when piped). Terminal addresses like `t7`, names, or `machine/t7`.
- API: `hc schema` prints request/response API as OpenRPC + JSON Schema; `rpc.discover` returns same from running core. Unix socket on Unix, named pipe on Windows; plain mode = JSON-RPC 2.0 one message/line; framed mode for `terminal.attach` streams + uploads; `events.subscribe` for live events (created/finished/status/title/labels/size/foreground/…); `doc.get/doc.set` opaque JSON documents with versioning. Status: "preview (protocol generation 1, version 0.x)", API only grows within generation (https://github.com/herdrdev/herdr-core/blob/master/schema/README.md). Exact socket path/default endpoint rules: **UNKNOWN** (linked "endpoint rules" page not fetched).
- Agent manual in one read: `hc --skill`. Templates give an agent a command+role (`hc templates`) (https://github.com/herdrdev/herdr-core).

### Herdr app (`herdr-app`) — window commands

- `herdr-app --skill` (agent guide for driving window), `herdr-app ls`, `herdr-app status`, `herdr-app commands`, `herdr-app do <action> [--flag value | '<json>']`, `herdr-app check <mod>`, `herdr-app shot [file.png]`. Actions include `space.*`, `tab.*`, `pane.*`, `terminal.*`, `agent.focus/next/prev/select`, `layout.*`, `mod.open/clone`, `overlay.close`, etc.; mods can add actions not in the list (https://github.com/herdrdev/herdr-app , https://github.com/herdrdev/herdr-app/blob/master/docs/commands.md). Whether `herdr-app do` works with no window open: docs say `commands` works without one, `ls`/`status` inspect the open window; `do` is described as "in the open window" — assume window required until tested.

### Herdr TUI (`herdr`) — CLI wrappers + local socket API

- CLI examples: `herdr workspace create --cwd ~/project --label api`, `herdr tab create`, `herdr pane split/run/read/layout/resize/swap/zoom`, `herdr agent wait <pane> --until done`, `herdr api schema [--json|--output]`, `herdr api snapshot` (https://herdr.dev/tui/docs/socket-api/).
- Raw socket: dot-notation methods (`workspace.*`, `tab.*`, `pane.*` incl. `pane.send_text/send_keys/read/report_agent/report_metadata/wait_for_output`, `layout.export/apply/set_split_ratio`, `agent.list/get/read/prompt/wait/start/focus`, `events.subscribe/wait`, `plugin.*`, `server.stop/reload_config`, …). `layout.export` returns BSP tree (`pane`/`split` nodes with label/cwd/command/env); `layout.apply` creates fresh tab from tree (does not preserve live PTYs/scrollback/processes). Pane processes get injected `HERDR_SOCKET_PATH`, `HERDR_ENV=1`, `HERDR_WORKSPACE_ID/TAB_ID/PANE_ID` (same URL). Socket path on disk: **UNKNOWN** from fetched pages (env var is the documented handle).

## 8. Agent communication features

- App/core: an agent starts helpers and hears back without copy-paste: `hc run --bg codex "review my diff. Done: hc send t1"`, steer with `hc send t3 "take another look"`, reports arrive in parent's input as `<hc from="t3 reviewer">…` (https://herdr.dev/ , https://herdr.dev/core/). Helpers are children of the starter, report on done/needs-attention, stop when parent stops unless `--outlive-parent`; `hc wait --children all`, `hc read --lines N` (https://github.com/herdrdev/herdr-core). Draft-wait protects unfinished human typing from sends/notes (config in §4b).
- Status protocol (app/core): **OSC 7501** Program Status Protocol — program reports `working/blocked/done/idle` (+error in core docs); core stores, never screen-scrapes or brand-detects. One-liner: `printf '\e]7501;state=blocked:app=my-agent\e\\'`. No report = no status = not in agents list. Inside tmux-in-Herdr it cannot report (https://herdr.dev/ , https://herdr.dev/core/).
- TUI: agent detection from foreground processes + screen manifests + optional integrations; states `blocked/working/done/idle/unknown`; agents drive Herdr via CLI/socket (spawn panes, prompt each other, `agent.wait` until genuinely blocked, `agent.prompt` with atomic wait; prompt to blocked agent returns `agent_blocked` without sending) (https://herdr.dev/tui/docs/concepts/ , https://herdr.dev/tui/docs/socket-api/ , https://github.com/herdrdev/herdr). Custom state/metadata via hooks/plugins (`pane.report_agent`, `pane report-metadata --token k=v`).
- Multi-machine: `hc machine add vps`, `hc run --on vps --bg claude`, combined `hc ls`; app sidebar merges machines; TUI saved SSH machines with combined agent list (URLs above).

## 9. Terminal / workspace model

- App/core: **machine → space → tab → pane**. Space = work on one machine, usually one repo; tab = piece of work; pane = terminal or mod panel, split right/down. Unnamed space follows first terminal's folder/repo; new tabs start in focused terminal's folder. Agents sidebar merges spaces incl. sub-agents (workers without panes open in peek; `terminal.keep` gives pane, `terminal.park` removes it). Closing window leaves terminals running in core; closing pane/tab/space ends its terminals. Reboot/core-stop: panes return with shell in last folder, agent not auto-restarted (except OSC 7577 resume-capable programs). Structure stored per-machine in core's `herdr-app` document; screens share structure/terminals, keep own focus/zoom (https://github.com/herdrdev/herdr-app , guide URL in §4a).
- Core alone: flat terminals with addresses/names/labels/parent-child tree; no spaces/tabs unless a client (app) imposes them via labels (`herdr.space=<id>`, `herdr.tab=<id>` adoption) (guide).
- TUI: **session → workspace → tab → pane**. Workspace = top-level project container; tab = layout inside workspace; pane = real terminal, split right/down. Named sessions = separate server namespaces/sockets/state. Background server owns panes; clients attach/detach (`ctrl+b q`); multiple clients can view different tabs. Mouse-native + keyboard optional (https://herdr.dev/tui/docs/concepts/).

## 10. Keyboard shortcuts

- App: no prefix; direct chords in `keys.json`, sections `global`, `layout:<name>`, `terminal`, `mod:<name>` (more specific wins). Action = command name, `name:value`, typed-args object, `send:<text>`, `<mod>.<command>`, or `terminal` (pass through). Observed defaults/examples: `ctrl-shift-p`/`cmd-shift-p` command palette, `ctrl-shift-l` layout switch, `ctrl-shift-b` toggle sidebar, `ctrl-shift-f`/`cmd-f` terminal find, `ctrl-alt-shift-escape` unrebindable rescue reset. Full default keymap: **UNKNOWN** (lives in installed `keys.json`; gallery examples like `cmd-shift-g`, `cmd-alt-t`, `Cmd+Shift+H` are mod-specific, not defaults) (guide; https://github.com/herdrdev/herdr-app ; https://herdr.dev/gallery/).
- TUI: tmux-style prefix, default `ctrl+b`, then action key. Observed defaults: `prefix+c` new tab, `prefix+v`/`prefix+minus` split right/down, `prefix+h/j/k/l` focus pane, `prefix+w` workspace navigation (navigate mode), `prefix+q` detach, `prefix+z` zoom, `prefix+x` close pane, `prefix+r` resize mode, `prefix+[` copy mode, `prefix+n/p` next/prev tab, `prefix+1..9` jump tab, `prefix+shift+n` new workspace, `prefix+g` goto picker, `prefix+b` toggle sidebar, `prefix+?` help, `prefix+s` settings. All rebindable in `[keys]`; direct chords and `[[keys.command]]` custom commands (popup/pane/shell/plugin_action) supported (https://herdr.dev/tui/docs/keyboard/ via search result + https://herdr.dev/tui/docs/configuration/). Note: keyboard page itself was surfaced via search snippet, not fully fetched — treat list as documented-but-unverified.
- Core attach: `ctrl+\` detaches `hc attach` (https://herdr.dev/core/).

## 11. Status bar / sidebar customization

- App: sidebar/tab bar/status are mods in a layout — replaceable wholesale. Shipped mods usable in personal layouts: `spaces`, `agents`, `tabs`, `pane`, `workspace-chrome`, `workspace-status`; default `main` layout has **no status row** (agent count in Agents heading, git branch in pane headers). Sidebar folds to rail (44px; 76px macOS), compact under 160px. Gallery proves extreme customization (quota bars, inbox, kanban, visual-novel, etc.) via mods (guide; https://herdr.dev/gallery/).
- TUI: declarative, no code needed. Sidebar row layouts in TOML: `[ui.sidebar.agents] rows = [["state_icon","machine","workspace","tab"],["agent"]]`, `[ui.sidebar.spaces] rows = [["state_icon","workspace"],["branch","git_status"]]`; tokens incl. custom `$name` metadata, per-token style/rules, `rows_by_agent` overrides, `row_gap`. Status area: `[ui] tab_bar_right = [{type="zoom"},{type="hostname"},{type="datetime",format="%H:%M"},{type="text",text="prod"},{type="command",command="~/.config/herdr/status.sh",interval_seconds=5}]` (empty by default; command = last line of output, ESC stripped). Also `tab_bar_position`, `status_indicators="symbols"`, themes + `[theme.custom]` colors incl. `sidebar_bg` (https://herdr.dev/tui/docs/configuration/).

## 12. UNKNOWN / not verified

- Nothing was run: no `herdr`/`hc`/`herdr-app` on this VM. All behavior above is documentation-observed.
- Complete app mod API (`herdr.d.ts`/`gpui-kit.d.ts`), complete default `keys.json`, complete `settings.json` schema: UNKNOWN (generated/installed files).
- Windows app-home path; exact TUI/core socket paths; TUI arch matrix; version numbers current at audit time (gallery mentions layout clones of "main 0.1.16"/"0.1.12", plugin manifest example `min_herdr_version="0.7.0"` — not current-version evidence).
- Pricing beyond "free/open source", telemetry details beyond app README (usage telemetry on by default in releases, off in Settings → Privacy; mods unsandboxed) (https://github.com/herdrdev/herdr-app).
- Stability guarantees: core API explicitly preview 0.x; app/TUI API stability policy UNKNOWN from fetched pages.

---

## What LOCUS can reuse natively

(Inferred from documented surfaces; assumes LOCUS drives Herdr as an external runtime rather than forking it.)

1. **Terminal/agent runtime**: persistent terminals surviving client close, detach/reattach, multi-machine SSH, parent/child helper agents with report-back (`hc run/send/wait/read`, or TUI `agent.prompt/wait`). LOCUS does not need its own PTY server/multiplexer if it adopts one stack.
2. **Agent status**: OSC 7501 reporting (app/core) or TUI detection + `report_agent`/`report-metadata` — LOCUS agents/scripts can report state + custom sidebar tokens with one escape sequence / CLI call.
3. **Automation surfaces**: `hc` CLI `--json` + OpenRPC socket + events; `herdr-app do` window actions; TUI CLI + socket methods incl. `layout.export/apply`, `session.snapshot`, event subscriptions. Schema commands (`hc schema`, `herdr api schema --json`) let LOCUS generate/validate its client against the installed version.
4. **UI customization**: app layouts (JSON tree) + JS mods for LOCUS panels/sidebar/status; or TUI TOML sidebar rows + `tab_bar_right` command status + plugins (any language) if LOCUS stays terminal-native.
5. **Agent-facing docs**: `hc --skill`, `herdr-app --skill`, installed `AGENTS.md` — LOCUS can point its agents at these instead of writing Herdr manuals.
6. **License**: Apache-2.0 permits embedding/forking with attribution/NOTICE compliance.

## Adapter boundary LOCUS must build itself

1. **Stack choice + isolation**: pick app+core *or* TUI; never assume shared state between them. Adapter must detect which binaries exist (`herdr` vs `hc`/`herdr-app`), their versions, and degrade cleanly when absent (as on this VM).
2. **Concept mapping**: LOCUS projects/tasks/agents ↔ space/tab/pane/terminal (app) or workspace/tab/pane (TUI), including ID translation (`t7`, `machine/t7`, `w1:p1`), label conventions, and persistence of the mapping across restarts/reboots (Herdr restores shells/layout, not agent work).
3. **Client implementation**: spawn/parse CLI JSON or speak socket JSON-RPC (plain + framed attach if LOCUS renders terminals; event subscription + snapshot reconciliation). Handle preview-API drift via schema checks, reconnects, `missed` events, multi-machine addressing.
4. **Status bridge**: make LOCUS agents emit OSC 7501 (or TUI metadata reports) with LOCUS state semantics; decide mapping for blocked/done/idle and who clears "done".
5. **UI assets**: author/ship LOCUS layout JSON + mods (JS/GPUI, `herdr-app check` in CI) or TUI config/plugin manifest; handle clone-don't-edit-shipped rules, hot-reload errors (`.error` files), keybinding conflicts (`keys.json` merge / `[keys]` overrides).
6. **Trust/security**: mods and plugins are unsandboxed trusted code with network/exec/file access; LOCUS must vet/pin anything it installs, surface install previews, and never auto-install gallery/third-party code. Same for `curl | sh` installers — pin/verify or use package managers.
7. **Lifecycle policy**: when LOCUS starts/stops core/server, kills vs parks terminals, cleans helper trees (`--outlive-parent`), and what happens on reboot/update/telemetry settings.

## Open questions needing a real Herdr install on user's laptop

1. Which stack does the user actually run/intend — TUI (`herdr`), app+core (`herdr-app`/`hc`), or both? OS/arch and versions (`herdr --version`, `hc --version`, app version)?
2. Installed defaults: full `keys.json`, `settings.json`, `herdr.d.ts`/`gpui-kit.d.ts` mod API, `hc schema` / `herdr api schema --json` output, socket/endpoint paths, Windows app-home path if applicable.
3. Do the user's actual agents (which ones?) emit OSC 7501 / get detected by TUI, with correct blocked/done transitions? Any tmux-inside-Herdr usage breaking status?
4. Real behavior checks: `herdr-app do` without window open; helper report-back format/timing; draft-wait interaction; reboot/core-crash restore; multi-machine SSH latency/reconnect; mod hot-reload + `herdr-app check` failure modes.
5. Performance/resource use with user's typical agent count; Vulkan/desktop-session constraints if Linux; phone client need.
6. Update cadence/breaking changes in practice (core API preview 0.x), and whether pinning a Herdr version for LOCUS is acceptable to the user.
