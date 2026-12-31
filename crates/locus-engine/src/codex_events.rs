//! Parsing of `codex exec --json` JSONL event streams.
//!
//! Provenance / verification status (2026-12-31, codex-cli
//! 0.164.0-alpha.9, see `docs/research/codex-wave2.md`):
//! - VERIFIED by a real local run (unauthenticated, timed out):
//!   `thread.started` with `thread_id`, `turn.started`,
//!   `item.completed` with `item{id,type:"error",message}`, and
//!   top-level `error` with `message`.
//! - UNVERIFIED locally (no authenticated run was possible):
//!   `item.completed` with `item{type:"agent_message",text[,phase]}` and
//!   `turn.completed` with `usage{input_tokens,cached_input_tokens,
//!   cache_write_input_tokens,output_tokens,reasoning_output_tokens}`.
//!   These shapes come from OpenAI's non-interactive-mode documentation
//!   sample stream (via `docs/research/engine-clis-audit.md`) and are
//!   labelled synthetic-from-docs in the test fixture. Treat the field
//!   names as documented, not observed, until an authenticated run
//!   confirms them on a pinned version.
//!
//! No fake metrics: absent fields stay `None`, never 0. In particular a
//! missing `cache_write_input_tokens` is `None` (unknown), even though
//! upstream may default it to 0 when serialising.
//!
//! Usage semantics are also UNVERIFIED: at least one source reports
//! `turn.completed.usage` as a thread running total rather than a
//! per-turn delta (notably across `exec resume`). This parser therefore
//! keeps the LAST `turn.completed` usage verbatim and never sums
//! multiple `turn.completed` events, which would double-count a
//! cumulative total. Callers must not present it as per-turn cost
//! without confirming semantics on their codex version.
//!
//! Tolerance contract: unknown event/item types are counted and
//! ignored, malformed lines are counted and skipped, blank lines are
//! skipped uncounted, and nothing here panics on arbitrary input.

use crate::process::ProcessOutput;

/// Token usage from a `turn.completed` event. Every field is optional:
/// `None` means the stream did not report it (unknown), not zero.
/// `cached_input_tokens` is documented as a subset of `input_tokens`
/// and `reasoning_output_tokens` as a subset of `output_tokens` —
/// never add them on top.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodexUsage {
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub cache_write_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_output_tokens: Option<u64>,
}

/// What a `codex exec --json` stream actually reported. Anything the
/// stream did not say is `None` / empty / false — never invented.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodexRunSummary {
    /// From `thread.started.thread_id` (VERIFIED shape).
    pub thread_id: Option<String>,
    /// Last completed `agent_message` item text, preferring one whose
    /// `phase` is `final_answer` when phases are present
    /// (UNVERIFIED shape, documented).
    pub final_message: Option<String>,
    /// Usage from the last `turn.completed` (UNVERIFIED shape and
    /// cumulative-vs-per-turn semantics; see module docs).
    pub usage: Option<CodexUsage>,
    /// Messages from top-level `error` events, `error` items, and
    /// `turn.failed`, in stream order (first two VERIFIED). Bounded:
    /// at most [`MAX_ERROR_MESSAGES`] kept, each truncated to
    /// [`MAX_ERROR_MESSAGE_BYTES`] bytes, so a hostile/broken stream
    /// cannot grow memory without limit.
    pub errors: Vec<String>,
    /// Error messages dropped because `errors` was already full.
    pub errors_dropped: usize,
    /// A `turn.failed` event was seen.
    pub turn_failed: bool,
    /// Lines that parsed as a JSON object with a string `type`.
    pub events_seen: usize,
    /// Parsed events whose `type` this parser does not handle.
    pub unknown_events: usize,
    /// Non-blank lines that were not a JSON object with a string
    /// `type` (bad JSON, JSON scalar/array, missing/non-string type).
    pub malformed_lines: usize,
}

/// Cap on retained error messages in [`CodexRunSummary`].
pub const MAX_ERROR_MESSAGES: usize = 100;
/// Per-message byte cap (truncated on a char boundary).
pub const MAX_ERROR_MESSAGE_BYTES: usize = 4096;

fn push_error(summary: &mut CodexRunSummary, msg: &str) {
    if summary.errors.len() >= MAX_ERROR_MESSAGES {
        summary.errors_dropped += 1;
        return;
    }
    let mut end = msg.len().min(MAX_ERROR_MESSAGE_BYTES);
    while end > 0 && !msg.is_char_boundary(end) {
        end -= 1;
    }
    summary.errors.push(msg[..end].to_string());
}

/// Parse a whole `codex exec --json` stdout capture (JSONL).
pub fn parse_codex_jsonl(stdout: &str) -> CodexRunSummary {
    // BOM di awal stream tidak boleh membuang event pertama.
    let stdout = stdout.strip_prefix('\u{feff}').unwrap_or(stdout);
    let mut summary = CodexRunSummary::default();
    // A final_answer-phase message wins over later commentary; track
    // separately so ordering quirks cannot overwrite it.
    let mut final_answer: Option<String> = None;
    let mut last_agent_message: Option<String> = None;

    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(event) = Json::parse(line) else {
            summary.malformed_lines += 1;
            continue;
        };
        let Some(kind) = event.get("type").and_then(Json::as_str) else {
            summary.malformed_lines += 1;
            continue;
        };
        summary.events_seen += 1;
        match kind {
            "thread.started" => {
                if let Some(id) = event.get("thread_id").and_then(Json::as_str) {
                    if !id.is_empty() {
                        summary.thread_id = Some(id.to_string());
                    }
                }
            }
            "turn.started" => {}
            "turn.completed" => {
                if let Some(usage) = event.get("usage") {
                    if !matches!(usage, Json::Obj(_)) {
                        // usage bukan objek: unknown, bukan Some(semua None)
                        // dan bukan usage basi dari turn sebelumnya.
                        summary.usage = None;
                        continue;
                    }
                    // Last one wins verbatim; never summed (see docs).
                    summary.usage = Some(CodexUsage {
                        input_tokens: usage.get("input_tokens").and_then(Json::as_u64),
                        cached_input_tokens: usage
                            .get("cached_input_tokens")
                            .and_then(Json::as_u64),
                        cache_write_input_tokens: usage
                            .get("cache_write_input_tokens")
                            .and_then(Json::as_u64),
                        output_tokens: usage.get("output_tokens").and_then(Json::as_u64),
                        reasoning_output_tokens: usage
                            .get("reasoning_output_tokens")
                            .and_then(Json::as_u64),
                    });
                }
            }
            "turn.failed" => {
                summary.turn_failed = true;
                // Documented only as an event name in the audit; accept
                // both `error:{message}` and `error:"..."` / `message`.
                let msg = event
                    .get("error")
                    .and_then(|e| {
                        e.get("message")
                            .and_then(Json::as_str)
                            .or_else(|| e.as_str())
                    })
                    .or_else(|| event.get("message").and_then(Json::as_str));
                if let Some(msg) = msg {
                    push_error(&mut summary, msg);
                }
            }
            "error" => {
                if let Some(msg) = event.get("message").and_then(Json::as_str) {
                    push_error(&mut summary, msg);
                }
            }
            "item.started" | "item.updated" | "item.completed" => {
                let Some(item) = event.get("item") else {
                    continue;
                };
                match item.get("type").and_then(Json::as_str) {
                    Some("agent_message") if kind == "item.completed" => {
                        if let Some(text) = item
                            .get("text")
                            .and_then(Json::as_str)
                            .filter(|t| !t.is_empty())
                        {
                            if item.get("phase").and_then(Json::as_str) == Some("final_answer") {
                                final_answer = Some(text.to_string());
                            }
                            last_agent_message = Some(text.to_string());
                        }
                    }
                    Some("error") if kind == "item.completed" => {
                        if let Some(msg) = item.get("message").and_then(Json::as_str) {
                            push_error(&mut summary, msg);
                        }
                    }
                    // reasoning / command_execution / file_change /
                    // mcp_tool_call / web_search / future item types:
                    // recognised event, payload not summarised here.
                    _ => {}
                }
            }
            _ => summary.unknown_events += 1,
        }
    }

    summary.final_message = final_answer.or(last_agent_message);
    summary
}

/// Convenience wiring for a finished headless run: parse its stdout as
/// a codex JSONL stream. Only meaningful when the spec was built with
/// `json_output: true`; on plain-text stdout every non-blank line is
/// simply counted malformed and all fields stay unknown.
pub fn summarize_codex_output(output: &ProcessOutput) -> CodexRunSummary {
    parse_codex_jsonl(&output.stdout_lossy())
}

/// Verdict gabungan proses + stream. Exit 0 saja TIDAK cukup:
/// `turn.failed` dengan exit 0 (pola soft-deny) adalah kegagalan.
/// Sebaliknya `errors` non-kosong saja bukan kegagalan terminal —
/// stream nyata memuat error non-fatal (Code Mode tidak tersedia,
/// "Reconnecting... n/5") sebelum turn selesai/gagal; kegagalan
/// terminal ditandai `turn_failed`, exit non-zero, atau timeout.
pub fn codex_run_succeeded(output: &ProcessOutput, summary: &CodexRunSummary) -> bool {
    output.success() && !summary.turn_failed
}

// ------------------------------------------------------------ mini JSON
//
// Hand-rolled, zero-crate (workspace has no serde; locus-cli/mcp.rs
// already hand-roll JSON writing). Just enough RFC 8259 to read event
// objects defensively: depth-capped, no panics, duplicate keys keep
// the first occurrence.

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    /// Raw number token; converted on demand so floats/negatives in a
    /// token-count field yield `None`, not a rounded lie.
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub(crate) fn parse(text: &str) -> Option<Json> {
        let bytes = text.as_bytes();
        let mut pos = 0usize;
        let value = parse_value(bytes, &mut pos, 0)?;
        skip_ws(bytes, &mut pos);
        if pos == bytes.len() {
            Some(value)
        } else {
            None // trailing garbage: malformed line
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn as_u64(&self) -> Option<u64> {
        match self {
            // Plain non-negative integers only; "1e3", "1.5", "-1"
            // are not token counts we will vouch for.
            Json::Num(raw) if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) => {
                raw.parse::<u64>().ok()
            }
            _ => None,
        }
    }
}

const MAX_DEPTH: usize = 64;

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\n' | b'\r') {
        *pos += 1;
    }
}

fn parse_value(bytes: &[u8], pos: &mut usize, depth: usize) -> Option<Json> {
    if depth > MAX_DEPTH {
        return None;
    }
    skip_ws(bytes, pos);
    match *bytes.get(*pos)? {
        b'{' => {
            *pos += 1;
            let mut pairs = Vec::new();
            skip_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b'}') {
                *pos += 1;
                return Some(Json::Obj(pairs));
            }
            loop {
                skip_ws(bytes, pos);
                let key = match parse_value(bytes, pos, depth + 1)? {
                    Json::Str(s) => s,
                    _ => return None,
                };
                skip_ws(bytes, pos);
                if bytes.get(*pos) != Some(&b':') {
                    return None;
                }
                *pos += 1;
                let value = parse_value(bytes, pos, depth + 1)?;
                pairs.push((key, value));
                skip_ws(bytes, pos);
                match bytes.get(*pos) {
                    Some(b',') => *pos += 1,
                    Some(b'}') => {
                        *pos += 1;
                        return Some(Json::Obj(pairs));
                    }
                    _ => return None,
                }
            }
        }
        b'[' => {
            *pos += 1;
            let mut items = Vec::new();
            skip_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b']') {
                *pos += 1;
                return Some(Json::Arr(items));
            }
            loop {
                items.push(parse_value(bytes, pos, depth + 1)?);
                skip_ws(bytes, pos);
                match bytes.get(*pos) {
                    Some(b',') => *pos += 1,
                    Some(b']') => {
                        *pos += 1;
                        return Some(Json::Arr(items));
                    }
                    _ => return None,
                }
            }
        }
        b'"' => parse_string(bytes, pos).map(Json::Str),
        b't' => parse_lit(bytes, pos, "true", Json::Bool(true)),
        b'f' => parse_lit(bytes, pos, "false", Json::Bool(false)),
        b'n' => parse_lit(bytes, pos, "null", Json::Null),
        b'-' | b'0'..=b'9' => parse_number(bytes, pos),
        _ => None,
    }
}

fn parse_lit(bytes: &[u8], pos: &mut usize, lit: &str, value: Json) -> Option<Json> {
    if bytes[*pos..].starts_with(lit.as_bytes()) {
        *pos += lit.len();
        Some(value)
    } else {
        None
    }
}

fn parse_number(bytes: &[u8], pos: &mut usize) -> Option<Json> {
    let start = *pos;
    if bytes.get(*pos) == Some(&b'-') {
        *pos += 1;
    }
    let int_start = *pos;
    while bytes.get(*pos).is_some_and(|b| b.is_ascii_digit()) {
        *pos += 1;
    }
    if *pos == int_start {
        return None;
    }
    // "01" bukan angka JSON valid.
    if *pos - int_start > 1 && bytes[int_start] == b'0' {
        return None;
    }
    if bytes.get(*pos) == Some(&b'.') {
        *pos += 1;
        let frac_start = *pos;
        while bytes.get(*pos).is_some_and(|b| b.is_ascii_digit()) {
            *pos += 1;
        }
        if *pos == frac_start {
            return None;
        }
    }
    if matches!(bytes.get(*pos), Some(b'e' | b'E')) {
        *pos += 1;
        if matches!(bytes.get(*pos), Some(b'+' | b'-')) {
            *pos += 1;
        }
        let exp_start = *pos;
        while bytes.get(*pos).is_some_and(|b| b.is_ascii_digit()) {
            *pos += 1;
        }
        if *pos == exp_start {
            return None;
        }
    }
    // Number tokens are ASCII by construction.
    Some(Json::Num(
        std::str::from_utf8(&bytes[start..*pos]).ok()?.to_string(),
    ))
}

fn parse_hex4(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let slice = bytes.get(*pos..*pos + 4)?;
    let text = std::str::from_utf8(slice).ok()?;
    let value = u32::from_str_radix(text, 16).ok()?;
    *pos += 4;
    Some(value)
}

fn parse_string(bytes: &[u8], pos: &mut usize) -> Option<String> {
    if bytes.get(*pos) != Some(&b'"') {
        return None;
    }
    *pos += 1;
    let mut out = String::new();
    loop {
        let byte = *bytes.get(*pos)?;
        match byte {
            b'"' => {
                *pos += 1;
                return Some(out);
            }
            b'\\' => {
                *pos += 1;
                let esc = *bytes.get(*pos)?;
                *pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hi = parse_hex4(bytes, pos)?;
                        if (0xD800..0xDC00).contains(&hi) {
                            // High surrogate: require a \uDC00..DFFF pair.
                            if bytes.get(*pos) == Some(&b'\\') && bytes.get(*pos + 1) == Some(&b'u')
                            {
                                *pos += 2;
                                let lo = parse_hex4(bytes, pos)?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return None;
                                }
                                let c = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                                out.push(char::from_u32(c)?);
                            } else {
                                return None;
                            }
                        } else {
                            out.push(char::from_u32(hi)?);
                        }
                    }
                    _ => return None,
                }
            }
            // Raw control characters are invalid in JSON strings.
            0x00..=0x1F => return None,
            _ => {
                // Copy one UTF-8 scalar. Input is &str, so sequences
                // are valid; width from the lead byte.
                let width = match byte {
                    0x00..=0x7F => 1,
                    0xC0..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    _ => 4,
                };
                let slice = bytes.get(*pos..*pos + width)?;
                out.push_str(std::str::from_utf8(slice).ok()?);
                *pos += width;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_blank_input_is_all_unknown() {
        let s = parse_codex_jsonl("\n  \n");
        assert_eq!(s, CodexRunSummary::default());
    }

    #[test]
    fn malformed_and_unknown_lines_are_counted_not_fatal() {
        let s = parse_codex_jsonl(
            "not json\n\
             {\"type\":\"future.event\",\"x\":1}\n\
             [1,2,3]\n\
             {\"no_type\":true}\n\
             {\"type\":42}\n\
             {\"type\":\"turn.started\"} trailing\n\
             {\"type\":\"turn.started\"}\n",
        );
        assert_eq!(s.events_seen, 2); // future.event + final turn.started
        assert_eq!(s.unknown_events, 1);
        assert_eq!(s.malformed_lines, 5);
        assert_eq!(s.thread_id, None);
        assert_eq!(s.usage, None);
    }

    #[test]
    fn usage_fields_absent_stay_none_and_last_turn_wins_unsummed() {
        let s = parse_codex_jsonl(
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"output_tokens\":2}}\n\
             {\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":25,\"cached_input_tokens\":20,\"output_tokens\":5,\"reasoning_output_tokens\":1}}\n",
        );
        let usage = s.usage.expect("usage present");
        assert_eq!(usage.input_tokens, Some(25)); // last verbatim, not 35
        assert_eq!(usage.cached_input_tokens, Some(20));
        assert_eq!(usage.cache_write_input_tokens, None); // unknown, not 0
        assert_eq!(usage.output_tokens, Some(5));
        assert_eq!(usage.reasoning_output_tokens, Some(1));
    }

    #[test]
    fn non_integer_usage_values_are_unknown_not_rounded() {
        let s = parse_codex_jsonl(
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1.5,\"output_tokens\":-3,\"cached_input_tokens\":\"9\"}}",
        );
        let usage = s.usage.expect("usage object present");
        assert_eq!(usage.input_tokens, None);
        assert_eq!(usage.output_tokens, None);
        assert_eq!(usage.cached_input_tokens, None);
    }

    #[test]
    fn final_answer_phase_beats_later_commentary() {
        let s = parse_codex_jsonl(
            "{\"type\":\"item.completed\",\"item\":{\"id\":\"item_0\",\"type\":\"agent_message\",\"text\":\"done\",\"phase\":\"final_answer\"}}\n\
             {\"type\":\"item.completed\",\"item\":{\"id\":\"item_1\",\"type\":\"agent_message\",\"text\":\"more\",\"phase\":\"commentary\"}}",
        );
        assert_eq!(s.final_message.as_deref(), Some("done"));
    }

    #[test]
    fn string_escapes_and_unicode_surrogates_decode() {
        let s = parse_codex_jsonl(
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"a\\nb \\\"q\\\" \\ud83d\\ude00 \\u00e9\"}}",
        );
        assert_eq!(s.final_message.as_deref(), Some("a\nb \"q\" \u{1F600} é"));
    }

    #[test]
    fn deeply_nested_line_is_malformed_not_a_stack_overflow() {
        let line = format!("{{\"type\":\"x\",\"a\":{}}}", "[".repeat(500));
        let s = parse_codex_jsonl(&line);
        assert_eq!(s.malformed_lines, 1);
    }

    #[test]
    fn turn_failed_and_error_shapes_collect_messages() {
        let s = parse_codex_jsonl(
            "{\"type\":\"error\",\"message\":\"Reconnecting... 2/5 (request timed out)\"}\n\
             {\"type\":\"turn.failed\",\"error\":{\"message\":\"boom\"}}",
        );
        assert!(s.turn_failed);
        assert_eq!(
            s.errors,
            vec![
                "Reconnecting... 2/5 (request timed out)".to_string(),
                "boom".to_string()
            ]
        );
    }
}
