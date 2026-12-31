#!/bin/sh
# LOCUS installer (POSIX sh).
#
# Default: build from source and install to ~/.local/bin/locus.
# That is the default because no published release is assumed to
# exist yet; pass --version vX.Y.Z (or --release-url URL) once a
# GitHub release actually exists to download a prebuilt archive.
#
# What it does, in order:
#   1. detects OS/arch,
#   2. builds (cargo) or downloads the `locus` binary,
#   3. installs it under <prefix>/bin (default prefix: ~/.local),
#   4. runs `locus init` to create ~/.locus (falls back to mkdir
#      with a warning if init fails — it does not fake success),
#   5. copies the config example, profiles/, and skills/ into
#      ~/.locus ONLY where absent (never overwrites),
#   6. copies Herdr app assets (layout + mods) into
#      ~/.config/herdr-app ONLY where absent (never overwrites);
#      existing files get a diff hint instead.
#
# Windows: run under Git Bash / MSYS2, or just unzip the release
# archive by hand (see docs/PACKAGING.md). The Herdr app config
# path on Windows is unknown, so step 6 is skipped there with
# printed instructions instead of a guess.
#
# Binaries are unsigned. Nothing here needs sudo, and nothing is
# written outside <prefix>, ~/.locus, and ~/.config/herdr-app.

set -eu

PREFIX="${HOME}/.local"
MODE="source"
VERSION=""
RELEASE_URL=""
DRY_RUN=0
REPO="daffa-aditya-p/locus"

usage() {
    cat <<'EOF'
Usage: scripts/install.sh [options]

Options:
  --from-source        Build with cargo and install (default).
  --version vX.Y.Z     Download that GitHub release archive instead
                       of building. Only works once such a release
                       has actually been published.
  --release-url URL    Download this exact .tar.gz archive URL
                       instead of building.
  --prefix DIR         Install prefix; binary goes to DIR/bin.
                       Default: ~/.local  (so ~/.local/bin/locus)
  --dry-run            Print the plan (OS/arch, mode, paths) and exit
                       without building, downloading, or writing.
  -h, --help           Show this help and exit.

Existing files under ~/.locus and ~/.config/herdr-app are never
overwritten; the script prints a diff hint for those instead.
EOF
}

die() {
    printf 'install.sh: error: %s\n' "$1" >&2
    exit 1
}

note() {
    printf '%s\n' "$1"
}

while [ $# -gt 0 ]; do
    case "$1" in
        --from-source)
            MODE="source"
            ;;
        --version)
            [ $# -ge 2 ] || die "--version needs a value, e.g. --version v0.1.0"
            VERSION="$2"
            MODE="release"
            shift
            ;;
        --version=*)
            VERSION="${1#--version=}"
            MODE="release"
            ;;
        --release-url)
            [ $# -ge 2 ] || die "--release-url needs a URL value"
            RELEASE_URL="$2"
            MODE="release"
            shift
            ;;
        --release-url=*)
            RELEASE_URL="${1#--release-url=}"
            MODE="release"
            ;;
        --prefix)
            [ $# -ge 2 ] || die "--prefix needs a directory value"
            PREFIX="$2"
            shift
            ;;
        --prefix=*)
            PREFIX="${1#--prefix=}"
            ;;
        --dry-run)
            DRY_RUN=1
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            printf 'install.sh: error: unknown option: %s\n\n' "$1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done

[ -n "$PREFIX" ] || die "--prefix must not be empty"

# --- detect OS / arch -------------------------------------------------

OS_RAW="$(uname -s)"
ARCH_RAW="$(uname -m)"

case "$OS_RAW" in
    Linux)              OS="linux" ;;
    Darwin)             OS="macos" ;;
    MINGW*|MSYS*|CYGWIN*) OS="windows" ;;
    *) die "unsupported OS '$OS_RAW' (supported: Linux, macOS, Windows via Git Bash). Build manually: cargo build --release -p locus-cli" ;;
esac

case "$ARCH_RAW" in
    x86_64|amd64)   ARCH="x86_64" ;;
    arm64|aarch64)  ARCH="arm64" ;;
    *) die "unsupported architecture '$ARCH_RAW' (supported: x86_64, arm64)" ;;
esac

BIN_NAME="locus"
[ "$OS" = "windows" ] && BIN_NAME="locus.exe"
BIN_DIR="${PREFIX}/bin"
BIN_DEST="${BIN_DIR}/${BIN_NAME}"
LOCUS_HOME="${HOME}/.locus"
HERDR_APP_HOME="${HOME}/.config/herdr-app"

# Release asset naming must match .github/workflows/release.yml.
ASSET="${OS}-${ARCH}"
if [ "$OS" = "linux" ] && [ "$ARCH" = "arm64" ]; then
    # No linux-arm64 archive is published; say so instead of 404ing.
    [ "$MODE" = "release" ] && die "no prebuilt linux-arm64 archive is published; use --from-source"
fi

# Where the source/assets live: repo checkout (script in scripts/)
# or an extracted release archive (assets next to the binary).
SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
if [ -f "${SCRIPT_DIR}/../Cargo.toml" ]; then
    SRC_ROOT="$(CDPATH= cd -- "${SCRIPT_DIR}/.." && pwd)"
elif [ -f "${SCRIPT_DIR}/../config/locus.example.toml" ]; then
    SRC_ROOT="$(CDPATH= cd -- "${SCRIPT_DIR}/.." && pwd)"
else
    SRC_ROOT=""
fi

if [ "$DRY_RUN" -eq 1 ]; then
    note "dry run — nothing will be built, downloaded, or written"
    note "  os/arch:       ${OS}/${ARCH} (uname: ${OS_RAW}/${ARCH_RAW})"
    note "  mode:          ${MODE}"
    [ -n "$VERSION" ] && note "  version:       ${VERSION}"
    [ -n "$RELEASE_URL" ] && note "  release-url:   ${RELEASE_URL}"
    note "  binary dest:   ${BIN_DEST}"
    note "  locus home:    ${LOCUS_HOME} (via 'locus init')"
    if [ "$OS" = "windows" ]; then
        note "  herdr assets:  skipped (Windows herdr-app config path unknown; instructions printed)"
    else
        note "  herdr assets:  ${HERDR_APP_HOME} (copy only where absent, never overwrite)"
    fi
    note "  source root:   ${SRC_ROOT:-<not found; --from-source would fail>}"
    exit 0
fi

# --- obtain the binary ------------------------------------------------

TMP_DIR=""
cleanup() {
    if [ -n "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
    return 0
}
trap cleanup EXIT INT TERM

BIN_SRC=""

if [ "$MODE" = "source" ]; then
    [ -n "$SRC_ROOT" ] || die "cannot find the LOCUS source tree next to this script; run it from a clone of https://github.com/${REPO} or use --version/--release-url"
    command -v cargo >/dev/null 2>&1 || die "cargo not found on PATH; install Rust (https://rustup.rs) or use --version once a release exists"
    note "building locus from source in ${SRC_ROOT} (cargo build --release -p locus-cli)..."
    ( cd "$SRC_ROOT" && cargo build --release -p locus-cli )
    BIN_SRC="${SRC_ROOT}/target/release/${BIN_NAME}"
    [ -f "$BIN_SRC" ] || die "build finished but ${BIN_SRC} does not exist; not installing anything"
else
    if [ -z "$RELEASE_URL" ]; then
        [ -n "$VERSION" ] || die "internal: release mode without --version or --release-url"
        case "$VERSION" in
            v*) ;;
            *) die "--version must look like v0.1.0 (got '${VERSION}')" ;;
        esac
        if [ "$OS" = "windows" ]; then
            die "Windows releases are .zip archives; download locus-${VERSION}-${ASSET}.zip from https://github.com/${REPO}/releases and unzip it by hand (see docs/PACKAGING.md)"
        fi
        RELEASE_URL="https://github.com/${REPO}/releases/download/${VERSION}/locus-${VERSION}-${ASSET}.tar.gz"
    fi
    command -v tar >/dev/null 2>&1 || die "tar not found on PATH; cannot unpack a release archive"
    TMP_DIR="$(mktemp -d)"
    ARCHIVE="${TMP_DIR}/locus.tar.gz"
    note "downloading ${RELEASE_URL} ..."
    if command -v curl >/dev/null 2>&1; then
        curl -fL --proto '=https' -o "$ARCHIVE" "$RELEASE_URL" \
            || die "download failed (does that release exist yet?): ${RELEASE_URL}"
    elif command -v wget >/dev/null 2>&1; then
        wget -O "$ARCHIVE" "$RELEASE_URL" \
            || die "download failed (does that release exist yet?): ${RELEASE_URL}"
    else
        die "neither curl nor wget found on PATH; download ${RELEASE_URL} manually"
    fi
    note "note: verify the archive against SHA256SUMS from the same release before trusting it."
    tar -xzf "$ARCHIVE" -C "$TMP_DIR" || die "could not unpack ${ARCHIVE} (expected a .tar.gz release archive)"
    # Archive contains one top directory locus-<tag>-<asset>/.
    BIN_SRC="$(find "$TMP_DIR" -maxdepth 2 -name "$BIN_NAME" -type f | head -n 1)"
    [ -n "$BIN_SRC" ] || die "archive did not contain a ${BIN_NAME} binary; not installing anything"
    SRC_ROOT="$(dirname -- "$BIN_SRC")"
fi

# --- install the binary -----------------------------------------------

mkdir -p "$BIN_DIR" || die "cannot create ${BIN_DIR} (check permissions; try --prefix with a writable directory)"
cp "$BIN_SRC" "$BIN_DEST" || die "cannot copy binary to ${BIN_DEST}"
chmod +x "$BIN_DEST" 2>/dev/null || true
note "installed: ${BIN_DEST}"

case ":${PATH}:" in
    *":${BIN_DIR}:"*) ;;
    *) note "warning: ${BIN_DIR} is not on your PATH; add it to your shell profile to run 'locus' directly." ;;
esac

# --- initialise ~/.locus ----------------------------------------------

if "$BIN_DEST" init; then
    note "initialised: ${LOCUS_HOME} (via 'locus init')"
else
    printf 'install.sh: warning: "%s init" failed; creating %s as a plain directory instead. Run locus doctor/init yourself and check the output.\n' "$BIN_DEST" "$LOCUS_HOME" >&2
    mkdir -p "$LOCUS_HOME"
fi

# Copy a file/dir only if the destination is absent; never overwrite.
copy_if_absent() {
    src="$1"
    dest="$2"
    if [ ! -e "$src" ]; then
        note "skip (not present in source): ${src}"
        return 0
    fi
    if [ -e "$dest" ]; then
        note "keep existing (not overwritten): ${dest}"
        note "  to compare with the shipped version: diff -r \"${dest}\" \"${src}\""
        return 0
    fi
    mkdir -p "$(dirname -- "$dest")"
    cp -r "$src" "$dest"
    note "copied: ${dest}"
}

if [ -n "$SRC_ROOT" ]; then
    copy_if_absent "${SRC_ROOT}/config/locus.example.toml" "${LOCUS_HOME}/config.example.toml"
    copy_if_absent "${SRC_ROOT}/profiles" "${LOCUS_HOME}/profiles"
    copy_if_absent "${SRC_ROOT}/skills" "${LOCUS_HOME}/skills"
fi

# --- Herdr app assets ---------------------------------------------------

if [ "$OS" = "windows" ]; then
    note "herdr assets: not copied automatically — the herdr-app config"
    note "  path on Windows is unknown (unverified). Once Herdr app is"
    note "  installed and started once, copy by hand:"
    note "    herdr/app/layouts/locus.json  -> <herdr-app config>/layouts/"
    note "    herdr/app/mods/locus-*        -> <herdr-app config>/mods/"
    note "  See herdr/README.md in the repo/archive."
elif [ -n "$SRC_ROOT" ] && [ -d "${SRC_ROOT}/herdr/app" ]; then
    if [ ! -d "$HERDR_APP_HOME" ]; then
        note "herdr assets: ${HERDR_APP_HOME} does not exist yet."
        note "  Install and start Herdr app once so it creates its config"
        note "  home, then re-run this script (it will not overwrite"
        note "  anything) or copy by hand:"
        note "    cp herdr/app/layouts/locus.json ${HERDR_APP_HOME}/layouts/"
        note "    cp -r herdr/app/mods/locus-* ${HERDR_APP_HOME}/mods/"
    else
        copy_if_absent "${SRC_ROOT}/herdr/app/layouts/locus.json" \
            "${HERDR_APP_HOME}/layouts/locus.json"
        for mod in "${SRC_ROOT}/herdr/app/mods"/locus-*; do
            [ -d "$mod" ] || continue
            copy_if_absent "$mod" "${HERDR_APP_HOME}/mods/$(basename -- "$mod")"
        done
        note "herdr assets are trusted, unsandboxed code — review them"
        note "  before use (see herdr/README.md). Check for *.error files"
        note "  next to the layout/mods after starting Herdr app."
    fi
fi

note ""
note "done. Next: locus doctor   (probes Herdr + engine CLIs, reports gaps)"
note "      then: locus launch"
