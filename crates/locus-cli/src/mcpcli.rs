//! MCP wiring: definisi server dari `<home>/mcp-servers.toml`
//! (bentuk sama dengan mcp/servers.example.toml), allowlist per
//! agent dari config + [allowlists] file, render lewat
//! locus-engine, injeksi per-run tanpa mutasi config user:
//! - codex: `-c mcp_servers.<name>.*` dotted overrides (audit).
//! - agy: `<cwd>/.agents/mcp_config.json` (lokasi workspace audit);
//!   menolak bila file sudah ada, dihapus sesudah run bila isinya
//!   masih persis yang kita tulis.
//! - opencode: `<cwd>/.opencode/opencode.jsonc`; aturan sama.
//!   Injeksi per-invocation opencode UNKNOWN di audit, jadi file
//!   workspace eksplisit + consent (--mcp + approval summary).
//! - api: tidak ada dialek MCP -> error, bukan diam-diam skip.
//!
//! Secret: env_refs hanya NAMA variabel; nilainya diteruskan lewat
//! env proses engine (spec.env), tidak pernah ditulis ke file
//! render/argv. Server disabled tidak pernah diinjeksi.

use std::path::{Path, PathBuf};

use locus_core::{parse_toml, Config, TomlValue};
use locus_engine::{render_mcp_config, EngineKind, McpServer, McpTransport};

use crate::{
    clean, ensure_home, io_err, load_config, parse_args, root_tables, table_str,
    CliError, CliResult,
};

#[derive(Debug, Clone)]
pub struct McpDef {
    pub name: String,
    pub enabled: bool,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub url: String,
    pub env_refs: Vec<String>,
    pub bearer_token_env_var: Option<String>,
}

pub fn servers_path(home: &Path) -> PathBuf {
    home.join("mcp-servers.toml")
}

fn str_array(t: &locus_core::TomlTable, key: &str, path: &Path, ctx: &str) -> CliResult<Vec<String>> {
    match t.get(key) {
        None => Ok(Vec::new()),
        Some(TomlValue::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    TomlValue::String(s) => out.push(s.clone()),
                    _ => {
                        return Err(CliError::runtime(format!(
                            "{}: {ctx} field {key:?} must be string array",
                            path.display()
                        )))
                    }
                }
            }
            Ok(out)
        }
        Some(_) => Err(CliError::runtime(format!(
            "{}: {ctx} field {key:?} must be string array",
            path.display()
        ))),
    }
}

pub type McpAllowlists = Vec<(String, Vec<String>)>;

pub fn load_mcp_defs(home: &Path) -> CliResult<Option<(Vec<McpDef>, McpAllowlists)>> {
    let path = servers_path(home);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root =
        parse_toml(&text).map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let mut defs = Vec::new();
    if let Some(tables) = root_tables(&root, "servers", &path)? {
        for t in tables {
            let name = table_str(t, "name", &path, "mcp server")?.unwrap_or_default();
            if name.is_empty() {
                return Err(CliError::runtime(format!(
                    "{}: mcp server with empty name",
                    path.display()
                )));
            }
            let ctx = format!("mcp server {name:?}");
            let enabled = match t.get("enabled") {
                Some(TomlValue::Bool(b)) => *b,
                None => false, // default mati: opt-in eksplisit
                Some(_) => {
                    return Err(CliError::runtime(format!(
                        "{}: {ctx} enabled must be bool",
                        path.display()
                    )))
                }
            };
            defs.push(McpDef {
                name,
                enabled,
                transport: table_str(t, "transport", &path, &ctx)?
                    .unwrap_or_else(|| "stdio".into()),
                command: table_str(t, "command", &path, &ctx)?.unwrap_or_default(),
                args: str_array(t, "args", &path, &ctx)?,
                url: table_str(t, "url", &path, &ctx)?.unwrap_or_default(),
                env_refs: str_array(t, "env_refs", &path, &ctx)?,
                bearer_token_env_var: table_str(t, "bearer_token_env_var", &path, &ctx)?,
            });
        }
    }
    let mut allowlists = Vec::new();
    if let Some(TomlValue::Table(table)) = root.get("allowlists") {
        for (agent, value) in table {
            match value {
                TomlValue::Array(items) => {
                    let mut names = Vec::new();
                    for item in items {
                        if let TomlValue::String(s) = item {
                            names.push(s.clone());
                        }
                    }
                    allowlists.push((agent.clone(), names));
                }
                _ => {
                    return Err(CliError::runtime(format!(
                        "{}: [allowlists] {agent} must be string array",
                        path.display()
                    )))
                }
            }
        }
    }
    Ok(Some((defs, allowlists)))
}

/// Server efektif untuk agent: enabled DAN di allowlist config agent
/// DAN (bila [allowlists] menyebut agent ini) di allowlist file.
/// {workspace} di args diganti cwd launch.
pub fn mcp_for_agent(
    home: &Path,
    cfg: &Config,
    agent_id: &str,
    workspace: &Path,
) -> CliResult<Vec<McpServer>> {
    let agent = cfg
        .agent(agent_id)
        .ok_or_else(|| CliError::runtime(format!("unknown agent {agent_id:?}")))?;
    let Some((defs, allowlists)) = load_mcp_defs(home)? else {
        return Err(CliError::runtime(format!(
            "--mcp: {} tidak ada; salin mcp/servers.example.toml ke sana dan enable server yang disetujui",
            servers_path(home).display()
        )));
    };
    let file_allow = allowlists
        .iter()
        .find(|(a, _)| a == agent_id)
        .map(|(_, names)| names.clone());
    let mut out = Vec::new();
    for name in &agent.mcp_servers {
        if let Some(allow) = &file_allow {
            if !allow.contains(name) {
                continue;
            }
        }
        let Some(def) = defs.iter().find(|d| &d.name == name) else {
            return Err(CliError::runtime(format!(
                "--mcp: server {name:?} di allowlist {agent_id} tapi tidak terdefinisi di {}",
                servers_path(home).display()
            )));
        };
        if !def.enabled {
            continue;
        }
        let subst = |s: &str| s.replace("{workspace}", &workspace.display().to_string());
        let transport = match def.transport.as_str() {
            "stdio" => McpTransport::Stdio {
                command: subst(&def.command),
                args: def.args.iter().map(|a| subst(a)).collect(),
                // env_refs diteruskan via env engine, bukan render.
                env: Vec::new(),
            },
            "http" => McpTransport::Http {
                url: def.url.clone(),
                bearer_token_env_var: def.bearer_token_env_var.clone(),
                headers: Vec::new(),
            },
            other => {
                return Err(CliError::runtime(format!(
                    "--mcp: server {name:?} transport {other:?} tidak dikenal (stdio|http)"
                )))
            }
        };
        out.push(McpServer {
            name: def.name.clone(),
            transport,
        });
    }
    Ok(out)
}

/// Nama env var yang harus diteruskan ke engine untuk server ini.
pub fn mcp_env_refs(home: &Path, servers: &[McpServer]) -> Vec<String> {
    let Ok(Some((defs, _))) = load_mcp_defs(home) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for s in servers {
        if let Some(def) = defs.iter().find(|d| d.name == s.name) {
            for name in &def.env_refs {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            if let Some(var) = &def.bearer_token_env_var {
                if !out.contains(var) {
                    out.push(var.clone());
                }
            }
        }
    }
    out
}

/// File config workspace yang kita tulis untuk satu run; dihapus
/// saat drop hanya bila isinya belum berubah.
pub struct McpFileGuard {
    path: PathBuf,
    contents: String,
}
impl Drop for McpFileGuard {
    fn drop(&mut self) {
        if std::fs::read_to_string(&self.path).is_ok_and(|c| c == self.contents) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn toml_basic(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Injeksi MCP ke spec engine. Mengembalikan guard file (agy/
/// opencode) yang harus hidup selama run.
pub fn apply_mcp(
    spec: &mut locus_engine::CommandSpec,
    kind: EngineKind,
    servers: &[McpServer],
    cwd: &Path,
) -> CliResult<Option<McpFileGuard>> {
    if servers.is_empty() {
        return Ok(None);
    }
    match kind {
        EngineKind::Codex => {
            // Validasi render dulu (nama/duplikat/command kosong).
            render_mcp_config(kind, servers)
                .map_err(|e| CliError::runtime(format!("--mcp render codex: {e}")))?;
            // -c harus sebelum prompt/`-` terakhir: sisipkan sesudah
            // subcommand exec (headless) atau di depan (interactive).
            let mut insert_at = if spec.args.first().map(|a| a.as_str()) == Some("exec") {
                1
            } else {
                0
            };
            let mut push_c = |spec: &mut locus_engine::CommandSpec, value: String| {
                spec.args.insert(insert_at, "-c".into());
                spec.args.insert(insert_at + 1, value);
                insert_at += 2;
            };
            for s in servers {
                match &s.transport {
                    McpTransport::Stdio { command, args, .. } => {
                        push_c(
                            spec,
                            format!("mcp_servers.{}.command={}", s.name, toml_basic(command)),
                        );
                        if !args.is_empty() {
                            let arr: Vec<String> =
                                args.iter().map(|a| toml_basic(a)).collect();
                            push_c(
                                spec,
                                format!("mcp_servers.{}.args=[{}]", s.name, arr.join(",")),
                            );
                        }
                    }
                    McpTransport::Http {
                        url,
                        bearer_token_env_var,
                        ..
                    } => {
                        push_c(
                            spec,
                            format!("mcp_servers.{}.url={}", s.name, toml_basic(url)),
                        );
                        if let Some(var) = bearer_token_env_var {
                            push_c(
                                spec,
                                format!(
                                    "mcp_servers.{}.bearer_token_env_var={}",
                                    s.name,
                                    toml_basic(var)
                                ),
                            );
                        }
                    }
                }
            }
            Ok(None)
        }
        EngineKind::Agy | EngineKind::OpenCode => {
            let contents = render_mcp_config(kind, servers)
                .map_err(|e| CliError::runtime(format!("--mcp render {}: {e}", kind.as_str())))?;
            let path = if kind == EngineKind::Agy {
                cwd.join(".agents").join("mcp_config.json")
            } else {
                cwd.join(".opencode").join("opencode.jsonc")
            };
            if let Some(parent) = path.parent() {
                if std::fs::symlink_metadata(parent)
                    .is_ok_and(|m| m.file_type().is_symlink())
                {
                    return Err(CliError::runtime(format!(
                        "--mcp: {} adalah symlink; menolak menulis config lewat symlink",
                        parent.display()
                    )));
                }
                ensure_home(parent)?;
            }
            // create_new: atomik menolak file yang sudah ada
            // (termasuk yang muncul di jendela race / symlink).
            {
                use std::io::Write;
                let mut opts = std::fs::OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                let mut f = opts.open(&path).map_err(|e| {
                    CliError::runtime(format!(
                        "--mcp: {} sudah ada atau tidak bisa dibuat ({e}); menolak menimpa config workspace",
                        path.display()
                    ))
                })?;
                f.write_all(contents.as_bytes())
                    .map_err(|e| io_err(&format!("write {}", path.display()), e))?;
                f.sync_all()
                    .map_err(|e| io_err(&format!("sync {}", path.display()), e))?;
            }
            Ok(Some(McpFileGuard { path, contents }))
        }
        EngineKind::ExternalApi => Err(CliError::runtime(
            "--mcp: engine api tidak punya dialek MCP (text-only); server tidak diinjeksi",
        )),
    }
}

pub fn cmd_mcp(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("usage:\n  locus mcp list [--agent ID]\n  locus mcp render --agent ID --engine agy|codex|opencode [--cwd DIR]\n\nDefinitions: <home>/mcp-servers.toml ([[servers]] + [allowlists],\nsee mcp/servers.example.toml). Only enabled servers in the\nagent's allowlist are injected at `launch --mcp`. Secrets are\nenv-var names only.");
            Ok(())
        }
        "list" => {
            let args = parse_args(&rest[1..], &["agent"], &[])?;
            if args.help() {
                println!("usage: locus mcp list [--agent ID]");
                return Ok(());
            }
            let (cfg, _) = load_config(home)?;
            match load_mcp_defs(home)? {
                None => println!(
                    "no {} (MCP not configured; copy mcp/servers.example.toml there)",
                    servers_path(home).display()
                ),
                Some((defs, _)) => {
                    for d in &defs {
                        println!(
                            "{} enabled={} transport={} {}",
                            clean(&d.name),
                            d.enabled,
                            d.transport,
                            clean(if d.transport == "http" { &d.url } else { &d.command })
                        );
                    }
                }
            }
            if let Some(agent) = args.flag("agent") {
                let servers = mcp_for_agent(home, &cfg, agent, Path::new("."))?;
                println!(
                    "effective for {agent}: {}",
                    servers
                        .iter()
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            Ok(())
        }
        "render" => {
            let args = parse_args(&rest[1..], &["agent", "engine", "cwd"], &[])?;
            if args.help() {
                println!("usage: locus mcp render --agent ID --engine agy|codex|opencode [--cwd DIR]");
                return Ok(());
            }
            let agent = args
                .flag("agent")
                .ok_or_else(|| CliError::usage("mcp render requires --agent ID"))?;
            let kind = match args.flag("engine") {
                Some("agy") => EngineKind::Agy,
                Some("codex") => EngineKind::Codex,
                Some("opencode") => EngineKind::OpenCode,
                other => {
                    return Err(CliError::usage(format!(
                        "mcp render requires --engine agy|codex|opencode (got {other:?})"
                    )))
                }
            };
            let cwd = PathBuf::from(args.flag("cwd").unwrap_or("."));
            let (cfg, _) = load_config(home)?;
            let servers = mcp_for_agent(home, &cfg, agent, &cwd)?;
            let rendered = render_mcp_config(kind, &servers)
                .map_err(|e| CliError::runtime(format!("mcp render: {e}")))?;
            print!("{rendered}");
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown mcp subcommand {other:?} (list|render)"
        ))),
    }
}
