#!/bin/sh
# LOCUS measurement script (POSIX sh).
#
# Measures, and only measures:
#   1. binary size (bytes on disk),
#   2. startup time of `locus --help` (hyperfine if present, else a
#      python3 timing loop, else a single shell `time` run),
#   3. RSS of a `locus status` process sampled from /proc (Linux
#      only), for as long as that process actually lives.
#
# It does NOT claim the lightweight targets are met. Targets for
# context: idle supplementary RAM roughly 30-100 MB and idle CPU
# under 1% for LOCUS on top of Herdr. Herdr itself is not measured
# here, and a short-lived `locus status` is not an idle daemon:
# if it exits before sampling, this script says so instead of
# inventing an idle number. Record raw output with OS/arch/commit
# when reporting (see docs/LAPTOP-VALIDATION.md).
#
# Usage: scripts/measure.sh [path-to-locus-binary]
# Default search: target/release/locus, target/debug/locus,
# ./locus, then `locus` on PATH (relative to the repo root / cwd).

set -eu

usage() {
    cat <<'EOF'
Usage: scripts/measure.sh [path-to-locus-binary]

Measures binary size, `locus --help` startup time, and (Linux)
RSS of `locus status` sampled from /proc. Prints method and raw
numbers; makes no claim that any target is met.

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

if [ $# -gt 1 ]; then
    printf 'measure.sh: error: expected at most one binary path, got %s arguments\n' "$#" >&2
    usage >&2
    exit 2
fi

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

printf 'binary: %s\n' "$BIN"
printf 'host:   %s %s\n' "$(uname -s)" "$(uname -m)"
printf 'date:   %s\n' "$(date '+%Y-%m-%dT%H:%M:%S%z' 2>/dev/null || date)"

# --- 1. binary size -----------------------------------------------------

BYTES="$(wc -c < "$BIN" | tr -d ' ')"
printf '\n[1] binary size (method: wc -c, single file)\n'
printf '    %s bytes\n' "$BYTES"
ls -lh "$BIN" | sed 's/^/    /'

# --- 2. startup time ------------------------------------------------------

printf '\n[2] startup time: locus --help\n'
if command -v hyperfine >/dev/null 2>&1; then
    printf '    method: hyperfine (warmup 3, default run count); summary below is hyperfine median/mean\n'
    # --help must exit promptly; if it does not, hyperfine will show it.
    hyperfine --warmup 3 --shell=none "$BIN" --help || {
        printf '    hyperfine run failed (nonzero exit from locus --help?); no startup number claimed\n'
    }
elif command -v python3 >/dev/null 2>&1; then
    printf '    method: python3 subprocess loop, 20 runs, wall clock per run\n'
    BIN="$BIN" python3 - <<'PYEOF'
import os, statistics, subprocess, sys, time

bin_path = os.environ["BIN"]
times_ms = []
for _ in range(20):
    start = time.perf_counter()
    proc = subprocess.run(
        [bin_path, "--help"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    times_ms.append((time.perf_counter() - start) * 1000.0)
    if proc.returncode != 0:
        print(f"    warning: locus --help exited {proc.returncode}")
        break
print("    runs (ms): " + " ".join(f"{t:.1f}" for t in times_ms))
if times_ms:
    print(f"    median: {statistics.median(times_ms):.1f} ms over {len(times_ms)} runs")
    print(f"    min:    {min(times_ms):.1f} ms")
    print(f"    max:    {max(times_ms):.1f} ms")
PYEOF
else
    printf '    method: single shell `time` run (no hyperfine, no python3) — single-run, treat as rough\n'
    # shellcheck disable=SC2039  # `time` is a shell keyword in dash/bash-as-sh
    time "$BIN" --help >/dev/null
fi

# --- 3. RSS of `locus status` ---------------------------------------------

printf '\n[3] RSS: locus status\n'
if [ ! -d /proc ]; then
    printf '    method: /proc sampling — not available on this OS (%s)\n' "$(uname -s)"
    printf '    no RSS number claimed; measure with Activity Monitor / Task Manager and record the method\n'
else
    printf '    method: sample VmRSS from /proc/<pid>/status every 0.2s, up to 5s, while the process lives\n'
    "$BIN" status >/dev/null 2>&1 &
    PID=$!
    SAMPLES=""
    COUNT=0
    ITER=0
    # 25 * 0.2s = 5s cap; a healthy short-lived status exits sooner.
    # ITER caps the loop even if no RSS sample is ever readable (e.g. a
    # zombie child whose /proc entry has no VmRSS and still answers
    # kill -0) — counting only samples could spin forever.
    while [ "$ITER" -lt 25 ]; do
        ITER=$((ITER + 1))
        if [ ! -r "/proc/${PID}/status" ]; then
            break
        fi
        RSS_KB="$(awk '/^VmRSS:/ {print $2}' "/proc/${PID}/status" 2>/dev/null || true)"
        if [ -n "${RSS_KB:-}" ]; then
            SAMPLES="${SAMPLES} ${RSS_KB}"
            COUNT=$((COUNT + 1))
        fi
        # Still running?
        kill -0 "$PID" 2>/dev/null || break
        sleep 0.2 2>/dev/null || sleep 1
    done
    if kill -0 "$PID" 2>/dev/null; then
        printf '    note: locus status was still running after ~5s; terminating it (this looks like a long-lived/idle process)\n'
        kill "$PID" 2>/dev/null || true
    fi
    wait "$PID" 2>/dev/null || STATUS_RC=$?
    printf '    locus status exit code: %s\n' "${STATUS_RC:-0}"
    if [ "$COUNT" -eq 0 ]; then
        printf '    samples: 0 — process exited before any RSS sample could be read\n'
        printf '    no idle-RSS number claimed: a process this short-lived has no measurable idle state via /proc polling\n'
    else
        printf '    samples (VmRSS, kB):%s\n' "$SAMPLES"
        # Median + max of the raw samples, computed from the samples only.
        printf '%s\n' "$SAMPLES" | tr ' ' '\n' | grep -E '^[0-9]+$' | sort -n | awk '
            { v[NR] = $1 }
            END {
                if (NR == 0) exit
                mid = (NR % 2) ? v[(NR + 1) / 2] : (v[NR / 2] + v[NR / 2 + 1]) / 2
                printf "    median VmRSS: %s kB over %d sample(s)\n", mid, NR
                printf "    max VmRSS:    %s kB\n", v[NR]
                if (NR == 1) print "    (single sample — not an idle measurement)"
            }'
    fi
    printf '    idle CPU %%: not measured by this script (needs a long-lived idle process + a sampling window; do not infer it from the above)\n'
fi

printf '\ntargets for context only (NOT verified by this run): idle supplementary RAM ~30-100 MB, idle CPU <1%%, on top of Herdr (Herdr not measured here).\n'
