# Packaging and releases

> **Status: built, not yet run.** The workflows and scripts described
> here exist in the repo (`.github/workflows/`, `scripts/`), but no
> workflow has run on GitHub yet and no release has been published.
> Everything below is the intended process; the first real CI run and
> the first tagged release are what verify it. LOCUS is early
> development — see [`LIMITATIONS.md`](LIMITATIONS.md).

Repository: <https://github.com/daffa-aditya-p/locus> (public,
default branch `main`). The binary is `locus` (`locus.exe` on
Windows), built from `crates/locus-cli` in a Rust workspace
(core/memory/engine/cli) with `rusqlite` bundled, so there is no
system SQLite dependency to install.

## CI (`.github/workflows/ci.yml`)

- Triggers: push to `main`, and pull requests targeting `main`.
- Matrix: `ubuntu-latest`, `windows-latest`, `macos-latest` —
  standard GitHub-hosted runners only, no paid/larger runners.
  `fail-fast: false`, so every OS reports even if one fails.
- Steps per OS: `cargo test --workspace -j2`, then
  `cargo build --release -p locus-cli`, then the binary size in
  bytes is printed to the log and the job summary. Size is
  **reported, not gated** — no threshold is claimed until real
  numbers exist.
- Cargo registry + `target/` are cached with `actions/cache@v4`,
  keyed on the OS and the `Cargo.lock` hash.
- Permissions: `contents: read`. CI never writes to the repo,
  publishes anything, or uses secrets.
- Timeout: 30 minutes per job. Superseded runs on the same ref are
  cancelled.
- Pinning: actions are pinned to major-version tags
  (`actions/checkout@v4`, `actions/cache@v4`).
  `dtolnay/rust-toolchain@stable` is a moving branch that selects
  current stable Rust — intentional, so stable breakage is seen
  early, but it means CI is not bit-reproducible over time. The
  workspace floor `rust-version = "1.89"` (MSRV) is **not** tested
  by CI yet; only current stable is.

## Release (`.github/workflows/release.yml`)

- Trigger: pushing a tag matching `v*` (see Versioning below).
- Build matrix (standard runners only, 45-minute timeout):

  | Archive | Runner | Rust target |
  |---|---|---|
  | `locus-<tag>-linux-x86_64.tar.gz` | `ubuntu-latest` | `x86_64-unknown-linux-gnu` |
  | `locus-<tag>-windows-x86_64.zip` | `windows-latest` | `x86_64-pc-windows-msvc` |
  | `locus-<tag>-macos-arm64.tar.gz` | `macos-latest` | `aarch64-apple-darwin` |
  | `locus-<tag>-macos-x86_64.tar.gz` | `macos-latest` | `x86_64-apple-darwin` (cross-compile; Intel runners are being retired) |

  No linux-arm64 archive is published; build from source there.
  The macOS x86_64 binary is cross-compiled on an Apple Silicon
  runner, so it is compile/link-verified only — host tests run on
  the runner's own architecture, and no run claim is made for the
  cross binary until someone executes it on Intel hardware.
- Each build job runs `cargo test --workspace -j2` before building,
  prints `rustc --version --verbose` (the toolchain record, since
  `@stable` moves), and reports the binary size.
- A separate publish job downloads all four archives, generates
  `SHA256SUMS`, and creates the GitHub Release with
  `softprops/action-gh-release@v2`. Only that job has
  `permissions: contents: write`; everything else is read-only.
  No secrets beyond the built-in `GITHUB_TOKEN`.
- A tag containing `-` (e.g. `v0.1.0-rc.1`) is published as a
  **prerelease**; a plain `vX.Y.Z` tag is a full release.
- Release notes are auto-generated from commits/PRs, with a fixed
  header stating the early-development status, archive contents,
  checksum verification, and unsigned-binary warning.

### What each archive contains

One top-level directory `locus-<tag>-<os>-<arch>/` containing:

```
locus[.exe]                  the binary
README.md
LICENSE                      MIT
config/locus.example.toml    example configuration
profiles/                    agent profile definitions
skills/                      on-demand skills
herdr/                       Herdr layout/mod/TUI assets
```

Plus `SHA256SUMS` as a separate release asset covering all four
archives. Verify before trusting a download:

```sh
# Linux
sha256sum -c SHA256SUMS
# macOS
shasum -a 256 -c SHA256SUMS
# Windows (PowerShell, per file)
Get-FileHash .\locus-<tag>-windows-x86_64.zip -Algorithm SHA256
```

## Versioning

- Semantic versioning, tags prefixed with `v`: `v0.1.0`.
- The workspace version lives in `Cargo.toml`
  (`[workspace.package] version`, currently `0.1.0`). Before tagging,
  bump it to match the tag; nothing in CI currently enforces that
  they agree — check by eye until that gate exists.
- Prereleases: `v0.1.0-rc.1`, `v0.2.0-beta.1`, etc. (any `-` suffix).
- While the major version is `0`, minor bumps may break config/CLI
  surface; that is the honest pre-1.0 contract.

### Cutting a release (maintainer checklist)

1. `main` is green in CI on all three OSes.
2. Bump `[workspace.package] version` in `Cargo.toml` if needed;
   update `Cargo.lock` (`cargo update -w` or a build) and commit.
3. Tag and push:

   ```sh
   git tag v0.1.0        # or v0.1.0-rc.1 for a prerelease
   git push origin v0.1.0
   ```

4. Watch the Release workflow; confirm all four archives +
   `SHA256SUMS` land on the release page.
5. Download at least the archive for your own OS, verify its
   checksum, unpack, and run `locus --help` / `locus doctor`
   before announcing anything. A green workflow is not a verified
   binary.

## Installing

Full prerequisites (Herdr, engines) are in
[`INSTALL.md`](INSTALL.md). Packaging-wise there are two paths:

### From source (default today)

```sh
git clone https://github.com/daffa-aditya-p/locus.git
cd locus
scripts/install.sh            # cargo build --release, install to ~/.local/bin
scripts/install.sh --prefix /some/dir   # binary to /some/dir/bin/locus
scripts/install.sh --dry-run  # print the plan, change nothing
```

`scripts/install.sh` is POSIX `sh`, needs no sudo, and:

- detects OS/arch (Linux, macOS, Windows via Git Bash/MSYS2),
- installs the binary to `<prefix>/bin` (default prefix `~/.local`)
  and warns if that directory is not on `PATH`,
- runs `locus init` to create `~/.locus` (if init fails it says so
  and creates a plain directory as a fallback — no fake success),
- copies `config.example.toml`, `profiles/`, and `skills/` into
  `~/.locus` **only where absent**,
- copies Herdr app assets (layout + `locus-*` mods) into
  `~/.config/herdr-app/` **only where absent**; existing files are
  kept and a `diff -r` hint is printed instead. If
  `~/.config/herdr-app/` does not exist yet (Herdr app never
  started), it prints the manual copy commands rather than
  creating a config home Herdr does not own. On Windows the
  herdr-app config path is unknown, so assets are not copied
  automatically there either — instructions are printed.

Nothing existing under `~/.locus` or `~/.config/herdr-app` is ever
overwritten by the installer. Herdr mods are trusted, unsandboxed
code; review them before use (see `herdr/README.md`).

### From a release archive (once one exists)

```sh
scripts/install.sh --version v0.1.0     # downloads the matching .tar.gz
# or unpack by hand:
tar -xzf locus-v0.1.0-linux-x86_64.tar.gz
./locus-v0.1.0-linux-x86_64/locus --help
```

Windows releases are `.zip`; unzip by hand and put `locus.exe`
somewhere on `PATH` (the install script says this rather than
pretending to handle it). Verify `SHA256SUMS` first, as above.

### Install paths per OS

| | Linux | macOS | Windows |
|---|---|---|---|
| Binary (default) | `~/.local/bin/locus` | `~/.local/bin/locus` | wherever you unzip `locus.exe` (add to `PATH` yourself) |
| LOCUS config/state | `~/.locus/` | `~/.locus/` | `~/.locus/` (unverified) |
| Herdr app config | `~/.config/herdr-app/` | `~/.config/herdr-app/` | unknown — check Herdr's own docs/install |
| Herdr core config | `~/.config/herdr-core/config.toml` | same | `%APPDATA%\herdr-core\config.toml` |
| Herdr TUI config | `~/.config/herdr/config.toml` | same | `%APPDATA%\herdr\config.toml` |

Herdr paths are from the documentation audit, not from a real
install; see [`INSTALL.md`](INSTALL.md). There are no system
packages (no `.deb`/`.rpm`/MSI/Homebrew formula) and none are
promised.

## Signing status: unsigned

Release binaries are **not code-signed**: no Windows Authenticode
certificate, no Apple Developer ID signing or notarization, no
Linux package signatures. Consequences, honestly:

- Windows SmartScreen may warn ("Windows protected your PC") on
  first run of a downloaded `locus.exe`.
- macOS Gatekeeper may refuse a downloaded binary; the usual
  right-click → Open, or clearing the quarantine attribute
  (`xattr -d com.apple.quarantine ./locus`), is the user's call to
  make after verifying the checksum.
- The integrity story is exactly: HTTPS from GitHub + `SHA256SUMS`
  from the same release. That proves the archive matches what the
  workflow uploaded; it does not prove who built it beyond the
  repo/workflow that produced it.

Signing would need paid certificates/accounts and is not planned
until there are users who need it.

## Updating

There is no auto-updater and the binary does not phone home.

- **From source:** `git pull`, then re-run `scripts/install.sh`
  (rebuilds and replaces the binary; `~/.locus` and Herdr assets
  are left untouched where they already exist — use the printed
  `diff -r` hints to adopt new profile/skill/mod versions by hand).
- **From a release:** download the newer archive, verify
  `SHA256SUMS`, replace the binary, and diff the shipped
  `profiles/`/`skills/`/`herdr/` against your installed copies
  before overwriting anything you customised.
- Config/memory under `~/.locus/` is separate from the binary and
  should survive updates; back it up before upgrading anyway.
- Herdr and the engine CLIs update through their own paths; after
  updating them, run `locus doctor` to re-probe capabilities
  (herdr-core's API is preview 0.x — expect change).

## Measuring size / startup / memory

`scripts/measure.sh [path-to-binary]` prints raw numbers with their
method: binary size (`wc -c`), `locus --help` startup time
(hyperfine if present, else a python3 loop reporting median/min/max
over 20 runs, else a single shell `time` run labelled as such), and
on Linux the RSS of `locus status` sampled from `/proc`. If
`locus status` exits before it can be sampled, the script says so
and claims no idle number; idle CPU is not measured by it at all.

The lightweight targets — idle supplementary RAM roughly
30–100 MB and idle CPU under 1% on top of Herdr — are **targets,
not measurements**. CI reports binary size per OS; RAM/CPU figures
only become claims when `measure.sh` (or an equivalent, with method
stated) has been run on real hardware and recorded, e.g. via
[`LAPTOP-VALIDATION.md`](LAPTOP-VALIDATION.md).
