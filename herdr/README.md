# LOCUS Herdr integration assets

Verified 2026-12-31 against real installs (herdr-app 0.1.21,
hc/herdr-core 0.1.23, Herdr TUI 0.9.5; headless evidence in
`docs/research/herdr-wave2.md`, native-UI evidence in
`docs/research/herdr-native-ui.md`): all 11 mods pass
`herdr-app check`, the layout applies (`layout: "locus"`, `errors: []`),
and the window **renders for real** under Xvfb + lavapipe
(`libxkbcommon-x11-0` + `mesa-vulkan-drivers`): screenshots of all 8
views at 1920×1200/1920×1080/1366×768 are in
`docs/terminal/images/native-*.png`, the Workspace dropdown and the
Settings theme switch (Tokyo Night/Dracula, persisted in
`~/.locus/ui.json`) were driven by real clicks. Keyboard feel, resize
drag, IME, and non-Linux behaviour remain laptop checks
(`docs/LAPTOP-VALIDATION.md`).

## Which stack is primary, and why

**Primary: Herdr app (`herdr-app`) + herdr-core (`hc`).**
**Alternative: Herdr TUI (`herdr`)** — assets in `tui/`, kept as fallback.

These are three separate programs that do not share agents or config.
Only app+core has whole-window layouts + JavaScript mods for native
panels (top bar, agent sidebar, inspector, status bar,
board/inbox/kanban/summary), terminals that survive window close
(`hc run/send/wait`), and OSC 7501 agent status stored by core. The TUI
stack is a terminal-native fallback (sidebar rows + `tab_bar_right`,
plugin actions shelling out to the `locus` CLI); a TUI plugin cannot
appear in the app and app mods cannot appear in the TUI — do not mix.

## Layout of this directory

```
herdr/
├── README.md                  this file
├── STATE-SCHEMA.md            ~/.locus/state.json contract + EXAMPLE
├── app/
│   ├── layouts/locus.json     top bar / agents / center stack (8 views) /
│   │                          inspector / status bar, Tokyo Night default
│   ├── themes/                locus-tokyo-night.json, locus-dracula.json
│   ├── shared/locus-ui.js     single source: tokens, StateView, components
│   └── mods/                  locus-{topbar,agents,inspector,statusbar,
│                              board,inbox,pr,issues,kanban,summary,settings}
│                              (each carries a generated shared.js copy;
│                              edit shared/locus-ui.js, run
│                              scripts/sync-herdr-shared.sh)
└── tui/
    ├── config.toml            fragment for ~/.config/herdr/config.toml
    └── plugin/locus/herdr-plugin.toml
```

Each mod is `main.js` + `shared.js` (generated) + `mod.json` (`place`,
`size`, `focusable`, `title`; board/inbox/pr/issues/kanban/summary/
settings also have an `overlay` dialog spec and a palette entry). The
top bar is a single Workspace dropdown over the center stack
(Terminal/Board/Inbox/PR/Issues/Kanban/Summary/Settings). Mutations go
through `exec("locus", argv)` so CLI approval/verification gates stay
in force; the only approval `--yes` is behind an inline confirmation
showing the exact command. There is **no layout
binding to a named "Coordinator" terminal**: the Terminal center block is
`{ "tab": "active" }`; a specific terminal needs its runtime core
address, which is not layout config.

## Install (app stack)

1. Install Herdr app + core. Download the installer, **read it**, then
   run it — do not pipe scripts blindly:

   ```sh
   curl -fsSL -o /tmp/herdr-app-install.sh https://releases.herdr.dev/app/install.sh
   less /tmp/herdr-app-install.sh
   sh /tmp/herdr-app-install.sh   # also installs herdr-core if missing
   ```

   Record `herdr-app --version` / `hc --version`. The mods target the
   0.1.21 API; if yours differ, re-check against the installed
   `~/.config/herdr-app/AGENTS.md` + `herdr.d.ts` (regenerated on every
   app start, the source of truth for that version).
2. Start the app once so it creates `~/.config/herdr-app/`.
3. Copy assets in (or let `scripts/install.sh` do it — copy only where
   absent, never overwrite; it honours `HERDR_APP_HOME`/`XDG_CONFIG_HOME`,
   the manual `cp` does not):

   ```sh
   cp herdr/app/layouts/locus.json ~/.config/herdr-app/layouts/
   cp -r herdr/app/mods/locus-*    ~/.config/herdr-app/mods/
   cp herdr/app/themes/locus-*.json ~/.config/herdr-app/themes/
   ```

4. Switch: `herdr-app do layout.switch --name locus`, then confirm
   `herdr-app status` shows `"layout": "locus", "errors": []`. An
   invalid edit keeps the last good version and writes a `<name>.error`
   file — check for those if nothing changes.

**Check on copies:** `herdr-app check <mod folder>` writes generated
`jsconfig.json` + `gpui-kit.d.ts` (~830 KB) into the checked folder.
Run it on a copy, not in this repo; generated files are version-tied
and not committed.

**Clone-before-edit:** shipped layouts/mods are read-only and replaced
on every start; clone before editing. LOCUS names (`locus`, `locus-*`)
do not collide with shipped ones.

**Trusted code:** mods are unsandboxed ("Mods can run programs, read
files and use the network"). These mods only read
`~/.locus/state.json` (`readTextFile(home() + "/.locus/state.json")`
every 3 s), set one shared selection key, and run `layout.select`.
Review before installing; TUI plugins are likewise unsandboxed.

## Install (TUI stack, alternative)

1. Merge `tui/config.toml` into `~/.config/herdr/config.toml` by hand
   (`herdr --default-config` shows real defaults), then
   `herdr server reload-config`. The tab-bar command runs
   `locus status --oneline` every 5 s; `locus` must be on PATH.
2. `herdr plugin link <path>/herdr/tui/plugin/locus`. Actions invoke
   `locus` via argv arrays, no shell. Platforms: linux/macos claimed,
   windows not.

## How state.json flows

```
locus CLI ──writes (atomically)──▶ ~/.locus/state.json ──read by──▶ mods
```

- Schema: `STATE-SCHEMA.md`. `locus init`, `locus state`, and task/inbox
  mutations rewrite it; writing never touches the network (the `github`
  section embeds the last `locus github` cache).
- Mods re-read every 3 s (`cx.timer.every` + `cx.spawn` +
  `readTextFile`), so changes appear without restart. During
  `herdr-app check` they read nothing (`checking()` guard).
- **No fake live data:** missing/corrupt state → "state unavailable",
  no numbers; older than 120 s (or implausibly far in the future) →
  `STALE` banner; `schema_version` other than 1 → "unsupported
  schema_version", no data. Missing fields render "unavailable"
  individually; a missing file never looks like "all clear".
- **Known limitation:** mods hardcode `~/.locus/state.json`. With a
  custom `LOCUS_HOME`/`--home` the panels honestly show
  unavailable/STALE for the default path instead of that state.

## Still unverified

Visual rendering of every mod/layout, click/keyboard/resize feel in a
real window (headless `layout.select`/`layout.resize`/`app.zoom_*`/
`mod.open` return ok, `errors: []`), overlay dialog feel, Windows
(app-home path, `home()` shape, mods), API stability across Herdr 0.x
updates (`herdr-app check` on copies is the early warning), and OSC
7501 status from real agents.

## Laptop validation

Follow `docs/LAPTOP-VALIDATION.md` §1/§3: record versions, check copies
of all 11 mods, copy assets in, switch layout, confirm `errors: []`,
look at it, then state-honesty tests (missing → unavailable, stale →
STALE, fresh → live within ~3 s of `locus task add`).
