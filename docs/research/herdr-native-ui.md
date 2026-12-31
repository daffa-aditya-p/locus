# Herdr native UI overhaul (2026-12-31, branch ui-native)

Goal: a native Herdr App experience (coordinator + workers, terminal in
the center, board/inbox/kanban around it — the harness shape from
`docs/research/eko-workflow.md`), not a CLI transcript gallery. The old
gallery (`docs/terminal/`) was transcript renders + a mock reconstruction
with PR/Issues/Settings as dead placeholders; this wave fixes the app.

## Graphical proof (real window, this VM)

Earlier waves could not render: no `libxkbcommon-x11.so.0`, no Vulkan
ICD, `herdr-app shot` unimplemented on Linux. This wave installed
herdr-app 0.1.21 / hc 0.1.23 / herdr 0.9.5 into an isolated fake HOME
(install scripts inspected first, sha256 identical to
`herdr-wave2.md`), plus `libxkbcommon-x11-0`, `mesa-vulkan-drivers`
(lavapipe), `x11-utils`, then ran the real GPUI window under Xvfb with
`LIBGL_ALWAYS_SOFTWARE=1 VK_ICD_FILENAMES=.../lvp_icd.json
WGPU_BACKEND=vulkan`. Screenshots are ffmpeg x11grab of the X root —
real pixels, in `docs/terminal/images/native-*.png` (1920×1200 all 8
views + dropdown + Dracula, 1920×1080, 1366×768). Views were switched
by real XTest clicks on the Workspace dropdown; the welcome overlay was
dismissed by clicking its X (`overlay.close` does not close it).
`herdr-app status` stayed `"layout":"locus","errors":[]`.

Verified by clicking, not just rendering: dropdown opens with the
active view checked, item click switches the center stack and the
topbar/statusbar labels follow, Settings → Dracula re-themes every mod
and the host terminal (pink cursor) and writes `~/.locus/ui.json`
`{"theme":"dracula"}`. Keyboard paths (dropdown ↑/↓/Enter/Esc, sidebar
↑/↓) are implemented from the documented KeyEvent shape and pass
`herdr-app check`, but were not driven with synthetic keys.

Resource, measured: herdr-app RSS ≈131 MB idle after settling
(lavapipe, locus layout; 148–213 MB during interaction), headless
≈53 MB, herdr-core ≈5 MB. That is the host's cost, not LOCUS's: all 11
mods together are ~2,100 lines of JS plus the 470-line shared module;
no Electron, no web UI, no extra daemon. The 30–100 MB supplementary
idle target is not met by the host app itself on this VM — recorded,
not hidden.

## Architecture

- **One shared module, synced copies.** Herdr rejects imports outside a
  mod folder (verified: `../locus-shared/theme.js` → "resolves outside
  the application directory"), so `herdr/app/shared/locus-ui.js` is the
  single source (semantic theme tokens, StateView cache, components,
  approval parsing, view routing) and `scripts/sync-herdr-shared.sh`
  copies it into each mod as `shared.js` with a generated header;
  `--check` fails on drift. Before: ~610 of 1,301 mod lines were copies
  of the same core.
- **11 mods**: topbar (single Workspace dropdown: Terminal/Board/
  Inbox/PR/Issues/Kanban/Summary/Settings), agents sidebar
  (Coordinator, then Sweet/Suro/Alexandra/Dipan; absent = status
  unavailable, never hidden; selected highlight; approval badge from
  the real approval list only), inspector (compact + expanded detail,
  persisted), statusbar, board (filters + add + task actions), kanban
  (flat columns), inbox (approval grant behind an inline confirmation
  showing kind/agent/cwd/command verbatim; `inbox resolve` labelled as
  not-a-grant), summary, and new pr/issues/settings center views.
  Center terminal is Herdr's native `{tab:"active"}` and survives view
  switches; there is still no layout binding to a named Coordinator
  terminal (host limitation).
- **Mutations only via `exec("locus", argv)`**, so CLI gates stay in
  force: task done without a verify verdict is rejected by the CLI and
  the rejection is shown; no `--force-unverified`, `--approve`, or
  `--no-approval-shims` anywhere in the UI. The only `--yes` is the
  second, explicit grant click. State is read from
  `~/.locus/state.json` every 3 s (no overlap; stale results cannot
  overwrite newer cache); pending approvals from `locus approval list`
  (unparsable line = unavailable, never false-empty).
- **Honesty preserved**: missing/null = unavailable (tokens, cost,
  context, elapsed, model — the CLI does not write them), STALE >120 s,
  GitHub snapshot labelled with fetched_at/last-known, status labels
  are the CLI's own (`assigned` is not dressed up as waiting; `idle`
  shows as dormant, matching `locus agents`).

## Themes

Tokyo Night default, Dracula alternative, semantic tokens centralized
in the shared module, selectable in Settings, persisted in
`~/.locus/ui.json` (CAS write; the CLI never touches that file — UI
prefs must not go in config.toml, which rename rewrites). Host theme
files `herdr/app/themes/locus-{tokyo-night,dracula}.json` make the
terminal match; the layout defaults to Tokyo Night and a persisted
choice is re-applied to the host on start. `scripts/install.sh` now
copies themes too (copy-if-absent, like mods/layout).

Contrast was computed (WCAG relative luminance), not eyeballed. All
text tokens ≥4.5:1 on bg/panel/selection except `dim`, which is
disabled-only: the mandated Tokyo muted `#565F89` is 2.35:1 on surface,
so it is kept as `dim` and small muted text uses lightened `#8D96C1`
(5.04:1). Dracula's mandated surface `#44475A` is its selection color;
panel is the derived `#363848` or the text hierarchy collapses
(muted 3.64:1, failed 2.91:1 on `#44475A`). Dracula danger/accent text
use lightened variants on panel/selection. No gradients, no big cards.

## Iteration

Screenshot-driven, three rounds: (1) all views rendered, welcome
overlay blocking, Sweet truncated by two badges, dead view label when
switched externally; (2) welcome dismissed by click, live terminal,
dropdown + Dracula proven by click, Visual QA + independent review
over the screenshots and diff; (3) fixes — approval-list parsing
(spaced cwd, false-empty), refresh overlap, theme re-apply, honest
status labels, Kanban top-alignment, Board input affordance, banner
dedupe — then re-capture at 1920×1200/1920×1080/1366×768, all 11 mods
`herdr-app check` rc=0 on copies, sync `--check` clean.

## Remaining / not proven

- Keyboard-only operation, focus feel, resize drag, IME, and real
  GPU/Wayland/macOS/Windows behaviour need the user's laptop
  (`docs/LAPTOP-VALIDATION.md`); Xvfb+lavapipe proves rendering and
  clicks, not feel.
- PR/Issues list rendering with a populated snapshot is check/harness
  tested; the gallery shows the honest unavailable state because the
  sandbox has no `gh` auth. No fake snapshot was seeded for photos.
- `currentView` comes from shared state set by the dropdown; switching
  the stack outside the UI (command API) can desync the label.
- Shared theme state can outlive a manually deleted `ui.json` in the
  same profile; Settings is the supported way to change it.
- Install is copy-if-absent: an existing install will not receive the
  new mods/layout/themes on re-run — copy by hand or remove the old
  `locus-*` assets first (see `herdr/README.md`).
- Mods still hardcode `~/.locus/state.json` (custom `LOCUS_HOME` shows
  unavailable) while `exec locus` honours `LOCUS_HOME`.
