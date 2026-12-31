//! Fixture tests for `codex exec --json` parsing.
//!
//! - `codex-observed-0.164.0-alpha.9.jsonl`: REAL stdout captured
//!   2026-12-31 from codex-cli 0.164.0-alpha.9 in a fresh /tmp git
//!   repo (`codex exec --json -s read-only --ephemeral "Reply with
//!   exactly: ok" </dev/null`, unauthenticated, killed by `timeout 60`,
//!   exit 124). Only the thread_id value was redacted. This is real
//!   integration evidence for those four event shapes — and evidence
//!   that NO usage/final-message event was observed.
//! - `codex-synthetic-from-docs.jsonl`: SYNTHETIC. The sample stream
//!   from OpenAI's non-interactive-mode documentation (see
//!   docs/research/engine-clis-audit.md / codex-wave2.md). It is NOT a
//!   captured run; agent_message/turn.completed parsing stays
//!   UNVERIFIED until an authenticated run confirms it.

use locus_engine::{parse_codex_jsonl, summarize_codex_output, ProcessOutput};

const OBSERVED: &str = include_str!("fixtures/codex-observed-0.164.0-alpha.9.jsonl");
const SYNTHETIC_FROM_DOCS: &str = include_str!("fixtures/codex-synthetic-from-docs.jsonl");

#[test]
fn observed_unauthenticated_stream_parses_honestly() {
    let s = parse_codex_jsonl(OBSERVED);
    assert_eq!(s.thread_id.as_deref(), Some("REDACTED-THREAD-ID"));
    assert_eq!(s.events_seen, 4);
    assert_eq!(s.unknown_events, 0);
    assert_eq!(s.malformed_lines, 0);
    // The run never completed a turn: unknown stays unknown.
    assert_eq!(s.final_message, None);
    assert_eq!(s.usage, None);
    assert!(!s.turn_failed);
    assert_eq!(s.errors.len(), 2);
    assert!(s.errors[0].starts_with("Code Mode is unavailable"));
    assert_eq!(s.errors[1], "Reconnecting... 2/5 (request timed out)");
}

#[test]
fn synthetic_from_docs_stream_extracts_message_and_usage() {
    let s = parse_codex_jsonl(SYNTHETIC_FROM_DOCS);
    assert_eq!(
        s.thread_id.as_deref(),
        Some("0199a213-81c0-7800-8aa1-bbab2a035a53")
    );
    assert_eq!(
        s.final_message.as_deref(),
        Some("Repo contains docs, sdk, and examples directories.")
    );
    let usage = s.usage.expect("documented usage object");
    assert_eq!(usage.input_tokens, Some(24763));
    assert_eq!(usage.cached_input_tokens, Some(24448));
    assert_eq!(usage.cache_write_input_tokens, None); // absent in docs sample
    assert_eq!(usage.output_tokens, Some(122));
    assert_eq!(usage.reasoning_output_tokens, Some(0));
    assert_eq!(s.events_seen, 5);
    assert_eq!(s.malformed_lines, 0);
    assert!(s.errors.is_empty());
}

#[test]
fn summarize_codex_output_reads_process_stdout() {
    let output = ProcessOutput {
        pid: 0,
        status_code: Some(124),
        stdout: OBSERVED.as_bytes().to_vec(),
        stderr: b"Reading additional input from stdin...\n".to_vec(),
        stdout_truncated: false,
        stderr_truncated: false,
        timed_out: true,
        cancelled: false,
        output_incomplete: false,
        stdin_failed: false,
    };
    let s = summarize_codex_output(&output);
    assert_eq!(s.events_seen, 4);
    assert_eq!(s.usage, None);
}
