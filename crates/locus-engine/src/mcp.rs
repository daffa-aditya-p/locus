//! Render one MCP server definition into each CLI's documented config
//! dialect (docs/research/engine-clis-audit.md). Pure string rendering:
//! never reads or mutates user config — the caller places the result
//! per-run (e.g. codex `-c`, agy `--settings`/workspace file, opencode
//! project config) with the user's consent.
//!
//! Dialects, only as documented in the audit:
//! - codex: TOML `[mcp_servers.<name>]`, stdio `command`/`args`/`env`,
//!   HTTP `url`/`bearer_token_env_var`/`http_headers`.
//! - opencode V2: JSON `mcp.servers.<name>`, local `command` ARRAY,
//!   remote `url`. (V1 used `mcp.<name>` + `type`; V2 reads both — we
//!   emit V2 and say so. Env/header field names for opencode are NOT
//!   documented in the audit → rendering those is an UNKNOWN error,
//!   never a guess.)
//! - agy: JSON `mcpServers` map, stdio `command`+`args`+`env`,
//!   remote `serverUrl`+`headers`.
//! - ExternalApi: no MCP dialect — unsupported error.
//!
//! Secrets: pass env-var NAMES, never literal tokens. Rendered output
//! carries a warning comment where the format allows comments.

use std::fmt;

use crate::EngineKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpTransport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    Http {
        url: String,
        /// Name of the env var holding the bearer token (codex dialect).
        bearer_token_env_var: Option<String>,
        headers: Vec<(String, String)>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub transport: McpTransport,
}

impl McpServer {
    pub fn stdio(name: impl Into<String>, command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            name: name.into(),
            transport: McpTransport::Stdio {
                command: command.into(),
                args,
                env: Vec::new(),
            },
        }
    }
    pub fn http(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            transport: McpTransport::Http {
                url: url.into(),
                bearer_token_env_var: None,
                headers: Vec::new(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpRenderError {
    /// Dialect/field not documented in the audit — refusing to guess.
    Unknown(String),
    Unsupported(String),
    InvalidName(String),
    /// Nilai config invalid (command/url kosong, nama env var bukan
    /// identifier, server duplikat) — ditolak, bukan dirender diam-diam.
    InvalidValue(String),
}

impl fmt::Display for McpRenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            McpRenderError::Unknown(m) => write!(f, "UNKNOWN (not in audit): {m}"),
            McpRenderError::Unsupported(m) => write!(f, "unsupported: {m}"),
            McpRenderError::InvalidName(m) => write!(f, "invalid MCP server name: {m:?}"),
            McpRenderError::InvalidValue(m) => write!(f, "invalid MCP value: {m}"),
        }
    }
}
impl std::error::Error for McpRenderError {}

fn check_name(name: &str) -> Result<(), McpRenderError> {
    // Bare TOML keys / safe JSON keys; also blocks config injection via name.
    if !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Ok(())
    } else {
        Err(McpRenderError::InvalidName(name.to_string()))
    }
}

fn json_escape(s: &str) -> String {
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

fn json_str(s: &str) -> String {
    format!("\"{}\"", json_escape(s))
}

fn json_str_array(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|i| json_str(i)).collect();
    format!("[{}]", inner.join(", "))
}

fn json_str_map(pairs: &[(String, String)]) -> String {
    let inner: Vec<String> = pairs
        .iter()
        .map(|(k, v)| format!("{}: {}", json_str(k), json_str(v)))
        .collect();
    format!("{{{}}}", inner.join(", "))
}

// TOML basic strings share JSON's escapes for our purposes except \u form;
// control chars other than \n\r\t are rejected by check via escaping below.
fn toml_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                out.push_str(&format!("\\u{:04X}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn check_env_var_name(name: &str, what: &str) -> Result<(), McpRenderError> {
    // Nama env var harus identifier; nilai yang bukan identifier
    // (mis. token literal yang salah tempat) ditolak supaya secret
    // tidak bocor ke file config hasil render.
    let mut chars = name.chars();
    let valid = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if valid {
        Ok(())
    } else {
        Err(McpRenderError::InvalidValue(format!(
            "{what} {name:?} is not an env var name (pass the NAME, never a literal token)"
        )))
    }
}

fn check_servers(servers: &[McpServer]) -> Result<(), McpRenderError> {
    let mut seen: Vec<&str> = Vec::new();
    for s in servers {
        check_name(&s.name)?;
        if seen.contains(&s.name.as_str()) {
            // Tabel TOML / key JSON duplikat = config invalid.
            return Err(McpRenderError::InvalidValue(format!(
                "duplicate MCP server name {:?}",
                s.name
            )));
        }
        seen.push(&s.name);
        match &s.transport {
            McpTransport::Stdio { command, env, .. } => {
                if command.trim().is_empty() {
                    return Err(McpRenderError::InvalidValue(format!(
                        "server {:?}: empty command",
                        s.name
                    )));
                }
                for (k, _) in env {
                    check_env_var_name(k, "env key")?;
                }
            }
            McpTransport::Http {
                url,
                bearer_token_env_var,
                ..
            } => {
                if url.trim().is_empty() {
                    return Err(McpRenderError::InvalidValue(format!(
                        "server {:?}: empty url",
                        s.name
                    )));
                }
                if let Some(var) = bearer_token_env_var {
                    check_env_var_name(var, "bearer_token_env_var")?;
                }
            }
        }
    }
    Ok(())
}

pub fn render_mcp_config(
    kind: EngineKind,
    servers: &[McpServer],
) -> Result<String, McpRenderError> {
    check_servers(servers)?;
    match kind {
        EngineKind::Codex => Ok(render_codex(servers)),
        EngineKind::OpenCode => render_opencode(servers),
        EngineKind::Agy => render_agy(servers),
        EngineKind::ExternalApi => Err(McpRenderError::Unsupported(
            "ExternalApi stub has no MCP config dialect".into(),
        )),
    }
}

fn render_codex(servers: &[McpServer]) -> String {
    let mut out = String::from(
        "# rendered by locus-engine; place per-run, do not paste literal tokens\n",
    );
    for s in servers {
        out.push_str(&format!("\n[mcp_servers.{}]\n", s.name));
        match &s.transport {
            McpTransport::Stdio { command, args, env } => {
                out.push_str(&format!("command = {}\n", toml_str(command)));
                if !args.is_empty() {
                    let arr: Vec<String> = args.iter().map(|a| toml_str(a)).collect();
                    out.push_str(&format!("args = [{}]\n", arr.join(", ")));
                }
                if !env.is_empty() {
                    out.push_str(&format!("\n[mcp_servers.{}.env]\n", s.name));
                    for (k, v) in env {
                        out.push_str(&format!("{} = {}\n", toml_str(k), toml_str(v)));
                    }
                }
            }
            McpTransport::Http {
                url,
                bearer_token_env_var,
                headers,
            } => {
                out.push_str(&format!("url = {}\n", toml_str(url)));
                if let Some(var) = bearer_token_env_var {
                    out.push_str(&format!(
                        "bearer_token_env_var = {}\n",
                        toml_str(var)
                    ));
                }
                if !headers.is_empty() {
                    let inner: Vec<String> = headers
                        .iter()
                        .map(|(k, v)| format!("{} = {}", toml_str(k), toml_str(v)))
                        .collect();
                    out.push_str(&format!("http_headers = {{ {} }}\n", inner.join(", ")));
                }
            }
        }
    }
    out
}

fn render_opencode(servers: &[McpServer]) -> Result<String, McpRenderError> {
    // V2 dialect per audit: mcp.servers.<name>, command = array, url remote.
    let mut entries: Vec<String> = Vec::new();
    for s in servers {
        let body = match &s.transport {
            McpTransport::Stdio { command, args, env } => {
                if !env.is_empty() {
                    return Err(McpRenderError::Unknown(
                        "opencode MCP env field name not documented in audit".into(),
                    ));
                }
                let mut argv = vec![command.clone()];
                argv.extend(args.iter().cloned());
                format!("{{\"command\": {}}}", json_str_array(&argv))
            }
            McpTransport::Http {
                url,
                bearer_token_env_var,
                headers,
            } => {
                if bearer_token_env_var.is_some() || !headers.is_empty() {
                    return Err(McpRenderError::Unknown(
                        "opencode MCP header/auth field names not documented in audit \
                         (only {env:VAR} substitution is)"
                            .into(),
                    ));
                }
                format!("{{\"url\": {}}}", json_str(url))
            }
        };
        entries.push(format!("{}: {}", json_str(&s.name), body));
    }
    Ok(format!(
        "{{\"mcp\": {{\"servers\": {{{}}}}}}}\n",
        entries.join(", ")
    ))
}

fn render_agy(servers: &[McpServer]) -> Result<String, McpRenderError> {
    // Audit: mcp_config.json root mcpServers; stdio command+args+env,
    // remote serverUrl (alias url) + headers.
    let mut entries: Vec<String> = Vec::new();
    for s in servers {
        let body = match &s.transport {
            McpTransport::Stdio { command, args, env } => {
                let mut parts = vec![format!("\"command\": {}", json_str(command))];
                if !args.is_empty() {
                    parts.push(format!("\"args\": {}", json_str_array(args)));
                }
                if !env.is_empty() {
                    parts.push(format!("\"env\": {}", json_str_map(env)));
                }
                format!("{{{}}}", parts.join(", "))
            }
            McpTransport::Http {
                url,
                bearer_token_env_var,
                headers,
            } => {
                if bearer_token_env_var.is_some() {
                    // Dialek agy di audit hanya headers; membuang auth
                    // diam-diam membuat server jalan tanpa autentikasi.
                    return Err(McpRenderError::Unknown(
                        "agy MCP bearer_token_env_var not documented in audit;                          use headers explicitly"
                            .into(),
                    ));
                }
                let mut parts = vec![format!("\"serverUrl\": {}", json_str(url))];
                if !headers.is_empty() {
                    parts.push(format!("\"headers\": {}", json_str_map(headers)));
                }
                format!("{{{}}}", parts.join(", "))
            }
        };
        entries.push(format!("{}: {}", json_str(&s.name), body));
    }
    Ok(format!("{{\"mcpServers\": {{{}}}}}\n", entries.join(", ")))
}
