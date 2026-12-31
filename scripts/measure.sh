#!/bin/sh
# LOCUS measurement script (POSIX sh).
#
# Measures, and only measures, the short-lived `locus` CLI process:
#   1. binary size (bytes on disk),
#   2. wall time of `version`, `status`, and `doctor` (median of 20
#      runs each; doctor also probes engine CLIs on PATH, so its time
#      includes waiting on those probes — that is labelled, not hidden),
#   3. peak RSS and CPU time of the locus process itself per command
#      (python3 os.wait4 rusage: ru_maxrss of the locus process,
#      including the largest descendant it waited for — so `doctor`
#      RSS can reflect an engine probe child, while `version` and
#      `status` spawn nothing and are clean CLI numbers).
#
# It does NOT claim the lightweight targets are met, and none of these
# numbers is "app RSS": the CLI is short-lived, Herdr and engine
# processes are separate and are not measured here. Targets for
# context: idle supplementary RAM roughly 30-100 MB and idle CPU
# under 1% for LOCUS on top of Herdr. Record raw output with
# OS/arch/commit when reporting (see docs/LAPTOP-VALIDATION.md).
#
# All commands run against an isolated temporary LOCUS_HOME (created
# and removed by this script), never the user's real ~/.locus:
# `status`/`doctor` open memory.db, which can create -wal/-shm
# sidecars, and measuring must not touch real state.
#
# Usage: scripts/measure.sh [path-to-locus-binary]
# Default search: target/release/locus, target/debug/locus,
# ./locus, then `locus` on PATH (relative to the repo root / cwd).

set -eu

usage() {
    cat <<'EOF'
Usage: scripts/measure.sh [path-to-locus-binary]

Measures binary size and, in an isolated temporary LOCUS_HOME, the
wall time (median of 20), peak RSS, and CPU time of the locus CLI
process for `version`, `status`, and `doctor`. Prints method and raw
numbers; makes no claim that any target is met. Herdr/engine
processes are not measured.

Without an argument, searches target/release/locus,
target/debug/locus, ./locus, then PATH.
EOF
}

case "${1:-}" in
    -h|--help)
        usage
        exit 0
        ;;
esac

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH='' cd -- "${SCRIPT_DIR}/.." && pwd)"

BIN=""
if [ $# -ge 1 ]; then
    BIN="$1"
else
    for cand in \
        "${REPO_ROOT}/target/release/locus" \
        "${REPO_ROOT}/target/release/locus.exe" \
        "${REPO_ROOT}/target/debug/locus" \
        "${REPO_ROOT}/target/debug/locus.exe" \
        "./locus" \
        "./locus.exe"
    do
        if [ -f "$cand" ] && [ -x "$cand" ]; then
            BIN="$cand"
            break
        fi
    done
    if [ -z "$BIN" ] && command -v locus >/dev/null 2>&1; then
        BIN="$(command -v locus)"
    fi
fi

if [ -z "$BIN" ] || [ ! -f "$BIN" ]; then
    printf 'measure.sh: error: no locus binary found%s\n' \
        "${1:+ at '$1'}" >&2
    printf 'Build one first:\n  cargo build --release -p locus-cli\nthen re-run:\n  scripts/measure.sh target/release/locus\n' >&2
    exit 1
fi
[ -x "$BIN" ] || {
    printf 'measure.sh: error: %s exists but is not executable\n' "$BIN" >&2
    exit 1
}
# Absolute path: the measurement subshells must not depend on cwd.
case "$BIN" in
    /*) ;;
    *) BIN="$(pwd)/$BIN" ;;
esac

printf 'binary: %s\n' "$BIN"
printf 'host:   %s %s\n' "$(uname -s)" "$(uname -m)"
printf 'date:   %s\n' "$(date '+%Y-%m-%dT%H:%M:%S%z' 2>/dev/null || date)"

# --- 1. binary size -----------------------------------------------------

BYTES="$(wc -c < "$BIN" | tr -d ' ')"
printf '\n[1] binary size (method: wc -c, single file)\n'
printf '    %s bytes\n' "$BYTES"
ls -lh "$BIN" | sed 's/^/    /'

# --- isolated home --------------------------------------------------------

TMP_HOME="$(mktemp -d "${TMPDIR:-/tmp}/locus-measure.XXXXXX")"
trap 'rm -rf "$TMP_HOME"' EXIT INT TERM
mkdir -p "$TMP_HOME/user"
LOCUS_HOME="$TMP_HOME/home"
HOME="$TMP_HOME/user"
export LOCUS_HOME HOME
printf '\nisolated LOCUS_HOME: %s (temporary, removed on exit)\n' "$LOCUS_HOME"
if ! "$BIN" init >/dev/null 2>&1; then
    printf 'measure.sh: warning: `locus init` failed in the isolated home;\n' >&2
    printf 'status/doctor numbers below may reflect an uninitialized home\n' >&2
fi

# --- 2. wall time + peak RSS + CPU ---------------------------------------

printf '\n[2] CLI wall time / peak RSS / CPU per command\n'
printf '    scope: the locus process only. doctor probes engine CLIs on\n'
printf '    PATH (its wall time includes waiting for them, and its RSS\n'
printf '    may reflect the largest probe child). Not app/Herdr RSS.\n'
if command -v python3 >/dev/null 2>&1; then
    printf '    method: python3 fork/exec + os.wait4 rusage, 20 runs each;\n'
    printf '    wall = median, peak RSS = max ru_maxrss, CPU = median\n'
    printf '    (ru_utime+ru_stime). ru_maxrss is KiB on Linux, bytes on macOS.\n'
    BIN="$BIN" python3 - <<'PYEOF'
import os, statistics, sys, time

bin_path = os.environ["BIN"]
# ru_maxrss unit: KiB on Linux, bytes on macOS/BSD.
rss_divisor = 1024.0 if sys.platform.startswith("linux") else 1024.0 * 1024.0

def run_once(args):
    r, w = os.pipe()
    start = time.perf_counter()
    pid = os.fork()
    if pid == 0:
        os.dup2(w, 1)
        os.dup2(w, 2)
        os.close(r)
        os.close(w)
        devnull = os.open(os.devnull, os.O_RDONLY)
        os.dup2(devnull, 0)
        os.execv(bin_path, [bin_path] + args)
    os.close(w)
    while os.read(r, 65536):
        pass
    os.close(r)
    _, status, ru = os.wait4(pid, 0)
    wall_ms = (time.perf_counter() - start) * 1000.0
    return wall_ms, ru.ru_maxrss / rss_divisor, (ru.ru_utime + ru.ru_stime) * 1000.0, os.waitstatus_to_exitcode(status)

for args in (["version"], ["status"], ["doctor"]):
    walls, rsss, cpus, codes = [], [], [], []
    for _ in range(20):
        wall, rss, cpu, code = run_once(args)
        walls.append(wall)
        rsss.append(rss)
        cpus.append(cpu)
        codes.append(code)
    label = "locus " + " ".join(args)
    print(f"    {label}: wall median {statistics.median(walls):.1f} ms "
          f"(min {min(walls):.1f}, max {max(walls):.1f}), "
          f"peak RSS {max(rsss):.1f} MiB, "
          f"CPU median {statistics.median(cpus):.1f} ms, "
          f"exit codes {sorted(set(codes))}")
PYEOF
else
    printf '    method: single shell `time` run per command (no python3) —\n'
    printf '    rough wall time only; no RSS/CPU number claimed\n'
    for cmd in version status doctor; do
        printf '    locus %s:\n' "$cmd"
        # shellcheck disable=SC2039  # `time` is a shell keyword in dash/bash-as-sh
        time "$BIN" "$cmd" >/dev/null
    done
fi

printf '\nidle RSS/CPU: not measured — the CLI is short-lived (no daemon);\n'
printf 'a process this short-lived has no idle state. Herdr and engine\n'
printf 'idle cost must be measured on the target machine, separately.\n'
printf '\ntargets for context only (NOT verified by this run): idle supplementary RAM ~30-100 MB, idle CPU <1%%, on top of Herdr (Herdr not measured here).\n'
