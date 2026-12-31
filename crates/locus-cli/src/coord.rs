//! Messaging CLI persisten + coordinator routing loop.
//!
//! Messaging: log append-only `messages.toml` di home, aturan
//! visibilitas/cap dari `locus_core::MessageBus` (coordinator lihat
//! semua; worker lihat miliknya + shared; cap per task). CLI hanya
//! lapisan persistensi — bus dibangun ulang dari file tiap perintah,
//! jadi tidak ada state in-memory yang bisa menyimpang dari disk.
//!
//! Coordinate: satu pass routing deterministik (bukan LLM): task
//! todo tanpa assignee yang dependensinya selesai di-assign ke
//! worker idle dengan overlap kata specialty/skills tertinggi
//! (tie-break urutan roster), lalu dimulai selama cap worker masih
//! ada ruang. Setiap assignment dicatat sebagai pesan coordinator
//! -> worker. Tanpa --dry-run, perubahan disimpan; launch engine
//! tetap langkah terpisah ber-approval (`locus launch --approve`),
//! loop ini tidak pernah spawn proses.

use std::path::{Path, PathBuf};

use locus_core::{parse_toml, Message, MessageBus, Priority, SHARED};

use crate::{
    atomic_write, clean, combined_worker_count, ensure_home, io_err, iso8601_utc, live_worker_agents,
    load_config, load_tasks, now_unix, parse_args, root_tables, save_tasks, table_str, toml_quote,
    write_state_best_effort, CliError, CliResult,
};

// ---------------------------------------------------------------- messages store

fn messages_path(home: &Path) -> PathBuf {
    home.join("messages.toml")
}

struct StoredMessage {
    message: Message,
    created_at: String,
}

fn load_messages(home: &Path) -> CliResult<Vec<StoredMessage>> {
    let path = messages_path(home);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root =
        parse_toml(&text).map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let mut out = Vec::new();
    if let Some(tables) = root_tables(&root, "messages", &path)? {
        for t in tables {
            let id = table_str(t, "id", &path, "message")?.unwrap_or_default();
            let ctx = format!("message {id:?}");
            let seq = match t.get("seq") {
                Some(locus_core::TomlValue::Integer(n)) if *n > 0 => *n as u64,
                _ => {
                    return Err(CliError::runtime(format!(
                        "{}: {ctx} has missing/invalid seq — file left untouched",
                        path.display()
                    )))
                }
            };
            let from = table_str(t, "from", &path, &ctx)?.unwrap_or_default();
            let to = table_str(t, "to", &path, &ctx)?.unwrap_or_default();
            let body = table_str(t, "body", &path, &ctx)?.unwrap_or_default();
            if id.is_empty() || from.is_empty() || to.is_empty() || body.is_empty() {
                return Err(CliError::runtime(format!(
                    "{}: {ctx} has empty id/from/to/body — file left untouched",
                    path.display()
                )));
            }
            out.push(StoredMessage {
                message: Message {
                    id,
                    from,
                    to,
                    task_id: table_str(t, "task_id", &path, &ctx)?.filter(|s| !s.is_empty()),
                    body,
                    seq,
                },
                created_at: table_str(t, "created_at", &path, &ctx)?.unwrap_or_default(),
            });
        }
    }
    out.sort_by_key(|m| m.message.seq);
    for w in out.windows(2) {
        if w[0].message.seq == w[1].message.seq {
            return Err(CliError::runtime(format!(
                "{}: duplicate message seq {} — file left untouched",
                path.display(),
                w[0].message.seq
            )));
        }
    }
    Ok(out)
}

fn save_messages(home: &Path, records: &[StoredMessage]) -> CliResult<()> {
    ensure_home(home)?;
    let mut out = String::from(
        "# LOCUS messages — managed by `locus message`. Append-only log; coordinator sees all.\n",
    );
    for r in records {
        let m = &r.message;
        out.push_str("\n[[messages]]\n");
        out.push_str(&format!("id = {}\n", toml_quote(&m.id)));
        out.push_str(&format!("seq = {}\n", m.seq));
        out.push_str(&format!("from = {}\n", toml_quote(&m.from)));
        out.push_str(&format!("to = {}\n", toml_quote(&m.to)));
        if let Some(task) = &m.task_id {
            out.push_str(&format!("task_id = {}\n", toml_quote(task)));
        }
        out.push_str(&format!("body = {}\n", toml_quote(&m.body)));
        out.push_str(&format!("created_at = {}\n", toml_quote(&r.created_at)));
    }
    atomic_write(&messages_path(home), &out)
}

/// Bus dari records tersimpan. Replay memakai cap longgar (cap bisa
/// diturunkan config sesudah pesan lama tercatat; pesan lama tidak
/// boleh membuat log tidak terbaca), lalu cap asli dipasang lagi
/// untuk pengiriman baru.
fn bus_from(cfg: &locus_core::Config, records: &[StoredMessage]) -> CliResult<MessageBus> {
    let mut bus = MessageBus::from_config(cfg);
    bus.set_max_messages_per_task(usize::MAX);
    for r in records {
        let m = &r.message;
        let sent = bus
            .send(&m.from, &m.to, m.task_id.as_deref(), &m.body)
            .map_err(|e| CliError::runtime(format!("messages.toml replay {}: {e}", m.id)))?;
        if sent.seq != m.seq || sent.id != m.id {
            return Err(CliError::runtime(format!(
                "messages.toml: seq/id tidak berurutan di {} (seq {}); file left untouched",
                m.id, m.seq
            )));
        }
    }
    bus.set_max_messages_per_task(cfg.max_messages_per_task);
    Ok(bus)
}

fn check_agent(cfg: &locus_core::Config, id: &str, what: &str) -> CliResult<()> {
    if id == SHARED && what == "recipient" {
        return Ok(());
    }
    if cfg.agent(id).is_none() {
        return Err(CliError::runtime(format!(
            "unknown {what} {id:?} (roster: {})",
            cfg.agents
                .iter()
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok(())
}

pub fn cmd_message(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("usage:\n  locus message send --from ID --to ID|shared [--task ID] --body TEXT\n  locus message list --as ID [--task ID] [--limit N]\n\nAppend-only log (messages.toml). Coordinator sees every message;\na worker sees its own sent/received plus shared. Per-task cap\nfrom config [messaging] max_messages_per_task.");
            Ok(())
        }
        "send" => {
            let args = parse_args(&rest[1..], &["from", "to", "task", "body"], &[])?;
            if args.help() {
                println!("usage: locus message send --from ID --to ID|shared [--task ID] --body TEXT");
                return Ok(());
            }
            if !args.positionals.is_empty() {
                return Err(CliError::usage("message send takes no positional arguments"));
            }
            let from = args
                .flag("from")
                .ok_or_else(|| CliError::usage("message send requires --from ID"))?;
            let to = args
                .flag("to")
                .ok_or_else(|| CliError::usage("message send requires --to ID|shared"))?;
            let body = args
                .flag("body")
                .ok_or_else(|| CliError::usage("message send requires --body TEXT"))?;
            let (cfg, _) = load_config(home)?;
            check_agent(&cfg, from, "sender")?;
            check_agent(&cfg, to, "recipient")?;
            if let Some(task) = args.flag("task") {
                let records = load_tasks(home, &cfg)?;
                if !records.iter().any(|r| r.task.id == task) {
                    return Err(CliError::runtime(format!("--task: no such task: {task}")));
                }
            }
            let mut records = load_messages(home)?;
            let mut bus = bus_from(&cfg, &records)?;
            let sent = bus
                .send(from, to, args.flag("task"), body)
                .map_err(|e| CliError::runtime(format!("message send: {e}")))?;
            records.push(StoredMessage {
                message: sent.clone(),
                created_at: iso8601_utc(now_unix()),
            });
            save_messages(home, &records)?;
            println!(
                "{} {} -> {}{}: {}",
                sent.id,
                sent.from,
                sent.to,
                sent.task_id
                    .as_deref()
                    .map(|t| format!(" [{t}]"))
                    .unwrap_or_default(),
                clean(&sent.body)
            );
            Ok(())
        }
        "list" => {
            let args = parse_args(&rest[1..], &["as", "task", "limit"], &[])?;
            if args.help() {
                println!("usage: locus message list --as ID [--task ID] [--limit N]");
                return Ok(());
            }
            if !args.positionals.is_empty() {
                return Err(CliError::usage("message list takes no positional arguments"));
            }
            let viewer = args
                .flag("as")
                .ok_or_else(|| CliError::usage("message list requires --as ID (visibility is per agent)"))?;
            let limit: usize = match args.flag("limit") {
                Some(v) => v
                    .parse()
                    .map_err(|_| CliError::usage(format!("invalid --limit {v:?}")))?,
                None => 50,
            };
            if limit == 0 {
                return Err(CliError::usage("--limit must be at least 1"));
            }
            let (cfg, _) = load_config(home)?;
            check_agent(&cfg, viewer, "viewer")?;
            let records = load_messages(home)?;
            let bus = bus_from(&cfg, &records)?;
            let visible: Vec<&Message> = bus
                .visible_to(viewer)
                .into_iter()
                .filter(|m| {
                    args.flag("task")
                        .is_none_or(|t| m.task_id.as_deref() == Some(t))
                })
                .collect();
            if visible.is_empty() {
                println!("no messages visible to {viewer}");
            }
            for m in visible.iter().rev().take(limit).rev() {
                println!(
                    "{} {} -> {}{}: {}",
                    m.id,
                    m.from,
                    m.to,
                    m.task_id
                        .as_deref()
                        .map(|t| format!(" [{t}]"))
                        .unwrap_or_default(),
                    clean(&m.body)
                );
            }
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown message subcommand {other:?} (send|list)"
        ))),
    }
}

// ---------------------------------------------------------------- coordinator loop

fn priority_rank(p: Priority) -> u8 {
    match p {
        Priority::Critical => 0,
        Priority::High => 1,
        Priority::Normal => 2,
        Priority::Low => 3,
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(|w| w.to_string())
        .collect()
}

/// Skor routing: overlap kata judul task dengan specialty+skills.
fn route_score(title: &str, specialty: &str, skills: &[String]) -> usize {
    let hay = words(&format!("{specialty} {}", skills.join(" ")));
    words(title)
        .iter()
        .filter(|w| hay.iter().any(|h| h == *w))
        .count()
}

pub fn cmd_coordinate(home: &Path, rest: &[String]) -> CliResult<()> {
    let args = parse_args(rest, &[], &["dry-run", "once"])?;
    if args.help() {
        println!("usage: locus coordinate [--dry-run] [--once]\n\nDeterministic coordinator routing pass: assign unassigned todo\ntasks (dependencies done) to idle workers by specialty/skills\nkeyword overlap, start them within the worker cap, and log an\nassignment message per task. Repeats passes until no progress\n(--once: single pass). Never spawns an engine: launch stays a\nseparate approved step (`locus launch --agent ID --task ID --approve`).");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("coordinate takes no positional arguments"));
    }
    let dry_run = args.has("dry-run");
    let (cfg, _) = load_config(home)?;
    let coordinator = cfg
        .coordinator()
        .map(|c| c.id.clone())
        .unwrap_or_else(|| "coordinator".to_string());
    let mut records = load_tasks(home, &cfg)?;
    let mut messages = load_messages(home)?;
    let mut bus = bus_from(&cfg, &messages)?;
    let live = live_worker_agents(home, cfg.max_concurrent_workers);
    let mut assignments: Vec<(String, String, String)> = Vec::new(); // task, worker, title

    loop {
        let mut progress = false;
        // Urutan kandidat: prioritas lalu umur.
        let mut order: Vec<usize> = (0..records.len()).collect();
        order.sort_by_key(|&i| {
            (
                priority_rank(records[i].task.priority),
                records[i].task.created_seq,
            )
        });
        for i in order {
            if combined_worker_count(home, &cfg, &records) >= cfg.max_concurrent_workers {
                break;
            }
            let rec = &records[i];
            if rec.status != "todo" || rec.task.assignee.is_some() {
                continue;
            }
            let deps_done = rec.task.depends_on.iter().all(|dep| {
                records
                    .iter()
                    .any(|r| &r.task.id == dep && r.status == "done")
            });
            if !deps_done {
                continue;
            }
            // Worker idle: tanpa task aktif dan tanpa launch hidup.
            let idle: Vec<&locus_core::AgentProfile> = cfg
                .agents
                .iter()
                .filter(|a| !a.is_coordinator())
                .filter(|a| !live.contains(&a.id))
                .filter(|a| {
                    !records.iter().any(|r| {
                        r.task.assignee.as_deref() == Some(a.id.as_str())
                            && r.task.state.is_active()
                    })
                })
                .collect();
            if idle.is_empty() {
                break;
            }
            let title = rec.task.title.clone();
            // Skor tertinggi; tie-break urutan roster (yang pertama).
            let mut best = idle[0];
            let mut best_score = route_score(&title, &best.specialty, &best.skills);
            for a in &idle[1..] {
                let score = route_score(&title, &a.specialty, &a.skills);
                if score > best_score {
                    best = a;
                    best_score = score;
                }
            }
            let worker = best.id.clone();
            let task_id = rec.task.id.clone();
            records[i].task.assignee = Some(worker.clone());
            records[i].status = "in_progress".to_string();
            records[i].task.state = locus_core::LifecycleState::Working;
            records[i].updated_at = iso8601_utc(now_unix());
            assignments.push((task_id, worker, title));
            progress = true;
            if args.has("once") {
                break;
            }
        }
        if !progress || args.has("once") {
            break;
        }
    }

    if assignments.is_empty() {
        println!("coordinate: nothing to route (no unassigned todo with dependencies done, or no idle worker / cap full)");
        return Ok(());
    }
    for (task_id, worker, title) in &assignments {
        println!(
            "{}coordinate: {task_id} -> {worker} (in_progress): {}",
            if dry_run { "[dry-run] " } else { "" },
            clean(title)
        );
    }
    if dry_run {
        println!("[dry-run] nothing saved");
        return Ok(());
    }
    for (task_id, worker, title) in &assignments {
        // Pesan assignment; cap per task bisa menolak (task sudah
        // penuh pesan) — assignment tetap sah, kegagalan dicatat.
        match bus.send(
            &coordinator,
            worker,
            Some(task_id),
            format!("assignment: {task_id} {title}"),
        ) {
            Ok(sent) => messages.push(StoredMessage {
                message: sent,
                created_at: iso8601_utc(now_unix()),
            }),
            Err(e) => eprintln!("locus: warning: assignment message for {task_id} not logged: {e}"),
        }
    }
    // Pesan dulu, baru task: kegagalan di tengah tidak meninggalkan
    // assignment tanpa pesan yang tidak bisa di-retry.
    save_messages(home, &messages)?;
    save_tasks(home, &records)?;
    write_state_best_effort(home, &cfg, Some(&records), None);
    println!(
        "coordinate: {} assignment(s) saved; launch each worker with `locus launch --agent <id> --task <id> --approve`",
        assignments.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_score_overlap_specialty() {
        assert_eq!(
            route_score("perbaiki software engineering bug", "software engineering", &[]),
            2
        );
        assert_eq!(route_score("riset matematika", "software engineering", &[]), 0);
        assert_eq!(
            route_score("deep research paper", "deep research", &["x".into()]),
            2
        );
    }
}
