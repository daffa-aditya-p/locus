//! locus — LOCUS command-line entry point.
//!
//! Hand-rolled arg parsing, JSON writing, and ISO-8601 time formatting:
//! zero dependencies beyond locus-core / locus-memory / locus-engine.
//! Exit codes: 0 success, 1 runtime failure / unavailable, 2 usage error.
//!
//! State under `$LOCUS_HOME` (default `~/.locus`): `config.toml`
//! (never overwritten by init), `memory.db` (locus-memory SQLite),
//! `tasks.toml` / `inbox.toml` (`[[tasks]]` / `[[inbox]]` tables; tasks
//! load through `locus_core::TaskQueue` so cap + duplicate rules hold),
//! and `state.json` (Herdr mods snapshot, schema_version 1, atomic
//! tmp+rename after every mutation). Token/cost fields are omitted
//! (= unavailable) until an engine reports them; never fabricated.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use locus_core::{
    parse_toml, Checkpoint, Config, LifecycleState, Priority, Task, TaskQueue, TomlValue,
};
use locus_engine::{
    adapter_for, run_command_spec, run_program, AttemptOutcome, Checkpoint as EngineCheckpoint,
    EngineKind, FallbackChain, FallbackOutcome, HeadlessOpts, LaunchParams, RunOptions,
};
use locus_memory::{MemoryStore, NewEntry, Trust};

// ---------------------------------------------------------------- errors

#[derive(Debug)]
struct CliError {
    code: u8,
    message: String,
}
impl CliError {
    fn runtime(msg: impl Into<String>) -> Self {
        CliError { code: 1, message: msg.into() }
    }
    fn usage(msg: impl Into<String>) -> Self {
        CliError { code: 2, message: msg.into() }
    }
}
type CliResult<T> = Result<T, CliError>;
fn io_err(context: &str, e: std::io::Error) -> CliError {
    CliError::runtime(format!("{context}: {e}"))
}

// ---------------------------------------------------------------- time

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Civil date from days since epoch (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// ISO-8601 UTC, e.g. `2023-11-14T22:13:20+00:00`.
fn iso8601_utc(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// Parse the ISO-8601 shape we write (plus `Z` / `±HH:MM` offsets).
fn parse_iso8601(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') {
        return None;
    }
    let num = |a: usize, n: usize| s.get(a..a + n)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 2)? as u32, num(8, 2)? as u32);
    let (h, mi, sec) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    let mut t = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + sec;
    let rest = &s[19..];
    if rest == "Z" || rest.is_empty() {
        return Some(t);
    }
    let sign = match rest.as_bytes().first() {
        Some(b'+') => 1i64,
        Some(b'-') => -1i64,
        _ => return None,
    };
    let oh: i64 = rest.get(1..3)?.parse().ok()?;
    let om: i64 = rest.get(4..6)?.parse().ok()?;
    t -= sign * (oh * 3600 + om * 60);
    Some(t)
}

// ---------------------------------------------------------------- json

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

/// Minimal JSON value + parser, only for reading our own state.json back.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}
impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(m) => m.get(key),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }
}

fn parse_json(input: &str) -> Option<Json> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    fn ws(c: &[char], i: &mut usize) {
        while *i < c.len() && c[*i].is_whitespace() {
            *i += 1;
        }
    }
    fn value(c: &[char], i: &mut usize) -> Option<Json> {
        ws(c, i);
        match *c.get(*i)? {
            '{' => {
                *i += 1;
                let mut map = BTreeMap::new();
                ws(c, i);
                if c.get(*i) == Some(&'}') {
                    *i += 1;
                    return Some(Json::Obj(map));
                }
                loop {
                    let key = match value(c, i)? {
                        Json::Str(s) => s,
                        _ => return None,
                    };
                    ws(c, i);
                    if c.get(*i) != Some(&':') {
                        return None;
                    }
                    *i += 1;
                    let v = value(c, i)?;
                    map.insert(key, v);
                    ws(c, i);
                    match c.get(*i) {
                        Some(',') => *i += 1,
                        Some('}') => {
                            *i += 1;
                            return Some(Json::Obj(map));
                        }
                        _ => return None,
                    }
                }
            }
            '[' => {
                *i += 1;
                let mut arr = Vec::new();
                ws(c, i);
                if c.get(*i) == Some(&']') {
                    *i += 1;
                    return Some(Json::Arr(arr));
                }
                loop {
                    arr.push(value(c, i)?);
                    ws(c, i);
                    match c.get(*i) {
                        Some(',') => *i += 1,
                        Some(']') => {
                            *i += 1;
                            return Some(Json::Arr(arr));
                        }
                        _ => return None,
                    }
                }
            }
            '"' => {
                *i += 1;
                let mut s = String::new();
                loop {
                    match *c.get(*i)? {
                        '"' => {
                            *i += 1;
                            return Some(Json::Str(s));
                        }
                        '\\' => {
                            *i += 1;
                            match *c.get(*i)? {
                                '"' => s.push('"'),
                                '\\' => s.push('\\'),
                                '/' => s.push('/'),
                                'n' => s.push('\n'),
                                'r' => s.push('\r'),
                                't' => s.push('\t'),
                                'b' => s.push('\u{8}'),
                                'f' => s.push('\u{c}'),
                                'u' => {
                                    let hex: String = c.get(*i + 1..*i + 5)?.iter().collect();
                                    let n = u32::from_str_radix(&hex, 16).ok()?;
                                    s.push(char::from_u32(n).unwrap_or('\u{fffd}'));
                                    *i += 4;
                                }
                                _ => return None,
                            }
                            *i += 1;
                        }
                        ch => {
                            s.push(ch);
                            *i += 1;
                        }
                    }
                }
            }
            't' if c[*i..].starts_with(&['t', 'r', 'u', 'e']) => {
                *i += 4;
                Some(Json::Bool(true))
            }
            'f' if c[*i..].starts_with(&['f', 'a', 'l', 's', 'e']) => {
                *i += 5;
                Some(Json::Bool(false))
            }
            'n' if c[*i..].starts_with(&['n', 'u', 'l', 'l']) => {
                *i += 4;
                Some(Json::Null)
            }
            _ => {
                let start = *i;
                while *i < c.len()
                    && (c[*i].is_ascii_digit() || matches!(c[*i], '-' | '+' | '.' | 'e' | 'E'))
                {
                    *i += 1;
                }
                if start == *i {
                    return None;
                }
                let text: String = c[start..*i].iter().collect();
                text.parse::<f64>().ok().map(Json::Num)
            }
        }
    }
    let v = value(&chars, &mut i)?;
    ws(&chars, &mut i);
    if i == chars.len() {
        Some(v)
    } else {
        None
    }
}

// ---------------------------------------------------------------- args

#[derive(Debug, Default, PartialEq)]
struct Args {
    positionals: Vec<String>,
    values: BTreeMap<String, String>,
    bools: Vec<String>,
}
impl Args {
    fn flag(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(|s| s.as_str())
    }
    fn has(&self, name: &str) -> bool {
        self.bools.iter().any(|b| b == name)
    }
    fn help(&self) -> bool {
        self.has("help") || self.has("h")
    }
}

/// Parse `rest` given accepted value/bool flags. Unknown flags and
/// missing values are usage errors (exit 2). `--` ends flag parsing.
fn parse_args(rest: &[String], value_flags: &[&str], bool_flags: &[&str]) -> CliResult<Args> {
    let mut args = Args::default();
    let mut i = 0;
    let mut only_positional = false;
    while i < rest.len() {
        let tok = &rest[i];
        i += 1;
        if only_positional || !tok.starts_with('-') || tok == "-" {
            args.positionals.push(tok.clone());
            continue;
        }
        if tok == "--" {
            only_positional = true;
            continue;
        }
        let body = tok.trim_start_matches('-');
        let (name, inline) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (body, None),
        };
        if bool_flags.contains(&name) || name == "help" || name == "h" {
            if inline.is_some() {
                return Err(CliError::usage(format!("--{name} takes no value")));
            }
            args.bools.push(name.to_string());
        } else if value_flags.contains(&name) {
            let v = match inline {
                Some(v) => v,
                None => {
                    let v = rest
                        .get(i)
                        .cloned()
                        .ok_or_else(|| CliError::usage(format!("--{name} requires a value")))?;
                    i += 1;
                    v
                }
            };
            args.values.insert(name.to_string(), v);
        } else {
            return Err(CliError::usage(format!("unknown flag --{name}")));
        }
    }
    Ok(args)
}

// ---------------------------------------------------------------- home / config

fn resolve_home(explicit: Option<&str>) -> CliResult<PathBuf> {
    if let Some(h) = explicit {
        if !h.trim().is_empty() {
            return Ok(PathBuf::from(h));
        }
    }
    if let Ok(h) = std::env::var("LOCUS_HOME") {
        if !h.trim().is_empty() {
            return Ok(PathBuf::from(h));
        }
    }
    // HOME on unix/Git-Bash; USERPROFILE for a native Windows process.
    match std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        Ok(h) if !h.is_empty() => Ok(PathBuf::from(h).join(".locus")),
        _ => Err(CliError::runtime(
            "cannot determine LOCUS home: set LOCUS_HOME or HOME (or pass --home to init)",
        )),
    }
}

fn ensure_home(home: &Path) -> CliResult<()> {
    std::fs::create_dir_all(home).map_err(|e| io_err(&format!("create {}", home.display()), e))
}

/// (config, source). Missing config => defaults, said out loud;
/// malformed config is an error, never silently defaulted.
fn load_config(home: &Path) -> CliResult<(Config, String)> {
    let path = home.join("config.toml");
    if !path.exists() {
        return Ok((
            Config::default_locus(),
            "built-in defaults (no config.toml — run `locus init`)".to_string(),
        ));
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let cfg = Config::from_toml_str(&text)
        .map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    Ok((cfg, path.display().to_string()))
}

fn atomic_write(path: &Path, contents: &str) -> CliResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| io_err(&format!("create {}", parent.display()), e))?;
        }
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, contents).map_err(|e| io_err(&format!("write {}", tmp.display()), e))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io_err(&format!("rename to {}", path.display()), e)
    })
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

fn which(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    // Windows executables carry an extension (.exe/.bat/.cmd); a bare
    // name never matches there.
    let exts: &[&str] = if cfg!(windows) {
        &["", ".exe", ".bat", ".cmd"]
    } else {
        &[""]
    };
    for dir in std::env::split_paths(&path_var) {
        for ext in exts {
            let cand = dir.join(format!("{name}{ext}"));
            if is_executable(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

// ---------------------------------------------------------------- tasks / inbox

/// status: todo | in_progress | blocked | done | cancelled.
#[derive(Debug, Clone, PartialEq)]
struct TaskRecord {
    task: Task,
    status: String,
    summary: String,
    updated_at: String,
}

#[derive(Debug, Clone, PartialEq)]
struct InboxRecord {
    id: String,
    title: String,
    kind: String,
    status: String,
    agent_id: Option<String>,
    summary: String,
    created_at: String,
}

fn toml_quote(s: &str) -> String {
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

fn table_str(t: &BTreeMap<String, TomlValue>, key: &str) -> Option<String> {
    match t.get(key) {
        Some(TomlValue::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn lifecycle_for_status(status: &str) -> Option<LifecycleState> {
    match status {
        "todo" | "backlog" => Some(LifecycleState::Queued),
        "in_progress" => Some(LifecycleState::Working),
        "blocked" => Some(LifecycleState::WaitingInput),
        "done" | "cancelled" => Some(LifecycleState::Dormant),
        _ => None,
    }
}

fn load_tasks(home: &Path, cfg: &Config) -> CliResult<Vec<TaskRecord>> {
    let path = home.join("tasks.toml");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root =
        parse_toml(&text).map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let mut records = Vec::new();
    if let Some(TomlValue::ArrayOfTables(tables)) = root.get("tasks") {
        for t in tables {
            let id = table_str(t, "id").unwrap_or_default();
            let title = table_str(t, "title").unwrap_or_default();
            let status = table_str(t, "status").unwrap_or_else(|| "todo".into());
            let state = lifecycle_for_status(&status).ok_or_else(|| {
                CliError::runtime(format!(
                    "{}: task {id:?} has unknown status {status:?}",
                    path.display()
                ))
            })?;
            let mut task = Task::new(id, title);
            task.assignee = table_str(t, "assignee").filter(|s| !s.is_empty());
            if let Some(p) = table_str(t, "priority") {
                task.priority = Priority::parse(&p).ok_or_else(|| {
                    CliError::runtime(format!(
                        "{}: task {:?} has unknown priority {p:?}",
                        path.display(),
                        task.id
                    ))
                })?;
            }
            task.state = state;
            if let Some(TomlValue::Integer(n)) = t.get("created_seq") {
                task.created_seq = (*n).max(0) as u64;
            }
            let summary = table_str(t, "summary").unwrap_or_default();
            if status == "done" {
                task.checkpoint = Some(Checkpoint::new(summary.clone(), "cli"));
            }
            records.push(TaskRecord {
                task,
                status,
                summary,
                updated_at: table_str(t, "updated_at").unwrap_or_default(),
            });
        }
    }
    records.sort_by_key(|r| r.task.created_seq);
    // Enforce queue rules (worker cap, duplicate open tasks, ids) on load.
    let mut queue = TaskQueue::from_config(cfg);
    for r in &records {
        queue.insert(r.task.clone()).map_err(|e| {
            CliError::runtime(format!(
                "{}: task {:?} rejected: {e}",
                path.display(),
                r.task.id
            ))
        })?;
    }
    Ok(records)
}

fn save_tasks(home: &Path, records: &[TaskRecord]) -> CliResult<()> {
    ensure_home(home)?;
    let mut out = String::from(
        "# LOCUS tasks — managed by `locus task`. status: todo|in_progress|blocked|done|cancelled\n",
    );
    for r in records {
        out.push_str("\n[[tasks]]\n");
        out.push_str(&format!("id = {}\n", toml_quote(&r.task.id)));
        out.push_str(&format!("title = {}\n", toml_quote(&r.task.title)));
        if let Some(a) = &r.task.assignee {
            out.push_str(&format!("assignee = {}\n", toml_quote(a)));
        }
        out.push_str(&format!("priority = {}\n", toml_quote(r.task.priority.as_str())));
        out.push_str(&format!("status = {}\n", toml_quote(&r.status)));
        out.push_str(&format!("created_seq = {}\n", r.task.created_seq));
        if !r.summary.is_empty() {
            out.push_str(&format!("summary = {}\n", toml_quote(&r.summary)));
        }
        out.push_str(&format!("updated_at = {}\n", toml_quote(&r.updated_at)));
    }
    atomic_write(&home.join("tasks.toml"), &out)
}

fn load_inbox(home: &Path) -> CliResult<Vec<InboxRecord>> {
    let path = home.join("inbox.toml");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root =
        parse_toml(&text).map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let mut records = Vec::new();
    if let Some(TomlValue::ArrayOfTables(tables)) = root.get("inbox") {
        for t in tables {
            records.push(InboxRecord {
                id: table_str(t, "id").unwrap_or_default(),
                title: table_str(t, "title").unwrap_or_default(),
                kind: table_str(t, "kind").unwrap_or_else(|| "decision".into()),
                status: table_str(t, "status").unwrap_or_else(|| "pending".into()),
                agent_id: table_str(t, "agent_id").filter(|s| !s.is_empty()),
                summary: table_str(t, "summary").unwrap_or_default(),
                created_at: table_str(t, "created_at").unwrap_or_default(),
            });
        }
    }
    Ok(records)
}

fn save_inbox(home: &Path, records: &[InboxRecord]) -> CliResult<()> {
    ensure_home(home)?;
    let mut out = String::from(
        "# LOCUS inbox — managed by `locus inbox`. kind: approval|decision|question, status: pending|resolved\n",
    );
    for r in records {
        out.push_str("\n[[inbox]]\n");
        out.push_str(&format!("id = {}\n", toml_quote(&r.id)));
        out.push_str(&format!("title = {}\n", toml_quote(&r.title)));
        out.push_str(&format!("kind = {}\n", toml_quote(&r.kind)));
        out.push_str(&format!("status = {}\n", toml_quote(&r.status)));
        if let Some(a) = &r.agent_id {
            out.push_str(&format!("agent_id = {}\n", toml_quote(a)));
        }
        if !r.summary.is_empty() {
            out.push_str(&format!("summary = {}\n", toml_quote(&r.summary)));
        }
        out.push_str(&format!("created_at = {}\n", toml_quote(&r.created_at)));
    }
    atomic_write(&home.join("inbox.toml"), &out)
}

fn next_id(prefix: &str, existing: &[String]) -> String {
    let mut max = 0u64;
    for id in existing {
        if let Some(n) = id
            .strip_prefix(prefix)
            .and_then(|s| s.strip_prefix('-'))
            .and_then(|s| s.parse::<u64>().ok())
        {
            max = max.max(n);
        }
    }
    format!("{prefix}-{}", max + 1)
}

fn active_workers(cfg: &Config, tasks: &[TaskRecord]) -> usize {
    let coord = cfg.coordinator().map(|c| c.id.as_str());
    tasks
        .iter()
        .filter(|r| r.task.state.is_active() && r.task.assignee.as_deref() != coord)
        .count()
}

// ---------------------------------------------------------------- state.json

fn memory_counts(home: &Path, cfg: &Config) -> Option<(usize, BTreeMap<String, usize>)> {
    let db = home.join("memory.db");
    if !db.exists() {
        return None;
    }
    let store = MemoryStore::open(&db).ok()?;
    let total = store.count(None).ok()?;
    let mut per_agent = BTreeMap::new();
    for a in &cfg.agents {
        if let Ok(n) = store.count(Some(&locus_memory::agent_namespace(&a.id))) {
            per_agent.insert(a.id.clone(), n);
        }
    }
    Some((total, per_agent))
}

/// Render state.json per herdr/STATE-SCHEMA.md. Token/cost/context are
/// omitted (= unavailable): no engine has reported them.
fn render_state(
    cfg: &Config,
    tasks: &[TaskRecord],
    inbox: &[InboxRecord],
    mem: Option<&(usize, BTreeMap<String, usize>)>,
    updated_at_unix: i64,
) -> String {
    let mut out = String::from("{\n");
    out.push_str("  \"schema_version\": 1,\n");
    out.push_str(&format!("  \"updated_at\": {},\n", json_str(&iso8601_utc(updated_at_unix))));
    out.push_str(&format!(
        "  \"workspace\": {{\"name\": {}}},\n",
        json_str(&cfg.workspace_name)
    ));
    if let Some(coord) = cfg.coordinator() {
        out.push_str(&format!("  \"selected_agent_id\": {},\n", json_str(&coord.id)));
    }
    out.push_str("  \"agents\": [");
    for (i, a) in cfg.agents.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let current = tasks.iter().find(|r| {
            r.task.assignee.as_deref() == Some(a.id.as_str()) && r.task.state.is_active()
        });
        let status = if current.is_some() { "working" } else { "idle" };
        out.push_str("\n    {");
        out.push_str(&format!("\"id\": {}, ", json_str(&a.id)));
        out.push_str(&format!("\"name\": {}, ", json_str(&a.name)));
        out.push_str(&format!("\"role\": {}, ", json_str(a.role.as_str())));
        out.push_str(&format!("\"status\": {}, ", json_str(status)));
        out.push_str(&format!("\"engine\": {}", json_str(&a.engine)));
        if let Some(model) = &a.model {
            out.push_str(&format!(", \"model\": {}", json_str(model)));
        }
        if let Some((_, per_agent)) = mem {
            if let Some(n) = per_agent.get(&a.id) {
                out.push_str(&format!(", \"memory\": {{\"entries\": {n}}}"));
            }
        }
        if !a.mcp_servers.is_empty() {
            let items: Vec<String> = a
                .mcp_servers
                .iter()
                .map(|m| format!("{{\"name\": {}, \"status\": \"unknown\"}}", json_str(m)))
                .collect();
            out.push_str(&format!(", \"mcp\": [{}]", items.join(", ")));
        }
        if let Some(r) = current {
            out.push_str(&format!(
                ", \"current_task_id\": {}, \"current_task_title\": {}",
                json_str(&r.task.id),
                json_str(&r.task.title)
            ));
        }
        out.push('}');
    }
    if !cfg.agents.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("],\n");
    out.push_str("  \"tasks\": [");
    for (i, r) in tasks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("\n    {");
        out.push_str(&format!("\"id\": {}, ", json_str(&r.task.id)));
        out.push_str(&format!("\"title\": {}, ", json_str(&r.task.title)));
        out.push_str(&format!("\"state\": {}, ", json_str(&r.status)));
        if let Some(a) = &r.task.assignee {
            out.push_str(&format!("\"assignee\": {}, ", json_str(a)));
        }
        out.push_str(&format!("\"priority\": {}", json_str(r.task.priority.as_str())));
        if !r.updated_at.is_empty() {
            out.push_str(&format!(", \"updated_at\": {}", json_str(&r.updated_at)));
        }
        out.push('}');
    }
    if !tasks.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("],\n");
    out.push_str("  \"inbox\": [");
    for (i, r) in inbox.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("\n    {");
        out.push_str(&format!("\"id\": {}, ", json_str(&r.id)));
        out.push_str(&format!("\"title\": {}, ", json_str(&r.title)));
        out.push_str(&format!("\"kind\": {}, ", json_str(&r.kind)));
        out.push_str(&format!("\"status\": {}", json_str(&r.status)));
        if let Some(a) = &r.agent_id {
            out.push_str(&format!(", \"agent_id\": {}", json_str(a)));
        }
        if !r.summary.is_empty() {
            out.push_str(&format!(", \"summary\": {}", json_str(&r.summary)));
        }
        if !r.created_at.is_empty() {
            out.push_str(&format!(", \"created_at\": {}", json_str(&r.created_at)));
        }
        out.push('}');
    }
    if !inbox.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("],\n");
    out.push_str(&format!(
        "  \"usage\": {{\"workers_active\": {}, \"workers_limit\": {}, \"period\": \"session\"}}\n",
        active_workers(cfg, tasks),
        cfg.max_concurrent_workers
    ));
    out.push_str("}\n");
    out
}

fn write_state(home: &Path, cfg: &Config) -> CliResult<String> {
    ensure_home(home)?;
    let tasks = load_tasks(home, cfg)?;
    let inbox = load_inbox(home)?;
    let mem = memory_counts(home, cfg);
    let text = render_state(cfg, &tasks, &inbox, mem.as_ref(), now_unix());
    atomic_write(&home.join("state.json"), &text)?;
    Ok(text)
}

/// (parsed state.json, age in seconds) if present and parseable.
fn read_state(home: &Path) -> Option<(Json, i64)> {
    let text = std::fs::read_to_string(home.join("state.json")).ok()?;
    let json = parse_json(&text)?;
    let updated = parse_iso8601(json.get("updated_at")?.as_str()?)?;
    Some((json, now_unix() - updated))
}

const STATE_FRESH_SECS: i64 = 120;

// ---------------------------------------------------------------- commands: init/doctor/agents/status

fn cmd_init(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus init [--home DIR]\n\nCreate LOCUS home (default ~/.locus or $LOCUS_HOME): config.toml\n(default roster; never overwrites an existing config), memory.db,\ntasks.toml, inbox.toml, state.json. Idempotent.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("init takes no positional arguments"));
    }
    ensure_home(home)?;
    println!("LOCUS home: {}", home.display());
    let config_path = home.join("config.toml");
    if config_path.exists() {
        // Validate but never overwrite.
        let (cfg, _) = load_config(home)?;
        println!(
            "config.toml: exists, kept as-is ({} agents, workspace {:?})",
            cfg.agents.len(),
            cfg.workspace_name
        );
    } else {
        let cfg = Config::default_locus();
        let text = format!(
            "# LOCUS config — edit freely; `locus init` never overwrites this file.\n# Agent profiles (personality/skills) live in the repo profiles/*.md;\n# keep roster ids/engines here in sync with them.\n\n{}",
            cfg.to_toml_string()
        );
        atomic_write(&config_path, &text)?;
        println!("config.toml: written (default roster: Michie + Sweet/Suro/Alexandra/Dipan)");
    }
    let (cfg, _) = load_config(home)?;
    let db_path = home.join("memory.db");
    let existed = db_path.exists();
    let store = MemoryStore::open(&db_path)
        .map_err(|e| CliError::runtime(format!("memory.db: {e}")))?;
    store
        .integrity_check()
        .map_err(|e| CliError::runtime(format!("memory.db integrity: {e}")))?;
    let count = store.count(None).unwrap_or(0);
    println!(
        "memory.db: {} ({count} entries, integrity ok)",
        if existed { "exists" } else { "created" }
    );
    drop(store);
    for name in ["tasks.toml", "inbox.toml"] {
        if !home.join(name).exists() {
            if name == "tasks.toml" {
                save_tasks(home, &[])?;
            } else {
                save_inbox(home, &[])?;
            }
            println!("{name}: created (empty)");
        } else {
            println!("{name}: exists, kept as-is");
        }
    }
    write_state(home, &cfg)?;
    println!("state.json: snapshot written (schema_version 1)");
    println!("profiles: agent personalities/skills are defined in profiles/*.md in the repo; config.toml holds the roster.");
    println!("next: locus doctor && locus agents");
    Ok(())
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn engine_kind(name: &str) -> Option<EngineKind> {
    match name.trim().to_ascii_lowercase().as_str() {
        "agy" => Some(EngineKind::Agy),
        "codex" => Some(EngineKind::Codex),
        "opencode" => Some(EngineKind::OpenCode),
        "api" | "external-api" | "external_api" => Some(EngineKind::ExternalApi),
        _ => None,
    }
}

fn cmd_doctor(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus doctor\n\nProbe config, memory DB, engine CLIs (agy/codex/opencode/api),\nHerdr stack (herdr/herdr-app/hc), age, and gh. Missing = unavailable,\nnever assumed. Exit 1 only if config or memory DB is broken.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("doctor takes no arguments"));
    }
    println!("LOCUS doctor — home {}", home.display());
    let mut broken = false;
    // config
    let config_path = home.join("config.toml");
    if !config_path.exists() {
        println!("config      unavailable (no config.toml — run `locus init`; defaults would apply)");
    } else {
        match load_config(home) {
            Ok((cfg, _)) => println!(
                "config      ok ({} agents, max {} workers, memory core {} / retrieved {} tokens)",
                cfg.agents.len(),
                cfg.max_concurrent_workers,
                cfg.memory.core_tokens,
                cfg.memory.retrieved_tokens
            ),
            Err(e) => {
                broken = true;
                println!("config      BROKEN: {}", e.message);
            }
        }
    }
    // memory
    let db_path = home.join("memory.db");
    if !db_path.exists() {
        println!("memory.db   unavailable (not initialized — run `locus init`)");
    } else {
        match MemoryStore::open(&db_path) {
            Ok(store) => match store.integrity_check() {
                Ok(()) => println!(
                    "memory.db   ok (integrity ok, {} entries)",
                    store.count(None).unwrap_or(0)
                ),
                Err(e) => {
                    broken = true;
                    println!("memory.db   BROKEN: integrity check failed: {e}");
                }
            },
            Err(e) => {
                broken = true;
                println!("memory.db   BROKEN: {e}");
            }
        }
    }
    // engines
    for (label, kind) in [
        ("agy", EngineKind::Agy),
        ("codex", EngineKind::Codex),
        ("opencode", EngineKind::OpenCode),
        ("api", EngineKind::ExternalApi),
    ] {
        let caps = adapter_for(kind).probe();
        if caps.installed {
            println!(
                "engine {label:<9} installed, version {}, headless {}, json {}, resume {}, mcp {}, sandbox {}",
                caps.version.as_deref().unwrap_or("unavailable"),
                yes_no(caps.headless),
                yes_no(caps.json_output),
                yes_no(caps.session_resume),
                yes_no(caps.mcp),
                yes_no(caps.sandbox)
            );
        } else {
            println!("engine {label:<9} unavailable (not installed/configured; capabilities unavailable)");
        }
        for note in &caps.notes {
            println!("            note: {note}");
        }
    }
    // external tools
    for tool in ["herdr", "herdr-app", "hc", "gh"] {
        match which(tool) {
            Some(p) => println!("{tool:<11} present ({})", p.display()),
            None => println!("{tool:<11} unavailable (not on PATH)"),
        }
    }
    if locus_memory::age_available() {
        println!("age         present ({})", which("age").map(|p| p.display().to_string()).unwrap_or_default());
    } else {
        println!("age         unavailable (encrypted memory backup needs the age CLI)");
    }
    // state freshness
    match read_state(home) {
        Some((_, age)) if age <= STATE_FRESH_SECS => {
            println!("state.json  fresh ({age}s old)")
        }
        Some((_, age)) => println!("state.json  stale ({age}s old; run `locus state`)"),
        None => println!("state.json  unavailable (run `locus init` or `locus state`)"),
    }
    if broken {
        Err(CliError::runtime("doctor found broken config/memory (see above)"))
    } else {
        Ok(())
    }
}

fn cmd_agents(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus agents\n\nList the roster from config. Status is dormant (no daemon) unless a\nfresh state.json says otherwise; the source is printed.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("agents takes no arguments"));
    }
    let (cfg, source) = load_config(home)?;
    let state = read_state(home).filter(|(_, age)| *age <= STATE_FRESH_SECS);
    println!("roster source: {source}");
    match &state {
        Some((_, age)) => println!("status source: state.json ({age}s old)"),
        None => println!("status source: no live daemon/state — all dormant"),
    }
    for a in &cfg.agents {
        let mut status = "dormant".to_string();
        if let Some((json, _)) = &state {
            if let Some(agents) = json.get("agents").and_then(|v| v.as_arr()) {
                for entry in agents {
                    if entry.get("id").and_then(|v| v.as_str()) == Some(a.id.as_str()) {
                        if let Some(s) = entry.get("status").and_then(|v| v.as_str()) {
                            status = if s == "idle" { "dormant".into() } else { s.to_string() };
                        }
                    }
                }
            }
        }
        let fallback = if a.fallback_engines.is_empty() {
            "-".to_string()
        } else {
            a.fallback_engines.join(",")
        };
        println!(
            "{:<10} {:<12} role={:<11} engine={:<9} fallback={:<14} status={}",
            a.id,
            a.name,
            a.role.as_str(),
            a.engine,
            fallback,
            status
        );
    }
    Ok(())
}

fn cmd_status(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus status [--oneline]\n\nWorkers active from fresh state.json, else \"0/<limit> (no live state)\".\n--oneline prints one line for the Herdr TUI tab_bar_right.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("status takes no positional arguments"));
    }
    let (cfg, _) = load_config(home)?;
    let limit = cfg.max_concurrent_workers;
    let state = read_state(home);
    let fresh = state.as_ref().filter(|(_, age)| *age <= STATE_FRESH_SECS && *age >= -5);
    if args.has("oneline") {
        match fresh {
            Some((json, _)) => {
                let active = json
                    .get("usage")
                    .and_then(|u| u.get("workers_active"))
                    .and_then(|v| v.as_num())
                    .unwrap_or(0.0) as i64;
                let open_tasks = json
                    .get("tasks")
                    .and_then(|v| v.as_arr())
                    .map(|ts| {
                        ts.iter()
                            .filter(|t| {
                                matches!(
                                    t.get("state").and_then(|v| v.as_str()),
                                    Some("todo" | "in_progress" | "blocked" | "backlog")
                                )
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let pending = json
                    .get("inbox")
                    .and_then(|v| v.as_arr())
                    .map(|items| {
                        items
                            .iter()
                            .filter(|i| i.get("status").and_then(|v| v.as_str()) == Some("pending"))
                            .count()
                    })
                    .unwrap_or(0);
                println!("LOCUS {active}/{limit} workers | {open_tasks} open tasks | {pending} inbox");
            }
            None => println!("LOCUS 0/{limit} (no live state)"),
        }
        return Ok(());
    }
    let tasks = load_tasks(home, &cfg)?;
    let inbox = load_inbox(home)?;
    match fresh {
        Some((json, age)) => {
            let active = json
                .get("usage")
                .and_then(|u| u.get("workers_active"))
                .and_then(|v| v.as_num())
                .unwrap_or(0.0) as i64;
            println!("workers: {active}/{limit} active (state.json, {age}s old)");
        }
        None => {
            let why = match &state {
                Some((_, age)) => format!("state.json stale, {age}s old"),
                None => "no state.json".to_string(),
            };
            println!("workers: 0/{limit} (no live state — {why}; persisted active tasks: {})",
                active_workers(&cfg, &tasks));
        }
    }
    let open = tasks.iter().filter(|r| matches!(r.status.as_str(), "todo" | "in_progress" | "blocked")).count();
    let pending = inbox.iter().filter(|r| r.status == "pending").count();
    println!("tasks: {} total, {open} open", tasks.len());
    println!("inbox: {pending} pending");
    match memory_counts(home, &cfg) {
        Some((total, _)) => println!("memory: {total} entries"),
        None => println!("memory: unavailable (no memory.db — run `locus init`)"),
    }
    println!("tokens: unavailable (no engine reporting yet)");
    Ok(())
}

// ---------------------------------------------------------------- commands: task / inbox

fn cmd_task(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("usage:\n  locus task add <title> [--assignee ID] [--priority low|normal|high|critical]\n  locus task list\n  locus task done <id> --summary S\n  locus task cancel <id>");
            Ok(())
        }
        "add" => {
            let args = parse_args(&rest[1..], &["assignee", "priority"], &[])?;
            if args.help() {
                println!("usage: locus task add <title> [--assignee ID] [--priority low|normal|high|critical]");
                return Ok(());
            }
            let title = args.positionals.join(" ");
            if title.trim().is_empty() {
                return Err(CliError::usage("task add requires a title"));
            }
            let (cfg, _) = load_config(home)?;
            if let Some(a) = args.flag("assignee") {
                if cfg.agent(a).is_none() {
                    return Err(CliError::runtime(format!(
                        "unknown assignee {a:?} (roster: {})",
                        cfg.agents.iter().map(|x| x.id.as_str()).collect::<Vec<_>>().join(", ")
                    )));
                }
            }
            let priority = match args.flag("priority") {
                Some(p) => Priority::parse(p).ok_or_else(|| {
                    CliError::usage(format!("invalid --priority {p:?} (low|normal|high|critical)"))
                })?,
                None => Priority::Normal,
            };
            let mut records = load_tasks(home, &cfg)?;
            let ids: Vec<String> = records.iter().map(|r| r.task.id.clone()).collect();
            let id = next_id("t", &ids);
            let mut task = Task::new(&id, &title).with_priority(priority);
            if let Some(a) = args.flag("assignee") {
                task = task.with_assignee(a);
            }
            // Queue rules (duplicate open task etc.) before persisting.
            let mut queue = TaskQueue::from_config(&cfg);
            for r in &records {
                let _ = queue.insert(r.task.clone());
            }
            queue
                .insert(task.clone())
                .map_err(|e| CliError::runtime(format!("task rejected: {e}")))?;
            let seq = records.iter().map(|r| r.task.created_seq).max().unwrap_or(0) + 1;
            task.created_seq = seq;
            records.push(TaskRecord {
                task,
                status: "todo".into(),
                summary: String::new(),
                updated_at: iso8601_utc(now_unix()),
            });
            save_tasks(home, &records)?;
            write_state(home, &cfg)?;
            println!("{id}  todo  {title}");
            Ok(())
        }
        "list" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus task list");
                return Ok(());
            }
            let (cfg, _) = load_config(home)?;
            let records = load_tasks(home, &cfg)?;
            if records.is_empty() {
                println!("no tasks");
            }
            for r in &records {
                println!(
                    "{:<6} {:<12} {:<8} {:<10} {}",
                    r.task.id,
                    r.status,
                    r.task.priority.as_str(),
                    r.task.assignee.as_deref().unwrap_or("-"),
                    r.task.title
                );
            }
            Ok(())
        }
        "done" => {
            let args = parse_args(&rest[1..], &["summary"], &[])?;
            if args.help() {
                println!("usage: locus task done <id> --summary S");
                return Ok(());
            }
            let id = args
                .positionals
                .first()
                .ok_or_else(|| CliError::usage("task done requires <id>"))?
                .clone();
            let summary = args
                .flag("summary")
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CliError::usage("task done requires --summary S"))?
                .to_string();
            let (cfg, _) = load_config(home)?;
            let mut records = load_tasks(home, &cfg)?;
            let pos = records
                .iter()
                .position(|r| r.task.id == id)
                .ok_or_else(|| CliError::runtime(format!("no such task: {id}")))?;
            if records[pos].status == "done" {
                println!("{id} already done");
                return Ok(());
            }
            if records[pos].status == "cancelled" {
                return Err(CliError::runtime(format!("{id} is cancelled; cannot mark done")));
            }
            // Drive the core queue through legal transitions.
            let mut queue = TaskQueue::from_config(&cfg);
            for r in &records {
                queue.insert(r.task.clone()).map_err(|e| CliError::runtime(e.to_string()))?;
            }
            let state = queue.get(&id).unwrap().state;
            match state {
                LifecycleState::Queued => {
                    queue.transition(&id, LifecycleState::Starting)
                        .and_then(|_| queue.transition(&id, LifecycleState::Working))
                        .map_err(|e| CliError::runtime(e.to_string()))?;
                }
                LifecycleState::WaitingInput | LifecycleState::WaitingApproval => {
                    queue.transition(&id, LifecycleState::Working)
                        .map_err(|e| CliError::runtime(e.to_string()))?;
                }
                _ => {}
            }
            queue
                .complete_and_dormant(&id, Checkpoint::new(&summary, "cli"))
                .map_err(|e| CliError::runtime(format!("cannot complete {id}: {e}")))?;
            records[pos].task.state = LifecycleState::Dormant;
            records[pos].task.checkpoint = Some(Checkpoint::new(&summary, "cli"));
            records[pos].status = "done".into();
            records[pos].summary = summary;
            records[pos].updated_at = iso8601_utc(now_unix());
            save_tasks(home, &records)?;
            write_state(home, &cfg)?;
            println!("{id}  done");
            Ok(())
        }
        "cancel" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus task cancel <id>");
                return Ok(());
            }
            let id = args
                .positionals
                .first()
                .ok_or_else(|| CliError::usage("task cancel requires <id>"))?
                .clone();
            let (cfg, _) = load_config(home)?;
            let mut records = load_tasks(home, &cfg)?;
            let pos = records
                .iter()
                .position(|r| r.task.id == id)
                .ok_or_else(|| CliError::runtime(format!("no such task: {id}")))?;
            if records[pos].status == "cancelled" {
                println!("{id} already cancelled");
                return Ok(());
            }
            if records[pos].status == "done" {
                return Err(CliError::runtime(format!("{id} is done; cannot cancel")));
            }
            let mut queue = TaskQueue::from_config(&cfg);
            for r in &records {
                queue.insert(r.task.clone()).map_err(|e| CliError::runtime(e.to_string()))?;
            }
            queue
                .cancel_and_dormant(&id)
                .map_err(|e| CliError::runtime(format!("cannot cancel {id}: {e}")))?;
            records[pos].task.state = LifecycleState::Dormant;
            records[pos].status = "cancelled".into();
            records[pos].updated_at = iso8601_utc(now_unix());
            save_tasks(home, &records)?;
            write_state(home, &cfg)?;
            println!("{id}  cancelled");
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown task subcommand {other:?} (add|list|done|cancel)"
        ))),
    }
}

fn cmd_inbox(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("usage:\n  locus inbox list\n  locus inbox add <title> [--kind approval|decision|question] [--agent ID] [--summary S]\n  locus inbox resolve <id>");
            Ok(())
        }
        "list" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus inbox list");
                return Ok(());
            }
            let records = load_inbox(home)?;
            if records.is_empty() {
                println!("inbox empty");
            }
            for r in &records {
                println!(
                    "{:<6} {:<9} {:<9} {:<10} {}",
                    r.id,
                    r.status,
                    r.kind,
                    r.agent_id.as_deref().unwrap_or("-"),
                    r.title
                );
            }
            Ok(())
        }
        "add" => {
            let args = parse_args(&rest[1..], &["kind", "agent", "summary"], &[])?;
            if args.help() {
                println!("usage: locus inbox add <title> [--kind approval|decision|question] [--agent ID] [--summary S]");
                return Ok(());
            }
            let title = args.positionals.join(" ");
            if title.trim().is_empty() {
                return Err(CliError::usage("inbox add requires a title"));
            }
            let kind = args.flag("kind").unwrap_or("decision").to_string();
            if !matches!(kind.as_str(), "approval" | "decision" | "question") {
                return Err(CliError::usage(format!(
                    "invalid --kind {kind:?} (approval|decision|question)"
                )));
            }
            let (cfg, _) = load_config(home)?;
            if let Some(a) = args.flag("agent") {
                if cfg.agent(a).is_none() {
                    return Err(CliError::runtime(format!("unknown agent {a:?}")));
                }
            }
            let mut records = load_inbox(home)?;
            let ids: Vec<String> = records.iter().map(|r| r.id.clone()).collect();
            let id = next_id("i", &ids);
            records.push(InboxRecord {
                id: id.clone(),
                title: title.clone(),
                kind,
                status: "pending".into(),
                agent_id: args.flag("agent").map(|s| s.to_string()),
                summary: args.flag("summary").unwrap_or("").to_string(),
                created_at: iso8601_utc(now_unix()),
            });
            save_inbox(home, &records)?;
            write_state(home, &cfg)?;
            println!("{id}  pending  {title}");
            Ok(())
        }
        "resolve" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus inbox resolve <id>");
                return Ok(());
            }
            let id = args
                .positionals
                .first()
                .ok_or_else(|| CliError::usage("inbox resolve requires <id>"))?
                .clone();
            let (cfg, _) = load_config(home)?;
            let mut records = load_inbox(home)?;
            let pos = records
                .iter()
                .position(|r| r.id == id)
                .ok_or_else(|| CliError::runtime(format!("no such inbox item: {id}")))?;
            if records[pos].status == "resolved" {
                println!("{id} already resolved");
                return Ok(());
            }
            records[pos].status = "resolved".into();
            save_inbox(home, &records)?;
            write_state(home, &cfg)?;
            println!("{id}  resolved");
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown inbox subcommand {other:?} (list|add|resolve)"
        ))),
    }
}

// ---------------------------------------------------------------- commands: memory

/// `shared`/`global`/`agent:<id>`/`workspace:<name>` pass through;
/// a bare name means that agent's namespace (`agent:<name>`).
fn normalize_namespace(ns: &str) -> String {
    let ns = ns.trim();
    if ns == "shared" || ns == "global" || ns.contains(':') {
        ns.to_string()
    } else {
        locus_memory::agent_namespace(ns)
    }
}

fn open_memory(home: &Path) -> CliResult<MemoryStore> {
    ensure_home(home)?;
    MemoryStore::open(home.join("memory.db"))
        .map_err(|e| CliError::runtime(format!("memory.db: {e}")))
}

fn cmd_memory(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("usage:\n  locus memory add --namespace NS --title T --body B [--pinned]\n  locus memory search <query> [--agent ID] [--limit N]\n  locus memory export-core <agent>\n  locus memory backup <path>\n  locus memory restore <path>\n  locus memory consolidate --namespace NS\n\nNamespaces: shared | global | agent:<id> | workspace:<name>;\na bare name means agent:<name>. CLI entries: source=\"cli\", trust=user.");
            Ok(())
        }
        "add" => {
            let args = parse_args(&rest[1..], &["namespace", "title", "body"], &["pinned"])?;
            if args.help() {
                println!("usage: locus memory add --namespace NS --title T --body B [--pinned]");
                return Ok(());
            }
            let ns_raw = args.flag("namespace").ok_or_else(|| CliError::usage("memory add requires --namespace NS"))?;
            let title = args.flag("title").filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CliError::usage("memory add requires --title T"))?;
            let body = args.flag("body").ok_or_else(|| CliError::usage("memory add requires --body B"))?;
            let ns = normalize_namespace(ns_raw);
            let store = open_memory(home)?;
            let mut entry = NewEntry::new(&ns, title, body, "cli", "locus-cli memory add", Trust::User)
                .pinned(args.has("pinned"));
            if let Some(agent) = ns.strip_prefix("agent:") {
                entry = entry.agent_id(agent.to_string());
            }
            let outcome = store.add(&entry).map_err(|e| CliError::runtime(format!("memory add: {e}")))?;
            drop(store);
            let (cfg, _) = load_config(home)?;
            write_state(home, &cfg)?;
            println!(
                "memory #{} {} in {} (pinned={}, flagged_instruction_like={})",
                outcome.id,
                if outcome.created { "created" } else { "updated" },
                ns,
                outcome.pinned,
                outcome.flagged_instruction_like
            );
            Ok(())
        }
        "search" => {
            let args = parse_args(&rest[1..], &["agent", "limit"], &[])?;
            if args.help() {
                println!("usage: locus memory search <query> [--agent ID] [--limit N]");
                return Ok(());
            }
            let query = args.positionals.join(" ");
            if query.trim().is_empty() {
                return Err(CliError::usage("memory search requires a query"));
            }
            let limit: usize = match args.flag("limit") {
                Some(v) => v.parse().map_err(|_| CliError::usage(format!("invalid --limit {v:?}")))?,
                None => 20,
            };
            if limit == 0 || limit > locus_memory::MAX_SEARCH_LIMIT {
                return Err(CliError::usage(format!(
                    "--limit must be 1..={}",
                    locus_memory::MAX_SEARCH_LIMIT
                )));
            }
            let (cfg, _) = load_config(home)?;
            let namespaces: Vec<String> = match args.flag("agent") {
                Some(agent) => {
                    if cfg.agent(agent).is_none() {
                        return Err(CliError::runtime(format!("unknown agent {agent:?}")));
                    }
                    vec![
                        locus_memory::agent_namespace(agent),
                        "shared".into(),
                        "global".into(),
                    ]
                }
                None => {
                    let mut v = vec!["global".to_string(), "shared".to_string()];
                    v.extend(cfg.agents.iter().map(|a| locus_memory::agent_namespace(&a.id)));
                    v
                }
            };
            let store = open_memory(home)?;
            let refs: Vec<&str> = namespaces.iter().map(|s| s.as_str()).collect();
            let hits = store.search(&query, &refs, limit)
                .map_err(|e| CliError::runtime(format!("memory search: {e}")))?;
            if hits.is_empty() {
                println!("no matches");
            }
            for hit in &hits {
                println!(
                    "#{} [{}] {}{}",
                    hit.entry.id,
                    hit.entry.namespace,
                    hit.entry.title,
                    if hit.entry.pinned { " (pinned)" } else { "" }
                );
                let snippet = hit.snippet.trim();
                if !snippet.is_empty() {
                    println!("    {snippet}");
                }
            }
            Ok(())
        }
        "export-core" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus memory export-core <agent>");
                return Ok(());
            }
            let agent = args.positionals.first()
                .ok_or_else(|| CliError::usage("memory export-core requires <agent>"))?;
            let store = open_memory(home)?;
            let md = store.export_core_markdown(agent)
                .map_err(|e| CliError::runtime(format!("memory export-core: {e}")))?;
            print!("{md}");
            if !md.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        "backup" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus memory backup <path>  (destination must not exist)");
                return Ok(());
            }
            let path = args.positionals.first()
                .ok_or_else(|| CliError::usage("memory backup requires <path>"))?;
            let store = open_memory(home)?;
            store.backup_to(path).map_err(|e| CliError::runtime(format!("memory backup: {e}")))?;
            println!("memory backup written: {path}");
            Ok(())
        }
        "restore" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus memory restore <path>");
                return Ok(());
            }
            let path = args.positionals.first()
                .ok_or_else(|| CliError::usage("memory restore requires <path>"))?
                .clone();
            let mut store = open_memory(home)?;
            store.restore_from(&path)
                .map_err(|e| CliError::runtime(format!("memory restore: {e}")))?;
            let count = store.count(None).unwrap_or(0);
            drop(store);
            let (cfg, _) = load_config(home)?;
            write_state(home, &cfg)?;
            println!("memory restored from {path} ({count} entries)");
            Ok(())
        }
        "consolidate" => {
            let args = parse_args(&rest[1..], &["namespace"], &[])?;
            if args.help() {
                println!("usage: locus memory consolidate --namespace NS");
                return Ok(());
            }
            let ns_raw = args.flag("namespace")
                .ok_or_else(|| CliError::usage("memory consolidate requires --namespace NS"))?;
            let ns = normalize_namespace(ns_raw);
            let store = open_memory(home)?;
            let report = store.consolidate(&ns)
                .map_err(|e| CliError::runtime(format!("memory consolidate: {e}")))?;
            drop(store);
            let (cfg, _) = load_config(home)?;
            write_state(home, &cfg)?;
            println!(
                "consolidated {ns}: {} duplicate groups merged, {} entries removed, {} remaining",
                report.duplicate_groups_merged, report.entries_removed, report.entries_remaining
            );
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown memory subcommand {other:?} (add|search|export-core|backup|restore|consolidate)"
        ))),
    }
}

// ---------------------------------------------------------------- commands: views

fn print_grouped_tasks(tasks: &[TaskRecord], columns: &[&str], with_assignee: bool) {
    if tasks.is_empty() {
        println!("no tasks");
        return;
    }
    for col in columns {
        let in_col: Vec<&TaskRecord> = tasks.iter().filter(|r| r.status == *col).collect();
        println!("== {} ({}) ==", col.to_uppercase(), in_col.len());
        for r in in_col {
            if with_assignee {
                println!(
                    "  {} [{}] @{} {}",
                    r.task.id,
                    r.task.priority.as_str(),
                    r.task.assignee.as_deref().unwrap_or("-"),
                    r.task.title
                );
            } else {
                println!("  {} [{}] {}", r.task.id, r.task.priority.as_str(), r.task.title);
            }
        }
    }
    let known: Vec<&str> = columns.to_vec();
    let other: Vec<&TaskRecord> = tasks.iter().filter(|r| !known.contains(&r.status.as_str())).collect();
    if !other.is_empty() {
        println!("== OTHER ({}) ==", other.len());
        for r in other {
            println!("  {} ({}) {}", r.task.id, r.status, r.task.title);
        }
    }
}

fn cmd_board(home: &Path, args: &Args, kanban: bool) -> CliResult<()> {
    if args.help() {
        println!(
            "usage: locus {}\n\nText view of persisted tasks grouped by state.",
            if kanban { "kanban" } else { "board" }
        );
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("board/kanban take no arguments"));
    }
    let (cfg, _) = load_config(home)?;
    let tasks = load_tasks(home, &cfg)?;
    if kanban {
        print_grouped_tasks(&tasks, &["todo", "in_progress", "blocked", "done", "cancelled"], true);
    } else {
        print_grouped_tasks(&tasks, &["todo", "in_progress", "blocked", "done", "cancelled"], false);
    }
    Ok(())
}

fn cmd_summary(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus summary\n\nReal counts only: tasks by state, inbox, memory entries.\nToken usage is unavailable until an engine reports it.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("summary takes no arguments"));
    }
    let (cfg, source) = load_config(home)?;
    let tasks = load_tasks(home, &cfg)?;
    let inbox = load_inbox(home)?;
    println!("workspace: {} (config: {source})", cfg.workspace_name);
    println!(
        "workers: {}/{} active (persisted tasks)",
        active_workers(&cfg, &tasks),
        cfg.max_concurrent_workers
    );
    for status in ["todo", "in_progress", "blocked", "done", "cancelled"] {
        println!(
            "tasks {status}: {}",
            tasks.iter().filter(|r| r.status == status).count()
        );
    }
    println!(
        "inbox: {} pending, {} resolved",
        inbox.iter().filter(|r| r.status == "pending").count(),
        inbox.iter().filter(|r| r.status == "resolved").count()
    );
    match memory_counts(home, &cfg) {
        Some((total, _)) => println!("memory entries: {total}"),
        None => println!("memory entries: unavailable (no memory.db)"),
    }
    println!("token usage: unavailable (no engine reporting yet)");
    println!("cost: unavailable");
    Ok(())
}

// ---------------------------------------------------------------- commands: github / launch / state

fn cmd_github(home: &Path, args: &Args) -> CliResult<()> {
    let _ = home;
    if args.help() {
        println!("usage: locus github [--repo owner/name]\n\nList PRs and issues via the `gh` CLI (bounded, 15s timeout).\nNo token handling: gh uses its own auth.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("github takes no positional arguments"));
    }
    if let Some(repo) = args.flag("repo") {
        let ok = repo.split_once('/').is_some_and(|(o, n)| {
            !o.is_empty()
                && !n.is_empty()
                && !repo.contains(char::is_whitespace)
                && !repo.starts_with('-')
        });
        if !ok {
            return Err(CliError::usage(format!("invalid --repo {repo:?} (expected owner/name)")));
        }
    }
    if which("gh").is_none() {
        println!("github: unavailable (`gh` not on PATH)");
        println!("install hint: https://cli.github.com/ then `gh auth login`");
        return Err(CliError::runtime("gh unavailable"));
    }
    let opts = RunOptions { timeout: Duration::from_secs(15), max_output_bytes: 256 * 1024 };
    let mut failed = false;
    for (label, kind) in [("pull requests", "pr"), ("issues", "issue")] {
        let mut argv: Vec<String> = vec![
            kind.into(),
            "list".into(),
            "--json".into(),
            "number,title,state,author".into(),
            "--limit".into(),
            "20".into(),
        ];
        if let Some(repo) = args.flag("repo") {
            argv.push("--repo".into());
            argv.push(repo.to_string());
        }
        let refs: Vec<&str> = argv.iter().map(|s| s.as_str()).collect();
        println!("== {label} ==");
        match run_program("gh", &refs, &opts) {
            Ok(out) if out.success() => {
                let text = out.stdout_lossy();
                let text = text.trim();
                println!("{}", if text.is_empty() || text == "[]" { "(none)" } else { text });
            }
            Ok(out) => {
                failed = true;
                let err = out.stderr_lossy();
                println!(
                    "unavailable: gh {kind} list failed{}: {}",
                    if out.timed_out { " (timed out)" } else { "" },
                    err.trim()
                );
            }
            Err(e) => {
                failed = true;
                println!("unavailable: could not run gh: {e}");
            }
        }
    }
    if failed {
        Err(CliError::runtime("github query failed (see above)"))
    } else {
        Ok(())
    }
}

fn cmd_launch(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus launch [--agent ID] [--headless --prompt P] [--timeout SECS]\n\nLaunch an agent (default: coordinator) on its engine chain,\ntrying fallbacks when a binary is missing. Interactive inherits\nstdio; headless runs with a timeout via the fallback chain.\nDangerously-skip-permissions flags are never added.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("launch takes no positional arguments"));
    }
    let headless = args.has("headless");
    let prompt = args.flag("prompt").map(|s| s.to_string());
    if headless && prompt.as_deref().unwrap_or("").trim().is_empty() {
        return Err(CliError::usage("launch --headless requires --prompt P"));
    }
    let timeout_secs: u64 = match args.flag("timeout") {
        Some(v) => v.parse().map_err(|_| CliError::usage(format!("invalid --timeout {v:?}")))?,
        None => 300,
    };
    if timeout_secs == 0 {
        return Err(CliError::usage("--timeout must be at least 1"));
    }
    let (cfg, _) = load_config(home)?;
    let agent = match args.flag("agent") {
        Some(id) => cfg.agent(id).ok_or_else(|| {
            CliError::runtime(format!(
                "unknown agent {id:?} (roster: {})",
                cfg.agents.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join(", ")
            ))
        })?,
        None => cfg
            .coordinator()
            .or_else(|| cfg.agents.first())
            .ok_or_else(|| CliError::runtime("no agents configured"))?,
    }
    .clone();
    // Resolve the engine chain; unknown names are reported, not guessed.
    let mut kinds: Vec<EngineKind> = Vec::new();
    for name in agent.engine_chain() {
        match engine_kind(name) {
            Some(k) => {
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            None => println!("engine {name:?}: no LOCUS adapter — skipped (unavailable)"),
        }
    }
    if kinds.is_empty() {
        return Err(CliError::runtime(format!(
            "agent {} has no usable engine in chain {:?}",
            agent.id,
            agent.engine_chain()
        )));
    }
    println!(
        "launching {} ({}) via chain: {}",
        agent.name,
        agent.id,
        kinds.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(" -> ")
    );
    if headless {
        let prompt = prompt.unwrap();
        let checkpoint = EngineCheckpoint::new(format!("locus-launch-{}-{}", agent.id, now_unix()))
            .with_note("pre-launch checkpoint marker (no snapshot taken by CLI)");
        println!(
            "checkpoint: {} ({})",
            checkpoint.id, checkpoint.note
        );
        let model = agent.model.clone();
        let outcome = FallbackChain::new(kinds).run_with_fallback(checkpoint, |kind, _cp| {
            let adapter = adapter_for(kind);
            if kind == EngineKind::ExternalApi {
                return AttemptOutcome::FailedBeforeSideEffects {
                    error: "api engine is a stub (no HTTP client); not spawned".into(),
                };
            }
            let caps = adapter.probe();
            if !caps.installed {
                return AttemptOutcome::FailedBeforeSideEffects {
                    error: format!("{} not installed", kind.as_str()),
                };
            }
            let opts = HeadlessOpts {
                model: model.clone(),
                dangerously_skip_permissions: false,
                ..HeadlessOpts::default()
            };
            let spec = match adapter.build_headless_command(&prompt, &opts) {
                Some(s) => s,
                None => {
                    return AttemptOutcome::FailedBeforeSideEffects {
                        error: format!("{} headless unsupported/unknown", kind.as_str()),
                    }
                }
            };
            for note in &spec.notes {
                println!("note [{}]: {note}", kind.as_str());
            }
            println!("running: {} {}", spec.program, spec.args.join(" "));
            let run_opts = RunOptions {
                timeout: Duration::from_secs(timeout_secs),
                max_output_bytes: 1024 * 1024,
            };
            match run_command_spec(&spec, &run_opts) {
                Ok(out) if out.success() => AttemptOutcome::Success(out),
                Ok(out) => AttemptOutcome::SideEffectsStarted {
                    error: format!(
                        "{} exited {:?}{}; output:\n{}{}",
                        kind.as_str(),
                        out.status_code,
                        if out.timed_out { " (timed out, killed)" } else { "" },
                        out.stdout_lossy(),
                        out.stderr_lossy()
                    ),
                },
                Err(e) => AttemptOutcome::FailedBeforeSideEffects {
                    error: format!("spawn {}: {e}", spec.program),
                },
            }
        });
        match outcome {
            FallbackOutcome::Success { engine, value, attempts, checkpoint } => {
                print!("{}", value.stdout_lossy());
                let err = value.stderr_lossy();
                if !err.trim().is_empty() {
                    eprint!("{err}");
                }
                println!(
                    "\n[{} finished ok after {attempts} attempt(s); checkpoint {}]",
                    engine.as_str(),
                    checkpoint.id
                );
                Ok(())
            }
            FallbackOutcome::Exhausted { errors, attempts, checkpoint } => {
                for (engine, error) in &errors {
                    println!("  {}: {error}", engine.as_str());
                }
                Err(CliError::runtime(format!(
                    "all engines unavailable before side effects ({attempts} attempts, checkpoint {})",
                    checkpoint.id
                )))
            }
            FallbackOutcome::NeedsRecovery { engine, error, checkpoint, .. } => Err(
                CliError::runtime(format!(
                    "{} failed after side effects may have started; NOT retrying on another engine. checkpoint {}.\n{error}",
                    engine.as_str(),
                    checkpoint.id
                )),
            ),
            FallbackOutcome::EmptyChain { .. } => {
                Err(CliError::runtime("empty engine chain"))
            }
        }
    } else {
        // Interactive: probe in chain order, spawn inheriting stdio.
        let mut last_error = String::new();
        for kind in &kinds {
            if *kind == EngineKind::ExternalApi {
                println!("api: no interactive TUI (stub) — trying fallback");
                last_error = "api engine has no interactive mode".into();
                continue;
            }
            let adapter = adapter_for(*kind);
            let caps = adapter.probe();
            if !caps.installed {
                println!("{}: unavailable (not installed) — trying fallback", kind.as_str());
                last_error = format!("{} not installed", kind.as_str());
                continue;
            }
            let params = LaunchParams {
                model: agent.model.clone(),
                initial_prompt: prompt.clone(),
                dangerously_skip_permissions: false,
                ..LaunchParams::default()
            };
            let spec = adapter.build_interactive_command(&params);
            for note in &spec.notes {
                println!("note [{}]: {note}", kind.as_str());
            }
            println!("command: {} {}", spec.program, spec.args.join(" "));
            let mut cmd = std::process::Command::new(&spec.program);
            cmd.args(&spec.args).envs(spec.env.iter().cloned());
            if let Some(cwd) = &spec.cwd {
                cmd.current_dir(cwd);
            }
            match cmd.status() {
                Ok(status) => {
                    println!("[{} exited: {status}]", kind.as_str());
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(CliError::runtime(format!(
                            "{} exited with {status}",
                            kind.as_str()
                        )))
                    };
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    println!("{}: binary vanished ({e}) — trying fallback", kind.as_str());
                    last_error = e.to_string();
                    continue;
                }
                Err(e) => return Err(io_err(&format!("spawn {}", spec.program), e)),
            }
        }
        Err(CliError::runtime(format!(
            "no engine in chain could launch agent {}: {last_error}",
            agent.id
        )))
    }
}

fn cmd_state(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus state\n\nRewrite state.json from config + tasks + inbox + memory counts.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("state takes no arguments"));
    }
    let (cfg, _) = load_config(home)?;
    write_state(home, &cfg)?;
    println!(
        "state.json written: {} (updated_at {})",
        home.join("state.json").display(),
        iso8601_utc(now_unix())
    );
    Ok(())
}

// ---------------------------------------------------------------- main / help

const TOP_HELP: &str = "\
locus — LOCUS personal AI agent harness

usage: locus [--home DIR] <command> [args]
       (home also from $LOCUS_HOME, default ~/.locus)

commands:
  init [--home DIR]     create home, config, memory.db, state.json
  doctor                probe config/memory/engines/Herdr/age/gh
  agents                roster with role/engine/fallback/status
  status [--oneline]    worker/task/inbox status
  task add|list|done|cancel
  inbox list|add|resolve
  memory add|search|export-core|backup|restore|consolidate
  board | kanban        task views grouped by state
  summary               real counts; tokens unavailable
  github [--repo o/n]   PRs/issues via gh
  launch [--agent ID] [--headless --prompt P]
  state                 rewrite state.json snapshot
  version

`locus <command> --help` for details. Exit codes: 0 ok, 1 failure, 2 usage.";

fn run(argv: &[String]) -> CliResult<()> {
    let mut rest: Vec<String> = argv.to_vec();
    // Global --home before the command.
    let mut explicit_home: Option<String> = None;
    while rest.len() >= 2 && rest[0] == "--home" {
        explicit_home = Some(rest[1].clone());
        rest.drain(0..2);
    }
    if let Some(first) = rest.first().cloned() {
        if let Some(v) = first.strip_prefix("--home=") {
            explicit_home = Some(v.to_string());
            rest.drain(0..1);
        }
    }
    let cmd = rest.first().map(|s| s.as_str()).unwrap_or("");
    let tail: Vec<String> = rest.iter().skip(1).cloned().collect();
    match cmd {
        "" | "--help" | "-h" | "help" => {
            if cmd == "help" && !tail.is_empty() {
                // `locus help task` == `locus task --help`
                let mut forwarded = vec![tail[0].clone(), "--help".to_string()];
                forwarded.extend(tail.iter().skip(1).cloned());
                return run(&forwarded);
            }
            println!("{TOP_HELP}");
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("locus {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "init" => {
            let args = parse_args(&tail, &["home"], &[])?;
            let home = resolve_home(args.flag("home").or(explicit_home.as_deref()))?;
            cmd_init(&home, &args)
        }
        "doctor" => cmd_doctor(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?),
        "agents" => cmd_agents(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?),
        "status" => cmd_status(
            &resolve_home(explicit_home.as_deref())?,
            &parse_args(&tail, &[], &["oneline"])?,
        ),
        "task" => cmd_task(&resolve_home(explicit_home.as_deref())?, &tail),
        "inbox" => cmd_inbox(&resolve_home(explicit_home.as_deref())?, &tail),
        "memory" => cmd_memory(&resolve_home(explicit_home.as_deref())?, &tail),
        "board" => cmd_board(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?, false),
        "kanban" => cmd_board(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?, true),
        "summary" => cmd_summary(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?),
        "github" => cmd_github(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &["repo"], &[])?),
        "launch" => cmd_launch(
            &resolve_home(explicit_home.as_deref())?,
            &parse_args(&tail, &["agent", "prompt", "timeout"], &["headless"])?,
        ),
        "state" => cmd_state(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?),
        other => Err(CliError::usage(format!(
            "unknown command {other:?}\n\n{TOP_HELP}"
        ))),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok(()) => ExitCode::from(0),
        Err(e) => {
            eprintln!("locus: {}", e.message);
            ExitCode::from(e.code)
        }
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn arg_parse_values_bools_and_errors() {
        let args = parse_args(
            &strings(&["hello", "world", "--assignee", "sweet", "--priority=high", "--pinned"]),
            &["assignee", "priority"],
            &["pinned"],
        )
        .unwrap();
        assert_eq!(args.positionals, strings(&["hello", "world"]));
        assert_eq!(args.flag("assignee"), Some("sweet"));
        assert_eq!(args.flag("priority"), Some("high"));
        assert!(args.has("pinned"));
        // Unknown flag / missing value / value on bool are usage errors.
        assert_eq!(parse_args(&strings(&["--nope"]), &[], &[]).unwrap_err().code, 2);
        assert_eq!(parse_args(&strings(&["--assignee"]), &["assignee"], &[]).unwrap_err().code, 2);
        assert_eq!(parse_args(&strings(&["--pinned=yes"]), &[], &["pinned"]).unwrap_err().code, 2);
        // `--` stops flag parsing.
        let args = parse_args(&strings(&["--", "--not-a-flag"]), &[], &[]).unwrap();
        assert_eq!(args.positionals, strings(&["--not-a-flag"]));
    }

    #[test]
    fn json_escape_and_roundtrip() {
        assert_eq!(json_escape("a\"b\\c\nd\te\u{1}"), "a\\\"b\\\\c\\nd\\te\\u0001");
        let parsed = parse_json(r#"{"a": [1, "x\"y", true, null], "b": {"c": -2.5}}"#).unwrap();
        assert_eq!(parsed.get("a").unwrap().as_arr().unwrap()[1].as_str(), Some("x\"y"));
        assert_eq!(
            parsed.get("b").unwrap().get("c").unwrap().as_num(),
            Some(-2.5)
        );
        assert!(parse_json("{nope").is_none());
    }

    #[test]
    fn iso8601_known_timestamps() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso8601_utc(1_700_000_000), "2023-11-14T22:13:20+00:00");
        assert_eq!(iso8601_utc(951_782_400), "2000-02-29T00:00:00+00:00");
        assert_eq!(parse_iso8601("2023-11-14T22:13:20+00:00"), Some(1_700_000_000));
        assert_eq!(parse_iso8601("2023-11-15T05:13:20+07:00"), Some(1_700_000_000));
        assert_eq!(parse_iso8601("2023-11-14T22:13:20Z"), Some(1_700_000_000));
        assert_eq!(parse_iso8601("garbage"), None);
    }

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "locus-cli-test-{}-{tag}-{}",
            std::process::id(),
            now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn task_and_inbox_persistence_roundtrip() {
        let home = temp_home("roundtrip");
        let cfg = Config::default_locus();
        let mut task = Task::new("t-1", "Judul \"penting\" \\ test").with_assignee("sweet");
        task.priority = Priority::High;
        task.created_seq = 1;
        let records = vec![TaskRecord {
            task,
            status: "todo".into(),
            summary: String::new(),
            updated_at: iso8601_utc(1_700_000_000),
        }];
        save_tasks(&home, &records).unwrap();
        let loaded = load_tasks(&home, &cfg).unwrap();
        assert_eq!(loaded, records);

        let inbox = vec![InboxRecord {
            id: "i-1".into(),
            title: "Approve push?".into(),
            kind: "approval".into(),
            status: "pending".into(),
            agent_id: Some("michie".into()),
            summary: "line1\nline2".into(),
            created_at: iso8601_utc(1_700_000_000),
        }];
        save_inbox(&home, &inbox).unwrap();
        assert_eq!(load_inbox(&home).unwrap(), inbox);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn state_json_schema_fields() {
        let cfg = Config::default_locus();
        let text = render_state(&cfg, &[], &[], None, 1_700_000_000);
        let json = parse_json(&text).expect("state.json must be valid JSON");
        assert_eq!(json.get("schema_version").unwrap().as_num(), Some(1.0));
        assert_eq!(
            json.get("updated_at").unwrap().as_str(),
            Some("2023-11-14T22:13:20+00:00")
        );
        assert_eq!(json.get("selected_agent_id").unwrap().as_str(), Some("michie"));
        let agents = json.get("agents").unwrap().as_arr().unwrap();
        assert_eq!(agents.len(), 5);
        assert_eq!(agents[0].get("status").unwrap().as_str(), Some("idle"));
        let usage = json.get("usage").unwrap();
        assert_eq!(usage.get("workers_active").unwrap().as_num(), Some(0.0));
        assert_eq!(usage.get("workers_limit").unwrap().as_num(), Some(2.0));
        // No fabricated metrics.
        assert!(usage.get("tokens_total").is_none());
        assert!(usage.get("cost_usd").is_none());
    }

    #[test]
    fn example_config_parses_with_meaningful_approvals() {
        let text = include_str!("../../../config/locus.example.toml");
        let cfg = Config::from_toml_str(text).expect("example config must parse");
        assert_eq!(cfg.max_concurrent_workers, 2);
        assert_eq!(cfg.memory.core_tokens, 2048);
        assert_eq!(cfg.memory.retrieved_tokens, 4096);
        assert_eq!(cfg.agents.len(), 5);
        assert_eq!(cfg.coordinator().unwrap().id, "michie");
        assert_eq!(cfg.agent("sweet").unwrap().fallback_engines, vec!["opencode"]);
        assert_eq!(
            cfg.agent("michie").unwrap().mcp_servers,
            vec!["filesystem", "github"]
        );
        // Every require_for_* = true gate is present (10 sensitive kinds).
        assert_eq!(cfg.approvals.require_approval.len(), 10);
    }
}
