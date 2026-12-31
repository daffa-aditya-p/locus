# Codex wave 2 — real `codex exec --json` probe + event parsing

Date: 2026-12-31 (Asia/Jakarta). Binary: `/opt/hatch-image/bin/codex`,
`codex-cli 0.164.0-alpha.9`. No login attempted, no credential files
read, nothing committed/pushed by this task. All runs in a fresh
`/tmp/locus-codex-wave2` git repo, read-only sandbox, bounded by
`timeout 60`.

## Commands run and exact results

### Auth state (safe check)

`codex login --help` (exit 0) shows a `status` subcommand
("Show login status"), so:

```
$ timeout 15 codex login status
Not logged in        # stderr
exit: 1
```

**Not authenticated in this environment.** That is the blocker for a
completed-turn capture; no login was attempted.

### `codex exec --help` (exit 0, relevant lines)

```
--json
    Print events to stdout as JSONL
-s, --sandbox <SANDBOX_MODE>  [possible values: read-only, workspace-write, danger-full-access]
--ephemeral
    Run without persisting session files to disk
[PROMPT] ... If stdin is piped and a prompt is also provided, stdin
    is appended as a `<stdin>` block
```

### Attempt 1 — stdin left open: hangs before any event

```
$ cd /tmp/locus-codex-wave2 && git init -q
$ timeout 60 codex exec --json -s read-only --ephemeral "Reply with exactly: ok" >stdout.jsonl 2>stderr.txt
exit: 124            # killed by timeout
stdout: (empty)
stderr: Reading additional input from stdin...
```

Finding: even with a prompt argument, `codex exec` reads stdin to EOF
before starting (per the `--help` note above). A caller that spawns it
with an open/pipe stdin and never closes it hangs with zero events.
LOCUS already nulls stdin in `process::spawn_command_spec`
(`Stdio::null()`), which is the correct posture — keep it, and never
wire a live pipe to a headless engine's stdin unless feeding a prompt.

### Attempt 2 — stdin closed: real JSONL, then reconnect loop

```
$ timeout 60 codex exec --json -s read-only --ephemeral "Reply with exactly: ok" </dev/null >stdout2.jsonl 2>stderr2.txt
exit: 124            # killed by timeout; still reconnecting
stderr: Reading additional input from stdin...
stdout:
{"type":"thread.started","thread_id":"<redacted>"}
{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Code Mode is unavailable because failed to spawn code-mode host /opt/hatch-image/bin/codex-code-mode-host: host executable was not found. Code mode will fail closed; enable `features.code_mode_host` and install `codex-code-mode-host`."}}
{"type":"turn.started"}
{"type":"error","message":"Reconnecting... 2/5 (request timed out)"}
```

Notes on what actually happened, despite "Not logged in":

- It did **not** fail fast with an auth error. It started a thread,
  emitted a non-fatal `error` item (missing `codex-code-mode-host`
  helper binary in this image — an environment defect, not LOCUS),
  started the turn, then sat in a reconnect loop
  (`Reconnecting... 2/5 (request timed out)`) until the 60 s timeout
  killed it. Whether it would eventually give up (5/5) and with what
  exit code is **unknown** — not observed within the bound.
- No files were written in the /tmp repo besides the capture files
  and `.git` (read-only sandbox held; `--ephemeral` used).
- The `thread_id` value is redacted above and in the fixture; the
  rest is verbatim.

## Verified vs unverified schema

VERIFIED by the real run above (0.164.0-alpha.9):

| Event | Fields observed |
|---|---|
| `thread.started` | `thread_id` (string) |
| `item.completed` | `item{id, type:"error", message}` |
| `turn.started` | (no other fields) |
| `error` | `message` (string) |

Also verified: stdin-to-EOF behaviour, `Reading additional input from
stdin...` on stderr even with stdin closed, no-fast-auth-failure,
reconnect `error` events, exit 124 under `timeout 60` (timeout's code,
not codex's).

UNVERIFIED (documented only — no authenticated run possible here):

- `item.completed` with `item{type:"agent_message", text}` and the
  optional `item.phase` (`commentary` / `partial_answer` /
  `final_answer`).
- `turn.completed` with
  `usage{input_tokens, cached_input_tokens, cache_write_input_tokens,
  output_tokens, reasoning_output_tokens}`. Field names from OpenAI's
  non-interactive-mode documentation sample stream (see
  `engine-clis-audit.md` §2) plus secondary schema references;
  `cache_write_input_tokens` may be absent on some versions.
- `turn.failed` payload shape (audit documents the event name only;
  parser accepts `error:{message}`, `error:"…"`, or `message`).
- Usage semantics: per-turn delta vs thread running total. At least
  one secondary source reports a running total (notably across
  `exec resume`), so the parser keeps the **last** `turn.completed`
  usage verbatim and never sums. Do not present it as per-turn cost
  until confirmed on an authenticated, pinned version.
- Exit codes for auth failure / turn failure / success: none observed
  (both attempts ended by timeout). Still UNKNOWN, as in the audit.

## Implementation (`crates/locus-engine`)

- `src/codex_events.rs` — `parse_codex_jsonl(&str) -> CodexRunSummary`
  and `summarize_codex_output(&ProcessOutput)` (wiring for a finished
  headless run). Zero new crates (workspace has no serde; hand-rolled
  depth-capped JSON reader, consistent with `mcp.rs`/`locus-cli`).
  - Extracts `thread_id`, final agent message (last `agent_message`,
    preferring `phase:"final_answer"`), last `turn.completed` usage
    (`input/cached/cache-write/output/reasoning`, each `Option<u64>`),
    error messages (top-level `error`, `error` items, `turn.failed`),
    `turn_failed`, and `events_seen` / `unknown_events` /
    `malformed_lines` counters.
  - Tolerant: unknown event/item types ignored+counted, malformed
    lines skipped+counted, blank lines skipped, no panics (incl.
    deeply nested input), non-integer token counts → `None`.
  - No fake metrics: absent usage fields stay `None`, never 0.
- Exported from `lib.rs`: `parse_codex_jsonl`,
  `summarize_codex_output`, `CodexRunSummary`, `CodexUsage`.
  No existing run path was rewired beyond this additive API (there is
  no existing engine-result type to attach to; `ProcessOutput` stays
  the raw capture and callers opt into summarising).
- Fixtures: `tests/fixtures/codex-observed-0.164.0-alpha.9.jsonl`
  (real capture, thread_id redacted) and
  `tests/fixtures/codex-synthetic-from-docs.jsonl` (documentation
  sample, labelled synthetic — not a capture), exercised by
  `tests/codex_events.rs` plus unit tests in the module.

## Blockers / next verification step

1. **Auth**: environment is not logged in and login is out of scope.
   An authenticated `codex exec --json -s read-only --ephemeral
   "Reply with exactly: ok" </dev/null` on a pinned version is needed
   to verify `agent_message`, `turn.completed.usage` (fields +
   cumulative semantics, incl. across `exec resume`), and success /
   failure exit codes. Until then those paths are documented-schema
   only and labelled UNVERIFIED in code and fixtures.
2. **Missing helper**: `/opt/hatch-image/bin/codex-code-mode-host` is
   absent in this image, producing the non-fatal Code Mode error item
   on every run here. Environment issue, not a LOCUS defect; the
   parser surfaces it via `errors` rather than hiding it.
3. **Reconnect behaviour**: unauthenticated/unreachable runs retry
   instead of failing fast — LOCUS must keep imposing its own process
   timeout (already does) and treat `error` reconnect events as
   progress noise, not terminal failure, until `turn.failed`/exit.
