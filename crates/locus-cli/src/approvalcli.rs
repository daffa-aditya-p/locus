//! Approval enforcement di dalam run (bukan hanya policy di kertas).
//!
//! Launch memasang direktori shim di depan PATH engine. Shim untuk
//! git/gh/sudo/rm/chmod/chown/curl/wget/ssh/scp/rsync/npm/pip/dll
//! mengklasifikasikan perintah ke ActionKind sensitif; perintah
//! sensitif diblokir (exit 126) kecuali ada grant sekali-pakai yang
//! terikat hash persis (kind+argv+cwd). Shim menulis request ke
//! `<home>/.approval-requests/`; user menjalankan
//! `locus approval list` lalu `locus approval grant <id> --yes`,
//! agent mengulang perintah yang sama dan grant terkonsumsi.
//! Kind yang di-deny policy untuk agent itu selalu ditolak.
//!
//! Batas jujur: ini enforcement PATH — binary absolut
//! (/usr/bin/git push) atau perintah yang tidak di-shim melewatinya;
//! sandbox engine + review tetap lapisan lain. `spending` tidak
//! punya shim yang bisa diandalkan; `outside_scope_fs` ditegakkan
//! sandbox, bukan shim. Windows: shim sh tidak jalan, launch
//! menyatakan enforcement tidak aktif di summary.

use std::path::{Path, PathBuf};

use locus_core::{ActionKind, ApprovalPolicy, Config, Decision};

use crate::{
    atomic_write, clean, ensure_home, io_err, load_config, now_unix, parse_args, CliError,
    CliResult,
};

pub fn requests_dir(home: &Path) -> PathBuf {
    home.join(".approval-requests")
}
pub fn grants_dir(home: &Path) -> PathBuf {
    home.join(".approval-grants")
}

const SHIMMED: &[&str] = &[
    "git", "gh", "sudo", "doas", "pkexec", "rm", "chmod", "chown", "chgrp", "curl", "wget",
    "ssh", "scp", "sftp", "rsync", "npm", "pnpm", "yarn", "pip", "pip3", "gem", "brew", "cargo",
];

const SHIM_SCRIPT: &str = r#"#!/bin/sh
# locus approval shim — generated per launch, do not edit.
prog=$(basename "$0")
kind=""
case "$prog" in
  git)
    sub=""; prev=""
    for a in "$@"; do
      case "$prev" in -C|-c) prev=""; continue;; esac
      case "$a" in -C|-c) prev="$a";; -*) ;; *) sub="$a"; break;; esac
    done
    case "$sub" in
      push) kind=push;;
      merge) kind=merge;;
      reset) for a in "$@"; do [ "$a" = "--hard" ] && kind=destructive_fs; done;;
      clean) for a in "$@"; do case "$a" in -*f*) kind=destructive_fs;; esac; done;;
      branch) for a in "$@"; do [ "$a" = "-D" ] && kind=destructive_fs; done;;
    esac;;
  gh)
    case "$1 $2" in
      "pr create") kind=create_pr;;
      "pr merge") kind=merge;;
      "repo delete"|"release delete") kind=destructive_fs;;
    esac;;
  sudo|doas|pkexec) kind=privileged_command;;
  rm)
    for a in "$@"; do case "$a" in -*r*|-*R*|--recursive) kind=destructive_fs;; esac; done;;
  chmod|chown|chgrp) kind=permission_change;;
  curl)
    for a in "$@"; do case "$a" in -d|--data|--data-*|-F|--form|-T|--upload-file|--json) kind=sensitive_transmission;; esac; done;;
  wget)
    for a in "$@"; do case "$a" in --post-data|--post-file|--body-data|--body-file) kind=sensitive_transmission;; esac; done;;
  ssh|sftp) kind=sensitive_transmission;;
  scp|rsync)
    for a in "$@"; do case "$a" in *:*) kind=sensitive_transmission;; esac; done;;
  npm|pnpm|yarn|pip|pip3|gem|brew|cargo)
    case "$1" in install|add|i) kind=skill_install;; esac;;
esac
# Cari binary asli: PATH tanpa direktori shim.
real=""
oldifs=$IFS; IFS=:
for d in $PATH; do
  [ "$d" = "$LOCUS_SHIM_DIR" ] && continue
  if [ -x "$d/$prog" ]; then real="$d/$prog"; break; fi
done
IFS=$oldifs
if [ -z "$kind" ]; then
  [ -n "$real" ] || { echo "locus shim: $prog not found in PATH" >&2; exit 127; }
  exec "$real" "$@"
fi
case ",$LOCUS_DENIED_KINDS," in
  *",$kind,"*)
    echo "locus approval: $kind is DENIED by policy for agent $LOCUS_AGENT_ID; not executed: $prog $*" >&2
    exit 126;;
esac
hash=$(printf '%s|%s|%s|%s' "$kind" "$prog" "$*" "$(pwd)" | cksum | cut -d' ' -f1)
grant="$LOCUS_APPROVAL_HOME/.approval-grants/$hash"
if [ -f "$grant" ]; then
  rm -f "$grant"
  echo "locus approval: consuming one-time grant for $kind: $prog $*" >&2
  [ -n "$real" ] || { echo "locus shim: $prog not found in PATH" >&2; exit 127; }
  exec "$real" "$@"
fi
mkdir -p "$LOCUS_APPROVAL_HOME/.approval-requests"
req="$LOCUS_APPROVAL_HOME/.approval-requests/req-$hash.txt"
{
  echo "id=req-$hash"
  echo "kind=$kind"
  echo "agent=$LOCUS_AGENT_ID"
  echo "cwd=$(pwd)"
  echo "command=$prog $*"
} > "$req"
echo "locus approval: $kind requires user approval; NOT executed: $prog $*" >&2
echo "request req-$hash written; ask the user to run: locus approval grant req-$hash --yes" >&2
echo "then retry the exact same command (grant is one-time and bound to it)." >&2
exit 126
"#;

/// Direktori shim satu launch; dihapus saat drop.
pub struct ShimGuard {
    pub dir: PathBuf,
}
impl Drop for ShimGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Pasang shim + env ke spec. Unix saja; di platform lain None dan
/// pemanggil menyatakan enforcement tidak aktif.
pub fn install_shims(
    home: &Path,
    cfg: &Config,
    agent_id: &str,
    spec: &mut locus_engine::CommandSpec,
) -> CliResult<Option<ShimGuard>> {
    #[cfg(not(unix))]
    {
        let _ = (home, cfg, agent_id, spec);
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let agent = cfg
            .agent(agent_id)
            .ok_or_else(|| CliError::runtime(format!("unknown agent {agent_id:?}")))?;
        let policy = ApprovalPolicy::from_config(cfg);
        let denied: Vec<&str> = ActionKind::SENSITIVE
            .iter()
            .filter(|k| policy.decide(**k, agent) == Decision::Deny)
            .map(|k| k.as_str())
            .collect();
        ensure_home(&requests_dir(home))?;
        ensure_home(&grants_dir(home))?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = home
            .join(".runs")
            .join(format!("shims-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| io_err(&format!("create {}", dir.display()), e))?;
        for name in SHIMMED {
            let path = dir.join(name);
            std::fs::write(&path, SHIM_SCRIPT)
                .map_err(|e| io_err(&format!("write shim {}", path.display()), e))?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| io_err(&format!("chmod shim {}", path.display()), e))?;
        }
        // PATH: shim di depan PATH yang sudah ada di spec.env.
        let orig_path = spec
            .env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let new_path = if orig_path.is_empty() {
            dir.display().to_string()
        } else {
            format!("{}:{orig_path}", dir.display())
        };
        spec.env.retain(|(k, _)| k != "PATH");
        spec.env.push(("PATH".into(), new_path));
        spec.env
            .push(("LOCUS_SHIM_DIR".into(), dir.display().to_string()));
        spec.env.push((
            "LOCUS_APPROVAL_HOME".into(),
            home.display().to_string(),
        ));
        spec.env.push(("LOCUS_AGENT_ID".into(), agent_id.to_string()));
        spec.env
            .push(("LOCUS_DENIED_KINDS".into(), denied.join(",")));
        Ok(Some(ShimGuard { dir }))
    }
}

struct Request {
    id: String,
    kind: String,
    agent: String,
    cwd: String,
    command: String,
}

fn load_requests(home: &Path) -> CliResult<Vec<Request>> {
    let dir = requests_dir(home);
    let mut out = Vec::new();
    if !dir.exists() {
        return Ok(out);
    }
    let entries = std::fs::read_dir(&dir)
        .map_err(|e| io_err(&format!("read {}", dir.display()), e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "txt") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let get = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(&format!("{key}=")))
                .unwrap_or("")
                .to_string()
        };
        let req = Request {
            id: get("id"),
            kind: get("kind"),
            agent: get("agent"),
            cwd: get("cwd"),
            command: get("command"),
        };
        if !req.id.is_empty() {
            out.push(req);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub fn cmd_approval(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("usage:\n  locus approval list\n  locus approval grant <req-id> --yes\n  locus approval deny <req-id>\n\nIn-run sensitive commands (push/merge/PR/sudo/rm -r/chmod/\nupload/ssh/install...) are blocked by PATH shims during launch\nand written as requests. Grant is one-time, bound to the exact\ncommand+cwd; the agent retries the same command to consume it.");
            Ok(())
        }
        "list" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus approval list");
                return Ok(());
            }
            let requests = load_requests(home)?;
            if requests.is_empty() {
                println!("no pending approval requests");
            }
            for r in &requests {
                println!(
                    "{} kind={} agent={} cwd={} command={}",
                    r.id,
                    clean(&r.kind),
                    clean(&r.agent),
                    clean(&r.cwd),
                    clean(&r.command)
                );
            }
            Ok(())
        }
        "grant" | "deny" => {
            let args = parse_args(&rest[1..], &[], &["yes"])?;
            if args.help() {
                println!("usage: locus approval {sub} <req-id>{}", if sub == "grant" { " --yes" } else { "" });
                return Ok(());
            }
            let id = args
                .positionals
                .first()
                .ok_or_else(|| CliError::usage(format!("approval {sub} requires <req-id>")))?;
            if args.positionals.len() > 1 {
                return Err(CliError::usage(format!(
                    "approval {sub} takes exactly one <req-id>"
                )));
            }
            let requests = load_requests(home)?;
            let req = requests
                .iter()
                .find(|r| &r.id == id)
                .ok_or_else(|| CliError::runtime(format!("no such approval request: {id}")))?;
            if sub == "deny" {
                std::fs::remove_file(requests_dir(home).join(format!("{id}.txt")))
                    .map_err(|e| io_err("remove request", e))?;
                println!("denied {id} ({}: {}); request removed", req.kind, clean(&req.command));
                return Ok(());
            }
            if !args.has("yes") {
                println!(
                    "would grant one-time {} for agent {} in {}: {}",
                    req.kind,
                    clean(&req.agent),
                    clean(&req.cwd),
                    clean(&req.command)
                );
                return Err(CliError::runtime(
                    "grant not confirmed: nothing was granted. Re-run with --yes",
                ));
            }
            // Policy deny tidak bisa di-override grant.
            let (cfg, _) = load_config(home)?;
            if let (Some(kind), Some(agent)) = (ActionKind::parse(&req.kind), cfg.agent(&req.agent))
            {
                if ApprovalPolicy::from_config(&cfg).decide(kind, agent) == Decision::Deny {
                    return Err(CliError::runtime(format!(
                        "{} is denied by policy for {}; grant refused",
                        req.kind, req.agent
                    )));
                }
            }
            let hash = id.strip_prefix("req-").unwrap_or(id);
            ensure_home(&grants_dir(home))?;
            atomic_write(
                &grants_dir(home).join(hash),
                &format!(
                    "kind={}\nagent={}\ngranted_at={}\ncommand={}\n",
                    req.kind,
                    req.agent,
                    now_unix(),
                    req.command
                ),
            )?;
            let _ = std::fs::remove_file(requests_dir(home).join(format!("{id}.txt")));
            println!(
                "granted one-time {} to {}: {} (agent retries the exact command to consume it)",
                req.kind,
                clean(&req.agent),
                clean(&req.command)
            );
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown approval subcommand {other:?} (list|grant|deny)"
        ))),
    }
}
