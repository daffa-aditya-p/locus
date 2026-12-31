# Installing LOCUS

> **Status: early, unverified.** No step on this page has been run
> end-to-end on a real machine yet. Herdr install commands are copied
> from the official sources cited in
> [`research/herdr-audit.md`](research/herdr-audit.md); they were **not**
> executed during the audit (no Herdr binary existed on the audit VM).
> The `locus` CLI is under construction — command names are intended,
> flags are not final. The goal is a simple install and launch; we are
> not there yet, and this page says so wherever it matters.

## What you need

| Requirement | Why | Notes |
|---|---|---|
| Herdr app + herdr-core (primary stack) | Terminal/workspace runtime, layouts, mods | Or Herdr TUI as the secondary stack. The stacks do **not** share agents/config — pick one. |
| Rust toolchain (to build from source) | LOCUS is a Rust workspace | Workspace declares `rust-version = "1.89"`, edition 2021 (see `Cargo.toml`). A prebuilt binary is a packaging goal, not available yet. |
| At least one engine | Workers need a brain | `agy`, `codex`, or `opencode` CLI, or API access. Each has its own install/auth — LOCUS never handles your engine credentials. |
| Git | Checkpointing worker changes, worktrees | Assumed present; `locus doctor` should verify. |

Platform notes from the Herdr audit (documentation-observed, unverified):

- **Herdr app:** macOS Apple Silicon (Intel = build from source), Linux
  x86_64/arm64 (needs a desktop session + working Vulkan driver), Windows
  x86_64 (Windows 10 1803+).
- **herdr-core:** Linux/macOS x86_64+aarch64, Windows x86_64. On Windows,
  templates/quoted shell commands need `sh` on PATH (e.g. Git for
  Windows).
- **Herdr TUI:** "one binary for macOS, Linux, and Windows"; exact arch
  matrix unknown from the pages fetched.
- **LOCUS itself:** developed on Linux; **Windows is untested** (see
  [`LIMITATIONS.md`](LIMITATIONS.md)).

## 1. Install Herdr

Pick **one** stack. LOCUS's primary target is app + core.

### Primary: Herdr app (+ herdr-core)

The app installer also installs herdr-core if missing.

```sh
# Linux / macOS
curl -fsSL https://releases.herdr.dev/app/install.sh | sh
```

```powershell
# Windows x64 (PowerShell; needs curl + tar)
irm https://releases.herdr.dev/app/install.ps1 | iex
```

macOS Apple Silicon alternatives: DMG download, or
`brew install --cask herdr-app`.

herdr-core alone (headless, no window):

```sh
# Linux / macOS
curl -fsSL https://releases.herdr.dev/core/install.sh | sh
```

```powershell
# Windows (PowerShell)
powershell -c "irm https://releases.herdr.dev/core/install.ps1 | iex"
```

### Secondary: Herdr TUI

```sh
curl -fsSL https://herdr.dev/install.sh | sh
# or: brew install herdr
# or: mise use -g herdr
```

```powershell
# Windows (PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://herdr.dev/install.ps1 | iex"
```

> ⚠️ `curl | sh` / `irm | iex` runs remote code as your user. That is the
> vendors' documented install method, not a LOCUS endorsement of blind
> piping: prefer a package manager where one exists, or download the
> script, read it, then run it. Herdr mods/plugins are likewise
> unsandboxed trusted code — see [`SECURITY.md`](SECURITY.md).

Verify what landed (exact version flags per binary; record the output —
you will need it for [`LAPTOP-VALIDATION.md`](LAPTOP-VALIDATION.md)):

```sh
herdr-app --version   # app stack
hc --version          # herdr-core
herdr --version       # TUI stack
```

Which of these actually exist on your machine decides which stack LOCUS
can drive. If a command is not found, that stack is not installed —
LOCUS must say so, not guess.

## 2. Build LOCUS from source

```sh
git clone https://github.com/daffa-aditya-p/locus.git
cd locus
cargo build --release
```

The binary is `target/release/locus`. Put it on your `PATH` however
you prefer (copy/symlink/`cargo install --path crates/locus-cli`).

**Binary size: TBD — not yet measured.** The release profile strips
symbols and uses thin LTO (see `Cargo.toml`), but no size claim is made
until someone records `ls -lh` / `du` output from a real build. When
measured, record it here with OS/arch and commit.

## 3. Configuration location

LOCUS keeps its own config and state under:

```
~/.locus/
```

Intended contents (exact layout follows the crates — see
`crates/locus-core/` and `crates/locus-memory/`): config, agent profiles
in use, Markdown memory, the SQLite FTS5 index, task/checkpoint state,
and the `state.json` published for Herdr mods. Secrets do **not** belong
in config files — see [`SECURITY.md`](SECURITY.md).

Herdr keeps its own config separately, and the three homes must not be
conflated (from the audit):

| Program | Config home |
|---|---|
| Herdr app | `~/.config/herdr-app/` (JSON + JS; Windows path **unknown**) |
| herdr-core | `~/.config/herdr-core/config.toml` (Windows: `%APPDATA%\herdr-core\config.toml`) |
| Herdr TUI | `~/.config/herdr/config.toml` (Windows: `%APPDATA%\herdr\config.toml`) |

LOCUS ships layout/mod assets in `herdr/` (see path) to be installed into
the app home; how that installation works (copy vs link, clone-don't-edit
rules for shipped mods) is part of integration work and **unverified**
until run against a real app install.

## 4. First run

Command names only — the CLI is being built and flags are not final:

```sh
locus init     # create ~/.locus/, default config + profiles
locus doctor   # probe Herdr stack + engine CLIs, report what is missing
locus agents   # roster; check each agent's engine before launching
locus launch --approve   # start Coordinator (launch always needs explicit --approve)
```

`locus launch` does not open a Herdr workspace; it runs the agent's
engine CLI directly. Every launch needs explicit `--approve`:
without it, locus prints the agent/engine/cwd/sandbox that would
run and spawns nothing. The default roster points at `agy` (fallback
`claude`, which has no LOCUS adapter yet): if you only have e.g.
`codex` installed, edit `engine` for the agents in
`~/.locus/config.toml` first, or launch will report every engine
unavailable. `locus doctor` exits 0 when components are merely
missing — exit 1 means broken config/tasks/inbox/memory DB — so read its output
instead of trusting `$?` alone. `locus init` is idempotent and never
overwrites an existing config/tasks/inbox; running commands before
`init` uses built-in defaults and says so.

What `locus doctor` is intended to check (design target): which Herdr
binaries exist and their versions; which engine CLIs exist
(`agy`/`codex`/`opencode`), their versions, and a capability matrix probed
from `--help` output (headless mode, JSON events, resume, model flag,
sandbox, …) — without auth, without model calls, without mutating state.
If something needed is absent, doctor should name it and stop, not paper
over it.

Engine sign-in is each engine's own flow (e.g. `agy` Google sign-in,
`codex` login). LOCUS must never ask for, store, or proxy those
credentials.

## 5. Updating

- **LOCUS (from source):** `git pull`, then `cargo build --release`
  again, replace the binary. Config/memory under `~/.locus/` is separate
  from the repo and should survive updates; back it up first anyway
  (backup/restore is on the validation checklist — encryption depends on
  `age` availability, see [`SECURITY.md`](SECURITY.md)).
- **Herdr:** use its own update path (e.g. `hc update` for core per the
  audit; app/TUI per their docs). Herdr-core's API is explicitly
  **preview (0.x)** — after updating Herdr, re-run `locus doctor` and
  expect LOCUS to re-probe rather than assume compatibility.
- **Engines:** each CLI updates itself (e.g. `agy update`, rerun the
  codex installer). Flags change fast; LOCUS re-probes capabilities
  keyed by binary path/version, so an engine update should trigger a
  fresh probe, not stale assumptions.

## 6. Uninstall

1. Stop LOCUS and its workers; close the Herdr workspace. Confirm no
   worker/MCP processes remain (zero dormant means this should already
   be true when idle).
2. Remove the `locus` binary from your `PATH` and delete the cloned repo
   if you no longer want the source.
3. Optionally delete `~/.locus/` — **this deletes your memory, profiles,
   and task history.** Back it up first if any of it matters.
4. Remove LOCUS layout/mod assets from the Herdr app home
   (`~/.config/herdr-app/`) if they were installed there.
5. Herdr itself and the engine CLIs are separate programs with their own
   uninstall paths; removing LOCUS does not remove them, and vice versa.

Exact file lists for steps 3–4 depend on what `locus init` actually
created on your machine — check before deleting, and treat this section
as a guide, not a verified manifest, until validation has run.
