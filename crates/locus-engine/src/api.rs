//! Real external-API engine: OpenAI-compatible `POST /chat/completions`
//! over HTTPS via the system `curl` (no new crate dependencies; TLS is
//! curl's, certificate verification stays on — no `-k` anywhere).
//!
//! Credential handling: the key is read from the environment variable
//! *named* by `LOCUS_EXTERNAL_API_KEY_ENV` and handed to curl through
//! its stdin config (`-K -`), never argv (visible in `ps`), never a
//! file, never a log line. The request body (prompt + memory context)
//! goes through a 0600 temp file that is deleted on drop; it contains
//! no credential. Endpoint must be `https://` — plain `http://` is
//! accepted only for loopback (local model servers / tests), and
//! userinfo in the URL is refused so a key cannot hide in the endpoint.
//!
//! Honest scope: this is a chat-completion turn, not an autonomous
//! coding agent. There is no tool loop, so the API engine cannot edit
//! files; it answers with text. Callers must not present its output
//! as verified work — the verify gate still applies to artifacts.

use crate::codex_events::Json;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const ENV_ENDPOINT: &str = "LOCUS_EXTERNAL_API_ENDPOINT";
pub const ENV_KEY_ENV: &str = "LOCUS_EXTERNAL_API_KEY_ENV";
pub const ENV_MODEL: &str = "LOCUS_EXTERNAL_API_MODEL";
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiConfig {
    /// Full chat-completions URL, or a base URL ending in `/v1`
    /// (then `/chat/completions` is appended).
    pub endpoint: String,
    pub model: String,
    /// Name of the env var holding the key (never the key itself).
    pub key_env_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiOutcome {
    pub content: String,
    /// Model string the provider reported, if any.
    pub reported_model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub message: String,
    /// True when nothing was executed provider-side that could have
    /// side effects (config missing, auth rejected, transport error
    /// before a response). A received HTTP error body still counts as
    /// before-side-effects: a chat completion has no local effects.
    pub before_side_effects: bool,
}

fn err(message: impl Into<String>) -> ApiError {
    ApiError {
        message: message.into(),
        before_side_effects: true,
    }
}

/// Validate + normalize an endpoint URL. Returns the full
/// chat-completions URL.
pub fn normalize_endpoint(raw: &str) -> Result<String, ApiError> {
    let url = raw.trim();
    if url.is_empty()
        || url.chars().any(|c| {
            c.is_control() || matches!(c, ' ' | '"' | '\\' | '{' | '}' | '?' | '#')
        })
    {
        return Err(err(format!("{ENV_ENDPOINT} is empty or contains illegal characters")));
    }
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| err(format!("{ENV_ENDPOINT} must be an https:// URL")))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.contains('@') {
        return Err(err(format!(
            "{ENV_ENDPOINT} must not contain userinfo (credentials belong in the key env var)"
        )));
    }
    let host_only = host
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(host)
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    let loopback = matches!(host_only.as_str(), "localhost" | "127.0.0.1" | "::1");
    match scheme {
        "https" => {}
        "http" if loopback => {}
        _ => {
            return Err(err(format!(
                "{ENV_ENDPOINT} must use https:// (http:// only for loopback)"
            )))
        }
    }
    if host_only.is_empty() {
        return Err(err(format!("{ENV_ENDPOINT} has no host")));
    }
    let base = url.trim_end_matches('/');
    if base.ends_with("/chat/completions") {
        Ok(base.to_string())
    } else {
        Ok(format!("{base}/chat/completions"))
    }
}

fn valid_env_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl ApiConfig {
    /// Read configuration from the environment. `model_override` is
    /// the agent profile's model, which wins over `LOCUS_EXTERNAL_API_MODEL`.
    /// The key itself is NOT read here — only its env-var name.
    pub fn from_env(model_override: Option<&str>) -> Result<ApiConfig, ApiError> {
        let endpoint_raw = std::env::var(ENV_ENDPOINT).map_err(|_| {
            err(format!(
                "{ENV_ENDPOINT} not set (e.g. https://api.openai.com/v1)"
            ))
        })?;
        let endpoint = normalize_endpoint(&endpoint_raw)?;
        let key_env_name = std::env::var(ENV_KEY_ENV).map_err(|_| {
            err(format!(
                "{ENV_KEY_ENV} not set (name of the env var holding the API key, e.g. OPENAI_API_KEY)"
            ))
        })?;
        if !valid_env_name(&key_env_name) {
            return Err(err(format!("{ENV_KEY_ENV} is not a valid env var name")));
        }
        let model = model_override
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .or_else(|| std::env::var(ENV_MODEL).ok().filter(|m| !m.trim().is_empty()))
            .ok_or_else(|| {
                err(format!(
                    "no model: set {ENV_MODEL} or the agent profile model"
                ))
            })?;
        Ok(ApiConfig {
            endpoint,
            model,
            key_env_name,
        })
    }

    /// Whether endpoint+key-name+model are all present (probe surface;
    /// never reads the key value).
    pub fn configured(model_override: Option<&str>) -> bool {
        Self::from_env(model_override).is_ok()
    }
}

pub(crate) fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Request body for one turn. `system` carries agent identity;
/// `prompt` carries memory context + task text.
pub fn build_request_body(model: &str, system: &str, prompt: &str) -> String {
    format!(
        "{{\"model\":\"{}\",\"messages\":[{{\"role\":\"system\",\"content\":\"{}\"}},{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
        json_escape(model),
        json_escape(system),
        json_escape(prompt)
    )
}

/// Parse a chat-completions response body. Pure; unit-tested.
pub fn parse_response(status: u32, body: &str) -> Result<ApiOutcome, ApiError> {
    let json = Json::parse(body);
    if !(200..300).contains(&status) {
        let detail = json
            .as_ref()
            .and_then(|j| j.get("error"))
            .and_then(|e| e.get("message"))
            .and_then(Json::as_str)
            .map(|m| {
                let mut end = m.len().min(300);
                while end > 0 && !m.is_char_boundary(end) {
                    end -= 1;
                }
                format!(": {}", &m[..end])
            })
            .unwrap_or_default();
        // 401/403: rejected before processing. Other statuses may
        // have been processed/billed: no fallback re-execution.
        let mut e = err(format!("api HTTP {status}{detail}"));
        e.before_side_effects = matches!(status, 401 | 403);
        return Err(e);
    }
    let json = json.ok_or_else(|| {
        let mut e = err("api response is not valid JSON");
        e.before_side_effects = false;
        e
    })?;
    let content = json
        .get("choices")
        .and_then(|c| match c {
            Json::Arr(items) => items.first(),
            _ => None,
        })
        .and_then(|choice| choice.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Json::as_str)
        .ok_or_else(|| {
            let mut e = err("api response has no choices[0].message.content");
            e.before_side_effects = false;
            e
        })?
        .to_string();
    let usage = json.get("usage");
    Ok(ApiOutcome {
        content,
        reported_model: json.get("model").and_then(Json::as_str).map(str::to_string),
        input_tokens: usage.and_then(|u| u.get("prompt_tokens")).and_then(Json::as_u64),
        output_tokens: usage
            .and_then(|u| u.get("completion_tokens"))
            .and_then(Json::as_u64),
    })
}

struct TempBody(std::path::PathBuf);
impl Drop for TempBody {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_temp_body(body: &str) -> Result<TempBody, ApiError> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "locus-api-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&path)
        .map_err(|e| err(format!("cannot create request temp file: {e}")))?;
    f.write_all(body.as_bytes())
        .map_err(|e| err(format!("cannot write request temp file: {e}")))?;
    Ok(TempBody(path))
}

/// Run one API turn. The key is fetched from the named env var at the
/// last moment and passed to curl via stdin config only.
pub fn run_api_turn(
    config: &ApiConfig,
    system: &str,
    prompt: &str,
    timeout: Duration,
) -> Result<ApiOutcome, ApiError> {
    let key = std::env::var(&config.key_env_name).map_err(|_| {
        err(format!(
            "env var {} (named by {ENV_KEY_ENV}) is not set",
            config.key_env_name
        ))
    })?;
    if key.trim().is_empty() || key.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
        return Err(err(format!(
            "env var {} is empty or contains illegal characters",
            config.key_env_name
        )));
    }
    let body = build_request_body(&config.model, system, prompt);
    let temp = write_temp_body(&body)?;
    let secs = timeout.as_secs().max(1);
    let mut child = Command::new("curl")
        .args([
            "-sS",
            "--globoff",
            "--max-time",
            &secs.to_string(),
            "--max-filesize",
            &MAX_RESPONSE_BYTES.to_string(),
            "--proto",
            "=https,http",
            "-K",
            "-",
            "--data-binary",
            &format!("@{}", temp.0.display()),
            "-w",
            "\n%{http_code}",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| err(format!("cannot spawn curl (required for api engine): {e}")))?;
    // Config via stdin: URL + headers. The Authorization line exists
    // only in this pipe — not argv, not a file, not the environment
    // of any other process.
    let curl_config = format!(
        "url = \"{}\"\nrequest = \"POST\"\nheader = \"Content-Type: application/json\"\nheader = \"Authorization: Bearer {}\"\n",
        config.endpoint, key
    );
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(curl_config.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| err(format!("curl failed: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (body, status) = match stdout.rsplit_once('\n') {
        Some((b, code)) => (b.to_string(), code.trim().parse::<u32>().unwrap_or(0)),
        None => (stdout.to_string(), 0),
    };
    if status == 0 {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let mut end = stderr.len().min(300);
        while end > 0 && !stderr.is_char_boundary(end) {
            end -= 1;
        }
        let mut e = err(format!(
            "api transport error (curl exit {:?}): {}",
            out.status.code(),
            stderr[..end].trim()
        ));
        e.before_side_effects = false;
        return Err(e);
    }
    parse_response(status, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_requires_https_except_loopback() {
        assert_eq!(
            normalize_endpoint("https://api.openai.com/v1").unwrap(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            normalize_endpoint("https://x.example/v1/chat/completions/").unwrap(),
            "https://x.example/v1/chat/completions"
        );
        assert!(normalize_endpoint("http://api.openai.com/v1").is_err());
        assert!(normalize_endpoint("http://127.0.0.1:11434/v1").is_ok());
        assert!(normalize_endpoint("http://localhost:8080/v1").is_ok());
        assert!(normalize_endpoint("https://user:pass@api.example/v1").is_err());
        assert!(normalize_endpoint("ftp://api.example/v1").is_err());
        assert!(normalize_endpoint("").is_err());
        assert!(normalize_endpoint("https://{a.example,b.example}/v1").is_err());
        assert!(normalize_endpoint("https://api.example/v1?x=1").is_err());
    }

    #[test]
    fn request_body_escapes_and_response_parses() {
        let body = build_request_body("m\"1", "sys\ntem", "prompt \\ \"x\"");
        let parsed = Json::parse(&body).expect("own JSON must parse");
        assert_eq!(parsed.get("model").and_then(Json::as_str), Some("m\"1"));
        let ok = parse_response(
            200,
            r#"{"model":"m1","choices":[{"message":{"content":"halo \"dunia\""}}],"usage":{"prompt_tokens":10,"completion_tokens":3}}"#,
        )
        .unwrap();
        assert_eq!(ok.content, "halo \"dunia\"");
        assert_eq!(ok.input_tokens, Some(10));
        assert_eq!(ok.output_tokens, Some(3));
        let denied = parse_response(401, r#"{"error":{"message":"bad key"}}"#).unwrap_err();
        assert!(denied.message.contains("401") && denied.message.contains("bad key"));
        assert!(denied.before_side_effects);
        assert!(parse_response(200, "not json").is_err());
        assert!(parse_response(200, r#"{"choices":[]}"#).is_err());
    }

    #[test]
    fn env_name_validation() {
        assert!(valid_env_name("OPENAI_API_KEY"));
        assert!(!valid_env_name("9KEY"));
        assert!(!valid_env_name("KEY;rm -rf"));
        assert!(!valid_env_name(""));
    }
}
