# LOCUS Herdr integration assets

UNVERIFIED against real Herdr install, API from docs audit 2026-12-31
(`docs/research/herdr-audit.md`). Nothing here has run against Herdr yet:
this VM has no `herdr` / `hc` / `herdr-app`. Every mod is defensive —
guarded calls, fallback rendering, and missing/stale state shown as
unavailable/STALE rather than faked — but the exact mod/layout/plugin
schemas must be confirmed on the laptop (steps at the bottom) before
any of this is trusted.

## Which stack is primary, and why

**Primary: Herdr app (`herdr-app`) + herdr-core (`hc`).**
**Alternative: Herdr TUI (`herdr`)** — assets in `tui/`, kept as fallback.

The audit's critical finding is that these are three separate programs
that do not share agents or config. LOCUS picks app+core as primary
because only that stack has the surfaces the LOCUS UI needs:

- Whole-window **layouts** (JSON tree) + JavaScript **mods** describing
  native GPUI panels — top bar, agent sidebar, inspector, status bar,
  board/inbox/kanban/summary panels. The TUI has no native non-terminal
  UI; its plugins are terminal panes and CLI actions only.
- **herdr-core** keeps terminals/agents alive when the window closes,
  with parent/child helper agents and report-back (`hc run/send/wait`).
- Agent status via the **OSC 7501** protocol, stored by core rather than
  screen-scraped.

The TUI stack remains a reasonable terminal-native fallback: declarative
sidebar rows + `tab_bar_right` in `config.toml`, and a plugin whose
actions shell out to the `locus` CLI. But a TUI plugin cannot appear in
the app, and app mods cannot appear in the TUI — do not mix them.

## Layout of this directory

```
herdr/
├── README.md                  this file
├── STATE-SCHEMA.md            ~/.locus/state.json contract + EXAMPLE
├── app/
│   ├── layouts/locus.json     whole-window layout (top bar / agents /
│   │                          Michie terminal / inspector / status bar)
│   └── mods/
│       ├── locus-topbar/      "locus." + view switcher + Status/Settings
│       ├── locus-agents/      Michie/Sweet/Suro/Alexandra/Dipan + status
│       ├── locus-inspector/   engine/model/context/tokens/memory/MCP/task
│       ├── locus-statusbar/   workers n/2 + usage
│       ├── locus-board/       tasks by state column
│       ├── locus-inbox/       pending decision items
│       ├── locus-kanban/      tasks by column, compact, with assignee
│       └── locus-summary/     usage numbers, only if present in state
└── tui/
    ├── config.toml            fragment to merge into ~/.config/herdr/config.toml
    └── plugin/locus/herdr-plugin.toml   TUI plugin manifest (locus CLI actions)
```

Each mod is `main.js` + `mod.json`. `mod.json` uses only audit-documented
fields (`place`, `size`, `focusable`); palette/overlay/link-handler shapes
were not documented, so they are omitted rather than guessed.
Board/Inbox/Kanban/Summary use `place: "none"` — they are opened from the
top bar (`mod.open`), not placed in the main layout.

## Install (app stack)

1. Install Herdr app + core per the audit (e.g. on Linux/macOS:
   `curl -fsSL https://releases.herdr.dev/app/install.sh | sh` — this also
   installs herdr-core if missing). Verify the installer yourself first;
   do not pipe scripts blindly.
2. Start the app once so it creates `~/.config/herdr-app/` (with its
   generated `AGENTS.md`, `herdr.d.ts`, `gpui-kit.d.ts`).
3. Copy the LOCUS assets in:

   ```sh
   cp herdr/app/layouts/locus.json ~/.config/herdr-app/layouts/
   cp -r herdr/app/mods/locus-*    ~/.config/herdr-app/mods/
   ```

4. Switch to the layout (`ctrl-shift-l` cycles layouts per the audit, or
   the `layout.set` command). Edits apply live within ~a second; an
   invalid edit keeps the last good version and writes a `<name>.error`
   file — check for those if nothing changes.

**Clone-before-edit warning:** layouts/mods shipped with Herdr are
read-only and replaced on every start. Never edit a shipped layout/mod in
place expecting it to stick — clone it first (`layout.clone` / `mod.clone`)
and edit the clone. The LOCUS files here are already separate names
(`locus`, `locus-*`), so they should not collide with shipped ones, but
verify on the laptop.

**Trusted-code warning:** mods are trusted, unsandboxed code — "Mods can
run programs, read files and use the network. Only install code you
trust." These LOCUS mods run one fixed read command (`cat
~/.locus/state.json`) and open other LOCUS mods/layouts; review them
before installing, and apply the same suspicion to any third-party mod.
TUI plugins are likewise unsandboxed and run as your user.

## Install (TUI stack, alternative)

1. Merge `tui/config.toml` into `~/.config/herdr/config.toml` by hand
   (it is a fragment; `herdr --default-config` shows real defaults),
   then `herdr server reload-config`.
2. Link the plugin for local dev: `herdr plugin link <path>/herdr/tui/plugin/locus`
   (exact syntax unverified). Actions invoke the `locus` binary via argv
   arrays — no shell.

Both stacks assume a `locus` CLI on PATH with subcommands `status`
(incl. `status --oneline`), `agents`, `board`, `inbox`, `summary`.
That CLI surface is **proposed here, not verified to exist**; the TUI
assets will do nothing useful until it does.

## How state.json flows

```
locus CLI ──writes (atomically)──▶ ~/.locus/state.json ──read by──▶ mods
```

- Schema: `STATE-SCHEMA.md` (agents/tasks/inbox/usage/updated_at).
- Each mod reads the file via the audit-documented `exec` from the
  `"herdr"` module. The exact `exec` signature is unknown (the generated
  `herdr.d.ts` was not fetched in the audit), so mods try a fixed,
  injection-free `cat ~/.locus/state.json` in shell-string form, then
  argv form (`["sh", "-lc", ...]`, needed for `~` expansion), and accept
  string / `{stdout}` / `{output}` / `{text}` results. All failures are
  caught.
- **No fake live data:** unreadable/missing state renders "state
  unavailable" with no numbers; state older than 120 s renders under a
  `STALE … from <timestamp>` banner. Missing fields render
  "unavailable" individually. An empty inbox in fresh state says so;
  a missing state file never looks like "all clear".
- **Refresh is unresolved:** mods have no documented timer/polling API
  (audit notes no `setTimeout`; copies stay alive while in the layout).
  As written, state loads once per mod load/hot-reload. Live refresh
  needs the real API from `herdr.d.ts` (timer, state subscription, or
  re-render trigger) — see validation steps.

## What's unverified

Everything below is a guess from documentation, labelled as such in the
files themselves:

1. **Mod entry point**: mods export `render` (named + default). The real
   expected export name/shape is unknown.
2. **gpui-kit child attachment**: audit documents `div()`, flex,
   `on_click` only. Mods try `.child(x)` then `.children([x])`, pass
   plain strings as text children, and use no flex-direction/styling API
   (not documented) — panels may render as one row of text until the
   real kit API is read from `gpui-kit.d.ts`.
3. **`exec` signature/result**, `run(name, args)` arg shapes
   (`mod.open`, `layout.set`), `spaces()`/`terminals()`/`props()` return
   shapes — all guarded, all to confirm against `herdr.d.ts`.
4. **Layout JSON field names**: node `type`/`id`/`size` (`px`/`weight`)/
   `min`/`max`/`gap`/`resizable`, root `title`/`options`
   (switch/choice), and block `content: {kind: mod|terminal, name}` are
   the audit's vocabulary, but exact nesting (e.g. how a block names its
   mod or terminal, how `options` entries are shaped) is unconfirmed.
   The center block asks for a native terminal named "Michie"; how a
   layout binds a block to a specific agent's terminal is unknown.
5. **`mod.json` value shapes**: `size` as a bare number, `place` values
   for panel mods (`"none"`), `focusable` — plausible, unconfirmed.
6. **TUI plugin manifest** `[[actions]]`/`[[panes]]` field names
   (`id`/`title`/`command`) and `min_herdr_version = "0.7.0"` (the
   audit's example value, not current-version evidence).
7. **TUI config** keys are audit-documented, but merge behaviour with an
   existing config and the `locus status --oneline` command entry depend
   on the proposed CLI existing.
8. Windows paths for the app home (audit: UNKNOWN), current Herdr
   versions, and API stability (core API is explicitly preview 0.x).

## Laptop validation steps

On a machine with Herdr installed, in order:

1. Record versions: `herdr-app`/`hc`/`herdr` version output; OS/arch.
2. Read the installed `~/.config/herdr-app/AGENTS.md`, `herdr.d.ts`,
   `gpui-kit.d.ts`. Fix, in this order: mod entry point, `div()` child/
   text/flex-direction API, `exec` signature, `run` arg shapes,
   `spaces`/`terminals`/`props` shapes, timer/refresh mechanism.
3. Clone the shipped `main` layout and diff its JSON against
   `app/layouts/locus.json` field by field; adjust block-content,
   size, and options shapes to match reality. Same for a shipped mod's
   `mod.json`.
4. Run `herdr-app check <mod folder>` for each `locus-*` mod; fix errors.
5. Copy assets in (install steps above), switch to the `locus` layout,
   check for `.error` files and `herdr-app status`. Screenshot with
   `herdr-app shot` if useful.
6. State honesty tests, with no `~/.locus/state.json`: every panel must
   say unavailable, none may show numbers. Then write the EXAMPLE from
   `STATE-SCHEMA.md` (fresh `updated_at`): panels show example values;
   Sweet's missing fields and absent Suro/Alexandra/Dipan show
   unavailable. Then set `updated_at` an hour old: STALE banner appears.
7. Click each top-bar view; confirm Board/Inbox/Kanban/Summary open and
   Terminal returns. PR/Issues/Settings are placeholders by design.
8. Confirm the center block is Michie's real terminal (type in it;
   check `hc ls`), and whether closing/reopening the window keeps it.
9. TUI (if used): `herdr --default-config` diff, merge fragment,
   `herdr server reload-config`, `herdr plugin link` + invoke each
   action once the `locus` CLI exists.
10. Report back what differed; update this README's unverified list and
    remove UNVERIFIED headers only for parts actually exercised.
