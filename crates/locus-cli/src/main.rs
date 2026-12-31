//! locus — LOCUS command-line entry point.
//!
//! Hand-rolled arg parsing, JSON writing, and ISO-8601 time formatting:
//! zero dependencies beyond locus-core / locus-memory / locus-engine.
//! Exit codes: 0 success, 1 runtime failure / unavailable, 2 usage error.
//!
//! State under `$LOCUS_HOME` (default `~/.locus`): `config.toml`
//! (never overwritten by init), `memory.db` (locus-memory SQLite),
//! `tasks.toml` / `inbox.toml` (`[[tasks]]` / `[[inbox]]` tables;
//! loading is O(n) and tolerant of an over-cap in_progress count so
//! list/done/cancel can self-repair, while add/start enforce the
//! duplicate, dependency, and cap rules),
//! and `state.json` (Herdr mods snapshot, schema_version 1, atomic
//! tmp+rename after every mutation). `github.json` caches the last
//! `locus github` snapshot (real `gh` CLI data or a classified
//! failure); `state.json` embeds that cache and never touches the
//! network itself. Token/cost fields are omitted (= unavailable)
//! until an engine reports them; never fabricated.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use locus_core::{
    parse_toml, ActionKind, ApprovalGrant, ApprovalPolicy, Checkpoint, Config,
    normalize_title, Decision, LifecycleState, Priority, Task, TomlValue,
};
use locus_engine::{
    adapter_for, probe_all, run_api_turn, run_command_spec, run_command_spec_interactive,
    run_program, ApiConfig, AttemptOutcome, Checkpoint as EngineCheckpoint, EngineKind,
    FallbackChain, FallbackOutcome, HeadlessOpts, LaunchParams, ProcessOutput, RunOptions,
    SandboxPreference, DEFAULT_PROBE_TIMEOUT,
};
use locus_memory::{MemoryStore, NewEntry, Trust};

mod approvalcli;
mod coord;
mod mcpcli;
mod verify;
mod worktree;
mod memlaunch;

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

/// Strip ANSI escape sequences and control characters from text
/// printed to the terminal (QA-SEC-12): task/inbox/memory titles
/// and agent names are data, possibly written by an agent or pasted
/// from outside, and must not move the cursor, recolour, or set the
/// window title (OSC) of the user's terminal. CSI (`ESC [ ... x`),
/// OSC (`ESC ] ... BEL|ESC \\`), and other ESC sequences are
/// dropped whole; remaining C0/C1 controls become spaces.
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    // CSI: parameter/intermediate bytes, then final @..=~
                    for n in chars.by_ref() {
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // OSC: until BEL or ESC \
                    let mut prev = '\0';
                    for n in chars.by_ref() {
                        if n == '\u{7}' || (prev == '\u{1b}' && n == '\\') {
                            break;
                        }
                        prev = n;
                    }
                }
                Some(_) | None => {}
            },
            c if (c as u32) < 0x20 || (0x7f..0xa0).contains(&(c as u32)) => out.push(' '),
            c => out.push(c),
        }
    }
    out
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
    fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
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
            if args.values.insert(name.to_string(), v).is_some() {
                return Err(CliError::usage(format!(
                    "--{name} given more than once"
                )));
            }
        } else {
            return Err(CliError::usage(format!("unknown flag --{name}")));
        }
    }
    Ok(args)
}

/// Exactly one positional (an id/path); extras are a usage error,
/// never silently ignored (QA-AG-02: `task done t-1 t-999` used to
/// complete t-1 and claim success).
fn one_positional(args: &Args, what: &str) -> CliResult<String> {
    match args.positionals.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(CliError::usage(format!("{what} requires <id>"))),
        _ => Err(CliError::usage(format!(
            "{what} takes exactly one argument, got {}",
            args.positionals.len()
        ))),
    }
}

// ---------------------------------------------------------------- home / config

fn resolve_home(explicit: Option<&str>) -> CliResult<PathBuf> {
    let home = if let Some(h) = explicit.filter(|h| !h.trim().is_empty()) {
        PathBuf::from(h)
    } else if let Ok(h) = std::env::var("LOCUS_HOME") {
        if h.trim().is_empty() {
            // Empty LOCUS_HOME means unset, not "current directory".
            return resolve_home_default();
        }
        PathBuf::from(h)
    } else {
        return resolve_home_default();
    };
    check_home_dir(&home)?;
    Ok(home)
}

fn resolve_home_default() -> CliResult<PathBuf> {
    // HOME on unix/Git-Bash; USERPROFILE for a native Windows process.
    match std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        Ok(h) if !h.is_empty() => {
            let home = PathBuf::from(h).join(".locus");
            check_home_dir(&home)?;
            Ok(home)
        }
        _ => Err(CliError::runtime(
            "cannot determine LOCUS home: set LOCUS_HOME or HOME (or pass --home to init)",
        )),
    }
}

/// A home path that exists as a regular file is a hard error, not an
/// empty workspace (QA-AG-06: `status` used to report 0 tasks, exit 0).
fn check_home_dir(home: &Path) -> CliResult<()> {
    if home.exists() && !home.is_dir() {
        return Err(CliError::runtime(format!(
            "LOCUS home {} exists and is not a directory",
            home.display()
        )));
    }
    Ok(())
}

fn ensure_home(home: &Path) -> CliResult<()> {
    std::fs::create_dir_all(home).map_err(|e| io_err(&format!("create {}", home.display()), e))?;
    // QA-SEC-11: the home holds config, tasks, and the memory DB;
    // keep it owner-only on Unix. Best-effort: a pre-existing home
    // owned by someone else must not make every command fail here.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Best-effort owner-only permissions for a sensitive file
/// (QA-SEC-11: memory DB, safety backups; atomic_write creates its
/// files 0600 from the start).
/// True when the path exists and has no write permission bits
/// (QA-REL-06 read-only home). Permission bits, not a write probe:
/// probing would mutate the very thing being checked.
fn path_readonly(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o222 == 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path)
            .map(|m| m.permissions().readonly())
            .unwrap_or(false)
    }
}

fn restrict_file_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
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
    // QA-REL-08: a 0-byte / comment-only config.toml used to parse
    // as the full default roster silently (truncated write looks
    // like a deliberate roster). Refuse it explicitly; a missing
    // config still defaults, and says so in the source string.
    if text
        .lines()
        .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
    {
        return Err(CliError::runtime(format!(
            "{} is empty ({} bytes, no settings); refusing to silently use the default roster —              restore the config, or delete the file and run `locus init`",
            path.display(),
            text.len()
        )));
    }
    let cfg = Config::from_toml_str(&text)
        .map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    Ok((cfg, path.display().to_string()))
}

/// Interprocess lock for mutating commands (task/inbox/memory/state).
/// Without it, concurrent `locus task add` processes read-modify-write
/// tasks.toml and silently lose updates (wave2 hardening: 20 parallel
/// adds -> 9 tasks). Held for the command's duration; most holders
/// are short, but some (worktree create/merge/remove, whose snapshot
/// copy/hash can reach 256MiB) legitimately hold it far longer than
/// any fixed age threshold, so a parseable lock is never age-broken
/// (see the Windows rules below). Waiters give up after 10s with a
/// clear error rather than corrupting state.
///
/// Unix: `flock(LOCK_EX|LOCK_NB)` on `<home>/.locus.lock`, declared
/// directly against libc like locus-engine's `kill`/`setsid` (zero new
/// dependencies). The kernel releases the lock when the holder's fd
/// closes — including kill -9 — so a crashed holder can never wedge
/// later commands, whatever state its pid is in (dead, zombie awaiting
/// reap, or already reused by an unrelated process). This replaces the
/// old create_new + dead-pid check, which only knew how to test pid
/// liveness on Linux (`/proc`) and Windows (`tasklist`): on macOS a
/// killed holder's lock was only breakable via the 30s mtime stale
/// window, but waiters gave up after 10s, so the next command always
/// failed. The lock file itself is deliberately NOT unlinked on drop:
/// unlinking would let a waiter flock the unlinked inode while a new
/// opener flocks a fresh inode at the same path, silently breaking
/// exclusion. It persists between runs holding the last holder's pid
/// (diagnostics only; liveness is never inferred from it on Unix).
///
/// Non-Unix (Windows): create_new spinlock — atomic file creation
/// is the lock. The holder immediately writes `"<pid> <token>"`
/// (token unique per acquisition, so pid reuse cannot make two
/// holders' contents equal). A lock with a parseable pid is broken
/// ONLY when that pid is proven dead via `tasklist` (checked only
/// on contention) — never by age, however old: a live holder may
/// be mid-snapshot for minutes, and an inconclusive `tasklist`
/// (spawn failure, nonzero exit, unparseable output) means wait,
/// not break. A wedged holder whose pid stays alive therefore
/// needs manual lock-file removal; the waiter timeout error says
/// so. Only empty/garbage content keeps an age rule (older than
/// 2s: the holder writes its pid immediately after create_new).
/// Breaking uses atomic claim-by-rename (see [`claim_stale_lock`]),
/// never a bare `remove_file` of the lock path: two contenders
/// that both judged the same lock stale used to race remove-then-
/// create, and the loser could delete the winner's freshly
/// created live lock. Claim-by-rename narrows that race window but
/// does not eliminate it (see [`StaleClaim::RestoredMismatch`]).
/// Drop likewise only removes the file if its token is still ours.
struct HomeLock {
    #[cfg(unix)]
    _file: std::fs::File,
    #[cfg(not(unix))]
    path: PathBuf,
    #[cfg(not(unix))]
    token: String,
}

#[cfg(not(unix))]
impl Drop for HomeLock {
    fn drop(&mut self) {
        release_lock_file(&self.path, &self.token);
    }
}

fn acquire_home_lock(home: &Path) -> CliResult<HomeLock> {
    std::fs::create_dir_all(home).map_err(|e| io_err(&format!("create {}", home.display()), e))?;
    let path = home.join(".locus.lock");
    #[cfg(unix)]
    {
        acquire_home_lock_unix(&path)
    }
    #[cfg(not(unix))]
    {
        acquire_home_lock_create_new(&path)
    }
}

/// fd lock dan path lock menunjuk inode yang sama (bukan symlink,
/// bukan inode yatim hasil unlink+recreate)?
#[cfg(unix)]
fn lock_inode_matches(file: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (file.metadata(), std::fs::symlink_metadata(path)) {
        (Ok(a), Ok(b)) => !b.file_type().is_symlink() && a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(unix)]
fn acquire_home_lock_unix(path: &Path) -> CliResult<HomeLock> {
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::io::AsRawFd;

    // SAFETY: flock is a plain libc call on an fd we own; LOCK_EX /
    // LOCK_NB values (2 / 4) are the same on Linux, macOS, and the
    // BSDs. std opens files O_CLOEXEC, so children cannot inherit and
    // accidentally extend the lock.
    extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;

    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(CliError::runtime(format!(
            "lock file {} is a symlink; remove it (refusing to follow)",
            path.display()
        )));
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    // Inode replacement: file lock bisa di-unlink+diganti (atau
    // symlink ditanam) selagi kita menunggu/membuka; flock pada
    // inode yatim tidak mengecualikan pembuka inode baru di path
    // yang sama. Sesudah flock berhasil, verifikasi dev+ino fd ==
    // dev+ino path (symlink_metadata: symlink di path = mismatch);
    // mismatch -> lepas, buka ulang path yang sekarang.
    'open: loop {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| io_err(&format!("open {}", path.display()), e))?;
    loop {
        if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
            let same_inode = lock_inode_matches(&file, path);
            if !same_inode {
                if std::time::Instant::now() >= deadline {
                    return Err(CliError::runtime(format!(
                        "lock file {} terus diganti inode-nya; menolak lanjut tanpa eksklusi",
                        path.display()
                    )));
                }
                drop(file);
                std::thread::sleep(Duration::from_millis(10));
                continue 'open;
            }
            // Record holder pid for the waiter error message / manual
            // inspection. Best-effort: the flock, not this, is the lock.
            let _ = file.set_len(0);
            let _ = file.seek(SeekFrom::Start(0));
            let _ = writeln!(file, "{}", std::process::id());
            return Ok(HomeLock { _file: file });
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::WouldBlock {
            return Err(io_err(&format!("flock {}", path.display()), e));
        }
        if std::time::Instant::now() >= deadline {
            let holder = std::fs::read_to_string(path)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .map(|pid| format!(" (holder pid {pid})"))
                .unwrap_or_default();
            return Err(CliError::runtime(format!(
                "another locus process holds {}{holder} (waited 10s)",
                path.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    }
}

/// Liveness of the pid named in a lock file, as far as a contender
/// can tell. Only `Dead` ever justifies breaking a parseable lock.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PidState {
    Alive,
    Dead,
    /// Liveness check unavailable or its output unusable (spawn
    /// failure, nonzero exit, unexpected shape): wait, never break.
    Inconclusive,
    /// The lock names our own pid but a token we do not hold:
    /// another thread/instance in this same process holds it.
    /// Alive by construction; never break it as "pid reuse".
    OwnPid,
}

/// Fields of one `tasklist /FO CSV` line: every field is quoted,
/// a quote inside a field is doubled, and fields may contain
/// commas (image names do). `None` on any malformed quoting.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn tasklist_csv_fields(line: &str) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        if chars.next()? != '"' {
            return None;
        }
        let mut field = String::new();
        loop {
            match chars.next()? {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => break,
                c => field.push(c),
            }
        }
        fields.push(field);
        match chars.next() {
            None => return Some(fields),
            Some(',') => {}
            Some(_) => return None,
        }
    }
}

/// Judge `tasklist /FI "PID eq <pid>" /FO CSV /NH` output. Pure so
/// the fixtures unit-test on any OS; the caller passes the exit
/// status in. A failed run is `Inconclusive` even with empty
/// stdout — that used to read as "holder dead" and break live
/// locks. On success, `Alive` requires a CSV row whose SECOND
/// field (the PID column) is exactly `pid`: the image name or
/// session columns containing those digits prove nothing. `Dead`
/// requires success with no CSV row at all (the localized
/// "INFO: No tasks are running..." line, or empty output); a
/// well-formed row for a different pid, or a malformed quoted
/// line, is output we do not understand, hence `Inconclusive`.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn tasklist_pid_state(success: bool, output: &str, pid: u32) -> PidState {
    if !success {
        return PidState::Inconclusive;
    }
    let mut saw_row = false;
    for line in output.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !line.starts_with('"') {
            continue; // INFO no-tasks line (any locale)
        }
        let Some(fields) = tasklist_csv_fields(line) else {
            return PidState::Inconclusive;
        };
        let Some(row_pid) = fields.get(1).and_then(|f| f.trim().parse::<u32>().ok()) else {
            return PidState::Inconclusive;
        };
        if row_pid == pid {
            return PidState::Alive;
        }
        saw_row = true;
    }
    if saw_row {
        PidState::Inconclusive
    } else {
        PidState::Dead
    }
}

/// Where to find tasklist. A bare name goes through CreateProcess
/// search order, which includes the current directory — a planted
/// `tasklist.exe` in a repo cwd would run as us and could report
/// any holder dead. Prefer `%SystemRoot%\System32\tasklist.exe`
/// when SystemRoot is set; bare name only as fallback.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn tasklist_program(system_root: Option<&str>) -> PathBuf {
    match system_root.map(str::trim).filter(|r| !r.is_empty()) {
        Some(root) => Path::new(root).join("System32").join("tasklist.exe"),
        None => PathBuf::from("tasklist"),
    }
}

/// Holder pid from lock content `"<pid> <token>"` (legacy files
/// hold just `"<pid>"`). First whitespace-separated token only.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn lock_holder_pid(content: &str) -> Option<u32> {
    content.split_whitespace().next()?.parse().ok()
}

/// Acquisition token from lock content `"<pid> <token>"`, if any.
/// Legacy pid-only files have none.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn lock_token(content: &str) -> Option<&str> {
    content.split_whitespace().nth(1)
}

/// Unique-per-acquisition token: pid + wall-clock nanos + process
/// counter. Two holders (even with a reused pid) never write the
/// same content, which is what makes the claim-verify and
/// drop-ownership checks below meaningful.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn new_lock_token() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    format!("{}-{nanos}-{seq}", std::process::id())
}

/// May a contender break this lock? Pure decision over exactly
/// what the contender observed, unit-tested exhaustively.
///
/// - Parseable pid: break ONLY on proven `Dead`. Age never
///   breaks it — holders legitimately run minutes (worktree
///   snapshot copy/hash), so the old 30s age rule claimed live
///   locks. `Alive`, `Inconclusive`, and `OwnPid` all wait; a
///   wedged-but-alive holder is a manual-removal case (the
///   waiter timeout error says so), not a stale-break case.
/// - Empty/unparseable content older than 2s: stale. The holder
///   writes its pid immediately after create_new, so content
///   still missing after 2s means it was killed between create
///   and write (or the file is garbage). `pid_state` is
///   meaningless here (no pid to check) and ignored.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn lock_is_stale(content: Option<&str>, age: Duration, pid_state: PidState) -> bool {
    match content.and_then(lock_holder_pid) {
        Some(_) => pid_state == PidState::Dead,
        None => age > Duration::from_secs(2),
    }
}

/// What a contender observed when it judged a lock stale. The
/// claim is only valid for exactly this file: same content AND
/// same mtime. Content alone is not enough — an empty stale lock
/// and a fresh lock whose holder has not written its pid yet both
/// read as `""`, but the fresh one's mtime is seconds newer (the
/// empty lock was only judged stale past the 2s window).
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
#[derive(Debug, Clone, PartialEq, Eq)]
struct LockSnapshot {
    content: Option<String>,
    modified: Option<SystemTime>,
}

#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn lock_snapshot(path: &Path) -> LockSnapshot {
    LockSnapshot {
        content: std::fs::read_to_string(path).ok(),
        modified: std::fs::metadata(path).and_then(|m| m.modified()).ok(),
    }
}

#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
#[derive(Debug, PartialEq, Eq)]
enum StaleClaim {
    /// We atomically renamed the judged-stale file away and
    /// verified it is the same file; it is deleted. Retry
    /// create_new.
    Claimed,
    /// Someone else claimed/removed it first (rename found
    /// nothing, or a transient sharing violation). Retry the
    /// whole acquire loop; the winner may already hold a fresh
    /// lock, which we must then simply wait on.
    LostRace,
    /// We renamed a *different* file than the one judged stale —
    /// a fresh live lock created after our judgment (the old
    /// remove_file race deleted exactly this file). Restore is
    /// hard-link only, so an occupant is never overwritten; but
    /// if a third lock already occupied the path (or hard links
    /// are unsupported), the displaced file was deleted and that
    /// holder's exclusion is broken — it may still be working
    /// while the occupant also holds the lock, though its drop
    /// token-check will not delete the occupant. So claim-by-
    /// rename narrows the stale-break race to this
    /// displaced-holder-plus-third-entrant window; it does not
    /// eliminate it. Retry the acquire loop and wait on whoever
    /// holds the path now.
    RestoredMismatch,
}

/// Atomically claim a lock judged stale, by renaming it to a
/// unique sibling name. Rename is atomic: of N contenders that
/// all judged the same lock stale, exactly one rename succeeds;
/// the rest get NotFound (the winner then creates its fresh lock
/// at the path — a loser's rename, if it runs after that, grabs
/// the fresh lock instead, which the snapshot verification below
/// catches and tries to restore). This replaces the old
/// `remove_file(path)` stale-break, where a slow contender could
/// delete the winner's live lock outright and a third process
/// could then enter concurrently with the winner. The window is
/// narrowed, not eliminated: see [`StaleClaim::RestoredMismatch`]
/// for the displaced-holder-plus-third-entrant case.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn claim_stale_lock(path: &Path, judged: &LockSnapshot) -> StaleClaim {
    let claim_path = path.with_extension(format!("stale.{}", new_lock_token()));
    if std::fs::rename(path, &claim_path).is_err() {
        // NotFound: another contender claimed it (or the holder
        // dropped it). Sharing violation: a handle is open on it
        // (e.g. the fresh holder still writing its pid). Either
        // way we did not claim anything; retry from the top.
        return StaleClaim::LostRace;
    }
    if &lock_snapshot(&claim_path) == judged {
        let _ = std::fs::remove_file(&claim_path);
        return StaleClaim::Claimed;
    }
    // Mismatch: we grabbed a different (fresh) lock. Restore it
    // by hard_link ONLY: hard_link fails atomically if `path` is
    // occupied, so it can never overwrite an occupant. There is
    // deliberately no `!path.exists() && rename` fallback — an
    // occupant created between that check and the rename would
    // be silently replaced (rename overwrites on both Windows
    // MOVEFILE_REPLACE_EXISTING and Unix). If hard_link fails
    // (path occupied by a third lock, or hard links unsupported
    // on this filesystem), the displaced file is deleted rather
    // than clobbering anyone; that holder's exclusion is broken
    // (see StaleClaim::RestoredMismatch), but no live occupant
    // is ever overwritten. On success the claim name is a second
    // link to the restored file; removing it leaves `path`.
    let _ = std::fs::hard_link(&claim_path, path);
    let _ = std::fs::remove_file(&claim_path);
    StaleClaim::RestoredMismatch
}

/// Remove a create_new lock/slot file only if `is_ours` accepts
/// its content, via claim-by-rename: a bare read-then-remove
/// could delete a fresh holder's file if we were stale-broken /
/// manually deleted and replaced between the read and the
/// remove. A displaced file that is not ours is restored by
/// hard_link only — never a check-then-rename, which could
/// overwrite an occupant created in between; if hard_link fails
/// (occupied, or unsupported) the displaced file is deleted
/// instead of clobbering the occupant, at the cost of that
/// holder's exclusion. Returns true if our file was removed.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock/slot non-Unix
fn release_owned_file(path: &Path, is_ours: impl Fn(&str) -> bool) -> bool {
    let claim_path = path.with_extension(format!("stale.{}", new_lock_token()));
    if std::fs::rename(path, &claim_path).is_err() {
        return false; // already gone / claimed by a contender
    }
    let ours = std::fs::read_to_string(&claim_path)
        .map(|text| is_ours(&text))
        .unwrap_or(false);
    if ours {
        let _ = std::fs::remove_file(&claim_path);
        return true;
    }
    let _ = std::fs::hard_link(&claim_path, path);
    let _ = std::fs::remove_file(&claim_path);
    false
}

/// Home-lock drop: ours iff the token matches. A file with no
/// token (legacy/manual) is never removed by us — we always
/// write one.
#[cfg_attr(unix, allow(dead_code))] // dipakai lock non-Unix
fn release_lock_file(path: &Path, token: &str) -> bool {
    release_owned_file(path, |text| lock_token(text) == Some(token))
}

#[cfg(not(unix))]
fn acquire_home_lock_create_new(path: &Path) -> CliResult<HomeLock> {
    let started = std::time::Instant::now();
    let deadline = started + Duration::from_secs(10);
    // tasklist is a process spawn; throttle liveness checks so
    // genuine contention does not spawn one every 10ms.
    let mut last_liveness_check: Option<std::time::Instant> = None;
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut f) => {
                use std::io::Write;
                // Pid + unique token, written immediately: the
                // token is our ownership proof for drop and the
                // contenders' claim verification.
                let token = new_lock_token();
                let _ = writeln!(f, "{} {token}", std::process::id());
                return Ok(HomeLock {
                    path: path.to_path_buf(),
                    token,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Snapshot exactly what we judge: the stale claim
                // below only deletes the file if it still matches
                // this snapshot after the atomic rename.
                let snapshot = lock_snapshot(path);
                let content = snapshot.content.clone();
                let age = snapshot
                    .modified
                    .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
                    .unwrap_or_default();
                // Liveness of the holder pid, for the pure stale
                // decision below. Parseable pid: only proven-dead
                // breaks it, at any age (holders legitimately run
                // minutes mid-snapshot). Our own pid means another
                // thread/instance in this process holds it — alive,
                // never "reused dead pid". Windows: tasklist CSV
                // (only on contention, at most every 500ms; between
                // checks, and on any spawn/exit/output failure, the
                // state is Inconclusive = wait). Other non-Unix
                // OSes have no liveness check: Inconclusive, so a
                // parseable lock there is manual-removal only.
                // Empty/garbage content has no pid to check; the
                // decision's 2s age rule covers it.
                let holder_pid = content.as_deref().and_then(lock_holder_pid);
                let pid_state = match holder_pid {
                    None => PidState::Inconclusive,
                    Some(pid) if pid == std::process::id() => PidState::OwnPid,
                    Some(pid)
                        if last_liveness_check
                            .is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) =>
                    {
                        last_liveness_check = Some(std::time::Instant::now());
                        #[cfg(windows)]
                        {
                            let program = tasklist_program(
                                std::env::var("SystemRoot").ok().as_deref(),
                            );
                            std::process::Command::new(program)
                                .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
                                .output()
                                .map(|o| {
                                    tasklist_pid_state(
                                        o.status.success(),
                                        &String::from_utf8_lossy(&o.stdout),
                                        pid,
                                    )
                                })
                                .unwrap_or(PidState::Inconclusive)
                        }
                        #[cfg(not(windows))]
                        {
                            let _ = pid;
                            PidState::Inconclusive
                        }
                    }
                    Some(_) => PidState::Inconclusive,
                };
                if lock_is_stale(content.as_deref(), age, pid_state) {
                    if claim_stale_lock(path, &snapshot) != StaleClaim::Claimed {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    continue;
                }
                if std::time::Instant::now() >= deadline {
                    return Err(CliError::runtime(format!(
                        "another locus process holds {} (waited 10s); \
                         if no locus process is running, remove the lock \
                         file manually",
                        path.display()
                    )));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // Windows: after a stale claim deletes a dead holder's lock the
            // name can be delete-pending (a scanner/waiter still has
            // it open), so create_new gets ACCESS_DENIED instead of
            // AlreadyExists. That transient clears in well under
            // 2s; a permission error still present after 2s is real
            // (read-only home) and is reported as-is.
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    && started.elapsed() < Duration::from_secs(2) =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(io_err(&format!("create {}", path.display()), e)),
        }
    }
}

/// Rename, retrying briefly on Windows sharing violations
/// (ERROR_ACCESS_DENIED 5 / ERROR_SHARING_VIOLATION 32 while a
/// scanner/indexer holds the just-written destination open without
/// FILE_SHARE_DELETE). Same bounded 2s retry as locus-memory's
/// restore rename; a directory destination is a real error and is
/// never retried, and Unix stays a single attempt.
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5) | Some(32))
                    && !to.is_dir()
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Write `contents` to `path` via tmp+rename in the same directory.
///
/// QA-SEC-11: refuses to follow a symlinked target (a planted
/// symlink must not redirect tasks/config/state writes outside the
/// home), creates the tmp file with create_new + 0600 on Unix so a
/// pre-planted tmp symlink is never followed either, and uses a
/// unique tmp name. QA-REL-10: the tmp file is removed on every
/// error path, not just rename failure.
fn atomic_write(path: &Path, contents: &str) -> CliResult<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(CliError::runtime(format!(
                "refusing to write through symlink {} (remove the symlink or restore the real file)",
                path.display()
            )));
        }
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| io_err(&format!("create {}", parent.display()), e))?;
        }
    }
    static TMP_COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_extension(format!(
        "tmp.{}-{nanos}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let write_tmp = |tmp: &Path| -> CliResult<()> {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(tmp)
            .map_err(|e| io_err(&format!("write {}", tmp.display()), e))?;
        f.write_all(contents.as_bytes())
            .map_err(|e| io_err(&format!("write {}", tmp.display()), e))?;
        f.sync_all()
            .map_err(|e| io_err(&format!("sync {}", tmp.display()), e))?;
        Ok(())
    };
    if let Err(e) = write_tmp(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    rename_with_retry(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io_err(&format!("rename to {}", path.display()), e)
    })?;
    // Durability: fsync file sebelum rename tidak menjamin entri
    // direktori hasil rename selamat dari power loss; fsync parent
    // dir sesudah rename. Unix saja (Windows tidak punya padanan
    // portabel lewat std); kegagalan dilaporkan, bukan disembunyikan,
    // walau rename sudah terjadi.
    #[cfg(unix)]
    {
        let parent = path.parent().filter(|d| !d.as_os_str().is_empty());
        let dir = parent.unwrap_or_else(|| Path::new("."));
        let f = std::fs::File::open(dir)
            .map_err(|e| io_err(&format!("open dir {} untuk fsync", dir.display()), e))?;
        f.sync_all()
            .map_err(|e| io_err(&format!("fsync dir {}", dir.display()), e))?;
    }
    Ok(())
}

/// Locate a tool on PATH for doctor/`gh` checks. Delegates to
/// the engine's PATHEXT-aware resolution so doctor reports
/// exactly what probe/spawn would find on Windows (.com and
/// PATHEXT order included, empty PATH entries not treated as
/// cwd); see locus_engine::process::find_in_path.
fn which(name: &str) -> Option<PathBuf> {
    locus_engine::resolve_program(name)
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

fn toml_type_name(v: &TomlValue) -> &'static str {
    match v {
        TomlValue::String(_) => "string",
        TomlValue::Integer(_) => "integer",
        TomlValue::Bool(_) => "bool",
        TomlValue::Array(_) => "array",
        TomlValue::Table(_) => "table",
        TomlValue::ArrayOfTables(_) => "array of tables",
    }
}

/// String field yang, bila hadir, WAJIB string (QA-REV-05). Dulu tipe
/// salah (mis. `status = 42`) diam-diam jadi default/kosong, lalu save
/// berikutnya menimpa file dan data hilang tanpa error.
fn table_str(
    t: &BTreeMap<String, TomlValue>,
    key: &str,
    path: &Path,
    ctx: &str,
) -> CliResult<Option<String>> {
    match t.get(key) {
        None => Ok(None),
        Some(TomlValue::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(CliError::runtime(format!(
            "{}: corrupt: {ctx} field {key:?} must be a string, got {} — file left untouched; fix or move it aside",
            path.display(),
            toml_type_name(other)
        ))),
    }
}

/// Root `tasks`/`inbox` WAJIB array of tables bila hadir (QA-REV-05):
/// `tasks = "corrupt"` / `inbox = 42` dulu dianggap kosong, doctor ok,
/// dan `task add` menimpa file (data loss senyap).
fn root_tables<'a>(
    root: &'a BTreeMap<String, TomlValue>,
    key: &str,
    path: &Path,
) -> CliResult<Option<&'a Vec<BTreeMap<String, TomlValue>>>> {
    match root.get(key) {
        None => Ok(None),
        Some(TomlValue::ArrayOfTables(tables)) => Ok(Some(tables)),
        Some(other) => Err(CliError::runtime(format!(
            "{}: corrupt: {key:?} must be an array of tables ([[{key}]]), got {} — file left untouched; fix or move it aside",
            path.display(),
            toml_type_name(other)
        ))),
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

/// Load tasks.toml in O(n) (QA-PERF-01).
///
/// The old loader inserted every record into a TaskQueue, whose
/// duplicate check is a linear scan per insert: O(n^2) overall
/// (status took seconds at 10k tasks, add ~3 such loads). It also
/// rejected the whole file when more than `max_concurrent_workers`
/// tasks were in_progress, bricking every task command including
/// list/cancel — the very commands needed to repair it.
///
/// Now loading only rejects genuinely corrupt records (empty or
/// duplicate id, empty title, unknown status/priority, malformed
/// depends_on). Cap, duplicate-open, and dependency rules are
/// enforced where they belong: at `task add`, `task start`, and
/// `launch --task`. An over-cap file loads fine; start/launch
/// refuse to add another in_progress task until done/cancel brings
/// the count back under the cap.
fn load_tasks(home: &Path, _cfg: &Config) -> CliResult<Vec<TaskRecord>> {
    let path = home.join("tasks.toml");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root =
        parse_toml(&text).map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let mut records = Vec::new();
    if let Some(tables) = root_tables(&root, "tasks", &path)? {
        let mut seen_ids: std::collections::HashSet<String> =
            std::collections::HashSet::with_capacity(tables.len());
        for t in tables {
            let id = table_str(t, "id", &path, "task")?.unwrap_or_default();
            let ctx = format!("task {id:?}");
            let title = table_str(t, "title", &path, &ctx)?.unwrap_or_default();
            if id.trim().is_empty() {
                return Err(CliError::runtime(format!(
                    "{}: task with empty id",
                    path.display()
                )));
            }
            if title.trim().is_empty() {
                return Err(CliError::runtime(format!(
                    "{}: task {id:?} has empty title",
                    path.display()
                )));
            }
            if !seen_ids.insert(id.clone()) {
                return Err(CliError::runtime(format!(
                    "{}: duplicate task id {id:?}",
                    path.display()
                )));
            }
            let status = table_str(t, "status", &path, &ctx)?.unwrap_or_else(|| "todo".into());
            let state = lifecycle_for_status(&status).ok_or_else(|| {
                CliError::runtime(format!(
                    "{}: task {id:?} has unknown status {status:?}",
                    path.display()
                ))
            })?;
            let mut task = Task::new(id, title);
            task.assignee = table_str(t, "assignee", &path, &ctx)?.filter(|s| !s.is_empty());
            if let Some(p) = table_str(t, "priority", &path, &ctx)? {
                task.priority = Priority::parse(&p).ok_or_else(|| {
                    CliError::runtime(format!(
                        "{}: task {:?} has unknown priority {p:?}",
                        path.display(),
                        task.id
                    ))
                })?;
            }
            task.state = state;
            match t.get("created_seq") {
                None => {}
                Some(TomlValue::Integer(n)) => task.created_seq = (*n).max(0) as u64,
                Some(other) => {
                    return Err(CliError::runtime(format!(
                        "{}: corrupt: {ctx} field \"created_seq\" must be an integer, got {} — file left untouched",
                        path.display(),
                        toml_type_name(other)
                    )))
                }
            }
            // depends_on = ["t-1", "t-2"] (a bare string is tolerated
            // for hand-edited files); anything else is corrupt.
            match t.get("depends_on") {
                None => {}
                Some(TomlValue::String(one)) => {
                    if one.trim().is_empty() {
                        return Err(CliError::runtime(format!(
                            "{}: task {:?} has empty depends_on entry",
                            path.display(),
                            task.id
                        )));
                    }
                    task.depends_on = vec![one.clone()];
                }
                Some(TomlValue::Array(items)) => {
                    for item in items {
                        match item {
                            TomlValue::String(dep) if !dep.trim().is_empty() => {
                                if !task.depends_on.contains(dep) {
                                    task.depends_on.push(dep.clone());
                                }
                            }
                            _ => {
                                return Err(CliError::runtime(format!(
                                    "{}: task {:?} has malformed depends_on (expected array of task id strings)",
                                    path.display(),
                                    task.id
                                )))
                            }
                        }
                    }
                }
                Some(_) => {
                    return Err(CliError::runtime(format!(
                        "{}: task {:?} has malformed depends_on (expected array of task id strings)",
                        path.display(),
                        task.id
                    )))
                }
            }
            let summary = table_str(t, "summary", &path, &ctx)?.unwrap_or_default();
            if status == "done" {
                task.checkpoint = Some(Checkpoint::new(summary.clone(), "cli"));
                task.completed = true;
            }
            records.push(TaskRecord {
                task,
                status,
                summary,
                updated_at: table_str(t, "updated_at", &path, &ctx)?.unwrap_or_default(),
            });
        }
    }
    records.sort_by_key(|r| r.task.created_seq);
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
        if !r.task.depends_on.is_empty() {
            let deps: Vec<String> = r.task.depends_on.iter().map(|d| toml_quote(d)).collect();
            out.push_str(&format!("depends_on = [{}]\n", deps.join(", ")));
        }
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
    if let Some(tables) = root_tables(&root, "inbox", &path)? {
        let mut seen_ids: std::collections::HashSet<String> =
            std::collections::HashSet::with_capacity(tables.len());
        for t in tables {
            let id = table_str(t, "id", &path, "inbox entry")?.unwrap_or_default();
            let ctx = format!("inbox entry {id:?}");
            let title = table_str(t, "title", &path, &ctx)?.unwrap_or_default();
            if id.trim().is_empty() {
                return Err(CliError::runtime(format!(
                    "{}: inbox entry with empty id",
                    path.display()
                )));
            }
            if title.trim().is_empty() {
                return Err(CliError::runtime(format!(
                    "{}: inbox entry {id:?} has empty title",
                    path.display()
                )));
            }
            if !seen_ids.insert(id.clone()) {
                return Err(CliError::runtime(format!(
                    "{}: duplicate inbox id {id:?}",
                    path.display()
                )));
            }
            records.push(InboxRecord {
                id,
                title,
                kind: table_str(t, "kind", &path, &ctx)?.unwrap_or_else(|| "decision".into()),
                status: table_str(t, "status", &path, &ctx)?
                    .unwrap_or_else(|| "pending".into()),
                agent_id: table_str(t, "agent_id", &path, &ctx)?.filter(|s| !s.is_empty()),
                summary: table_str(t, "summary", &path, &ctx)?.unwrap_or_default(),
                created_at: table_str(t, "created_at", &path, &ctx)?.unwrap_or_default(),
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

fn next_id<'a>(prefix: &str, existing: impl Iterator<Item = &'a str>) -> String {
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
    github: &GithubSnapshot,
    updated_at_unix: i64,
    live_agents: &[String],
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
        // "working" only for a live launch slot; a manually started
        // task with no process is "assigned", never fake-working.
        let status = if live_agents.iter().any(|id| id == &a.id) {
            "working"
        } else if current.is_some() {
            "assigned"
        } else {
            "idle"
        };
        out.push_str("\n    {");
        out.push_str(&format!("\"id\": {}, ", json_str(&a.id)));
        out.push_str(&format!("\"name\": {}, ", json_str(&a.display_label())));
        out.push_str(&format!("\"display_name\": {}, ", json_str(&a.name)));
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
        "  \"usage\": {{\"workers_active\": {}, \"workers_limit\": {}, \"period\": \"session\"}},\n",
        active_workers(cfg, tasks),
        cfg.max_concurrent_workers
    ));
    // Additive in schema_version 1 (mods ignore unknown fields; see
    // herdr/STATE-SCHEMA.md). Cached snapshot only — no network here.
    out.push_str(&format!("  \"github\": {}\n", render_github_json(github, "  ")));
    out.push_str("}\n");
    out
}

fn write_state(home: &Path, cfg: &Config) -> CliResult<String> {
    write_state_with(home, cfg, None, None)
}

/// Like write_state, but reuses records the caller already loaded
/// and mutated instead of re-reading tasks.toml/inbox.toml from
/// disk (QA-PERF-01: a mutation used to load tasks ~3 times).
fn write_state_with(
    home: &Path,
    cfg: &Config,
    tasks: Option<&[TaskRecord]>,
    inbox: Option<&[InboxRecord]>,
) -> CliResult<String> {
    ensure_home(home)?;
    let owned_tasks;
    let tasks = match tasks {
        Some(t) => t,
        None => {
            owned_tasks = load_tasks(home, cfg)?;
            &owned_tasks
        }
    };
    let owned_inbox;
    let inbox = match inbox {
        Some(i) => i,
        None => {
            owned_inbox = load_inbox(home)?;
            &owned_inbox
        }
    };
    let mem = memory_counts(home, cfg);
    let github = read_github_cache(home);
    let mut live = live_worker_agents(home, cfg.max_concurrent_workers);
    if let Some(coord) = live_coordinator(home) {
        if !live.contains(&coord) {
            live.push(coord);
        }
    }
    let text = render_state(cfg, tasks, inbox, mem.as_ref(), &github, now_unix(), &live);
    atomic_write(&home.join("state.json"), &text)?;
    Ok(text)
}

/// Refresh state.json after a mutation that already succeeded.
/// A state.json failure (e.g. it is a directory, QA-REL-09) must
/// not report the whole mutation as failed when the real data was
/// already persisted; warn loudly instead. `locus state` itself
/// still fails hard, since writing state is its only job.
fn write_state_best_effort(
    home: &Path,
    cfg: &Config,
    tasks: Option<&[TaskRecord]>,
    inbox: Option<&[InboxRecord]>,
) {
    if let Err(e) = write_state_with(home, cfg, tasks, inbox) {
        eprintln!(
            "locus: warning: mutation saved, but state.json was not refreshed: {}",
            e.message
        );
    }
}

/// (parsed state.json, age in seconds) if present and parseable.
fn read_state(home: &Path) -> Option<(Json, i64)> {
    let text = std::fs::read_to_string(home.join("state.json")).ok()?;
    let json = parse_json(&text)?;
    let updated = parse_iso8601(json.get("updated_at")?.as_str()?)?;
    Some((json, now_unix() - updated))
}

const STATE_FRESH_SECS: i64 = 120;


// ---------------------------------------------------------------- worker slots

/// Live worker-slot accounting for `launch` (QA-AG-01). Before this,
/// launch never recorded that a worker was running: three concurrent
/// worker launches all spawned despite max_concurrent_workers=2, and
/// `status`/`agents` reported 0/2 dormant while engines were running.
///
/// One slot file per allowed worker (`<home>/.worker-slot-<i>.lock`),
/// flock-held for the whole launch on Unix (kernel releases it even
/// on kill -9, same reasoning as HomeLock). The file content is the
/// agent id, trusted only while the flock is held. Non-Unix falls
/// back to create_new files removed on drop (a killed holder can
/// leave a stale slot there; delete the file to recover — there
/// is deliberately no stale-break for slots, a launch may run
/// arbitrarily long, unlike the short home-lock commands). The
/// non-Unix slot carries an ownership token line and drop only
/// removes the file if the token is still ours, so manually
/// deleting a live slot and another launch taking it cannot make
/// the first holder's drop delete the second's slot (cap breach).
struct WorkerSlot {
    #[cfg(unix)]
    _file: std::fs::File,
    #[cfg(not(unix))]
    path: PathBuf,
    #[cfg(not(unix))]
    token: String,
}
#[cfg(not(unix))]
impl Drop for WorkerSlot {
    fn drop(&mut self) {
        release_slot_file(&self.path, &self.token);
    }
}

/// Slot ownership token line prefix (non-Unix). Kept distinct so
/// [`parse_slot_content`] never mistakes it for the bound task id.
const SLOT_TOKEN_PREFIX: &str = "locus-token:";

/// Remove a non-Unix slot file only if its token line is ours.
#[cfg_attr(unix, allow(dead_code))] // dipakai slot non-Unix
fn release_slot_file(path: &Path, token: &str) -> bool {
    let line = format!("{SLOT_TOKEN_PREFIX}{token}");
    release_owned_file(path, |text| text.lines().any(|l| l.trim() == line))
}

fn worker_slot_path(home: &Path, i: usize) -> PathBuf {
    home.join(format!(".worker-slot-{i}.lock"))
}

#[cfg(unix)]
fn try_flock(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
        Ok(true)
    } else {
        let e = std::io::Error::last_os_error();
        if e.kind() == std::io::ErrorKind::WouldBlock {
            Ok(false)
        } else {
            Err(e)
        }
    }
}

/// Live worker slots: (agent id, bound task id if `launch --task`).
/// Slot file content is `agent` or `agent\ntask-id` (QA-REV-03: the
/// bound task lets combined cap accounting count a live launch and
/// its in_progress task as ONE worker, not two). Read-only: never
/// creates slot files. Probing briefly flock()s a free slot, so
/// acquirers retry briefly (see acquire_worker_slot).
fn live_worker_slots(home: &Path, limit: usize) -> Vec<(String, Option<String>)> {
    let mut live = Vec::new();
    for i in 0..limit {
        let path = worker_slot_path(home, i);
        #[cfg(unix)]
        {
            let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(&path)
            else {
                continue;
            };
            match try_flock(&file) {
                Ok(true) => {} // free; drop releases the probe lock
                Ok(false) => {
                    live.push(parse_slot_content(
                        &std::fs::read_to_string(&path).unwrap_or_default(),
                    ));
                }
                Err(_) => {}
            }
        }
        #[cfg(not(unix))]
        {
            if path.exists() {
                live.push(parse_slot_content(
                    &std::fs::read_to_string(&path).unwrap_or_default(),
                ));
            }
        }
    }
    live
}

fn parse_slot_content(text: &str) -> (String, Option<String>) {
    let mut lines = text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with(SLOT_TOKEN_PREFIX));
    let agent = lines.next().unwrap_or("?").to_string();
    (agent, lines.next().map(|t| t.to_string()))
}

/// Agent ids whose launch currently holds a worker slot.
fn live_worker_agents(home: &Path, limit: usize) -> Vec<String> {
    live_worker_slots(home, limit)
        .into_iter()
        .map(|(agent, _)| agent)
        .collect()
}

/// Combined worker-cap accounting (QA-REV-03): persisted in_progress
/// worker tasks PLUS live launches, deduplicated — a live launch
/// bound (`--task`) to a task that is already in_progress is the
/// same worker and counts once. Coordinator-assigned tasks are
/// cap-exempt; the coordinator never holds a slot. Before this,
/// launch only saw slots and `task start` only saw tasks, so
/// 2 in_progress tasks + a third launch (or vice versa) broke cap-2.
fn combined_worker_count(home: &Path, cfg: &Config, records: &[TaskRecord]) -> usize {
    combined_worker_count_excluding(home, cfg, records, None)
}

/// As above, but a live launch bound to `exclude_bound_task` does not
/// count as an extra worker: it IS that task's worker. The launch
/// gate acquires the slot (bound to the task) before marking the task
/// in_progress, so the re-validation in mark must not count its own
/// slot against itself.
fn combined_worker_count_excluding(
    home: &Path,
    cfg: &Config,
    records: &[TaskRecord],
    exclude_bound_task: Option<&str>,
) -> usize {
    let coord = cfg.coordinator().map(|c| c.id.as_str());
    let in_progress: std::collections::HashSet<&str> = records
        .iter()
        .filter(|r| r.status == "in_progress" && r.task.assignee.as_deref() != coord)
        .map(|r| r.task.id.as_str())
        .collect();
    let extra_live = live_worker_slots(home, cfg.max_concurrent_workers)
        .iter()
        .filter(|(_, task)| {
            !task.as_deref().is_some_and(|id| {
                in_progress.contains(id) || Some(id) == exclude_bound_task
            })
        })
        .count();
    in_progress.len() + extra_live
}

/// Kehadiran coordinator yang sedang launch: coordinator cap-exempt
/// dan tidak memegang worker slot, jadi dulu state.json tidak pernah
/// menunjukkan coordinator "working". File presence terpisah di-flock
/// selama launch (kernel melepas saat mati, sama seperti slot);
/// launch coordinator kedua saat satu berjalan tetap boleh (presence
/// sudah menunjukkan working dari holder pertama).
struct CoordinatorPresence {
    path: PathBuf,
    #[cfg(unix)]
    _file: std::fs::File,
    #[cfg(not(unix))]
    token: String,
}
impl Drop for CoordinatorPresence {
    fn drop(&mut self) {
        #[cfg(not(unix))]
        release_slot_file(&self.path, &self.token);
        #[cfg(unix)]
        {
            // File per-pid milik sendiri; hapus hanya bila inode
            // masih yang kita flock (bukan pengganti/symlink).
            if lock_inode_matches(&self._file, &self.path) {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

fn coordinator_presence_path(home: &Path) -> PathBuf {
    // Per-proses: dua launch coordinator bersamaan masing-masing
    // terlihat working; yang pertama selesai tidak membuat state
    // idle selagi yang kedua jalan.
    home.join(format!(".coordinator-{}.lock", std::process::id()))
}

fn acquire_coordinator_presence(home: &Path, agent_id: &str) -> Option<CoordinatorPresence> {
    ensure_home(home).ok()?;
    let path = coordinator_presence_path(home);
    // Symlink tanaman tidak diikuti (truncation target).
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = std::fs::OpenOptions::new()
            .read(true).write(true).create(true).truncate(false)
            .open(&path).ok()?;
        match try_flock(&file) {
            Ok(true) if lock_inode_matches(&file, &path) => {
                let _ = file.set_len(0);
                let _ = file.seek(SeekFrom::Start(0));
                let _ = writeln!(file, "{agent_id}");
                Some(CoordinatorPresence { path, _file: file })
            }
            _ => None,
        }
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                let token = new_lock_token();
                let _ = writeln!(f, "{agent_id}");
                let _ = writeln!(f, "{SLOT_TOKEN_PREFIX}{token}");
                Some(CoordinatorPresence { path, token })
            }
            Err(_) => None,
        }
    }
}

/// Id coordinator bila ada presence launch hidup (file per-pid).
fn live_coordinator(home: &Path) -> Option<String> {
    let entries = std::fs::read_dir(home).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(".coordinator-") && name.ends_with(".lock")) {
            continue;
        }
        let path = entry.path();
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        #[cfg(unix)]
        {
            let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(&path)
            else {
                continue;
            };
            if matches!(try_flock(&file), Ok(false)) {
                let (agent, _) = parse_slot_content(
                    &std::fs::read_to_string(&path).unwrap_or_default(),
                );
                if agent != "?" {
                    return Some(agent);
                }
            }
        }
        #[cfg(not(unix))]
        {
            let (agent, _) =
                parse_slot_content(&std::fs::read_to_string(&path).unwrap_or_default());
            if agent != "?" {
                return Some(agent);
            }
        }
    }
    None
}

fn acquire_worker_slot(
    home: &Path,
    limit: usize,
    agent_id: &str,
    task_id: Option<&str>,
) -> CliResult<WorkerSlot> {
    ensure_home(home)?;
    // Brief retry: a status probe may hold a free slot for microseconds.
    for _ in 0..50 {
        for i in 0..limit {
            let path = worker_slot_path(home, i);
            #[cfg(unix)]
            {
                use std::io::{Seek, SeekFrom, Write};
                if std::fs::symlink_metadata(&path)
                    .is_ok_and(|m| m.file_type().is_symlink())
                {
                    return Err(CliError::runtime(format!(
                        "worker slot {} is a symlink; refusing to follow it",
                        path.display()
                    )));
                }
                let mut file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)
                    .map_err(|e| io_err(&format!("open {}", path.display()), e))?;
                match try_flock(&file) {
                    Ok(true) if lock_inode_matches(&file, &path) => {
                        let _ = file.set_len(0);
                        let _ = file.seek(SeekFrom::Start(0));
                        let _ = writeln!(file, "{agent_id}");
                        if let Some(task_id) = task_id {
                            let _ = writeln!(file, "{task_id}");
                        }
                        return Ok(WorkerSlot { _file: file });
                    }
                    Ok(_) => continue,
                    Err(e) => return Err(io_err(&format!("flock {}", path.display()), e)),
                }
            }
            #[cfg(not(unix))]
            {
                use std::io::Write;
                match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                    Ok(mut f) => {
                        let token = new_lock_token();
                        let _ = writeln!(f, "{agent_id}");
                        if let Some(task_id) = task_id {
                            let _ = writeln!(f, "{task_id}");
                        }
                        let _ = writeln!(f, "{SLOT_TOKEN_PREFIX}{token}");
                        return Ok(WorkerSlot { path, token });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(io_err(&format!("create {}", path.display()), e)),
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let live = live_worker_agents(home, limit);
    Err(CliError::runtime(format!(
        "worker limit reached: {}/{limit} workers already running ({}) —          wait for one to finish before launching {agent_id}",
        live.len(),
        live.join(", ")
    )))
}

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
        println!("config.toml: written (default roster: Coordinator + 4 workers; set a display name with `locus agents rename coordinator <name>`)");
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
    // state.json is derived; a pre-existing state.json directory
    // (QA-REL-09) warns instead of failing the whole init.
    match write_state(home, &cfg) {
        Ok(_) => println!("state.json: snapshot written (schema_version 1)"),
        Err(e) => println!(
            "state.json: WARNING not written ({}); fix it and run `locus state`",
            e.message
        ),
    }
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
        println!("usage: locus doctor\n\nProbe config, tasks/inbox, memory DB, engine CLIs (agy/codex/\nopencode/api, probed in parallel with a 5s total budget each),\nHerdr stack (herdr/herdr-app/hc), age, and gh.\nMissing = unavailable, never assumed. Exit 1 if config, tasks,\ninbox, or memory DB is broken (BROKEN lines).");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("doctor takes no arguments"));
    }
    println!("LOCUS doctor — home {}", home.display());
    let mut broken = false;
    let mut doctor_cfg = Config::default_locus();
    // config
    let config_path = home.join("config.toml");
    if !config_path.exists() {
        println!("config      unavailable (no config.toml — run `locus init`; defaults would apply)");
    } else {
        match load_config(home) {
            Ok((cfg, _)) => {
                println!(
                    "config      ok ({} agents, max {} workers, memory core {} / retrieved {} tokens)",
                    cfg.agents.len(),
                    cfg.max_concurrent_workers,
                    cfg.memory.core_tokens,
                    cfg.memory.retrieved_tokens
                );
                // Known-but-unwired keys must not fail silently:
                // warn that editing them changes nothing yet.
                if let Ok(text) = std::fs::read_to_string(&config_path) {
                    let unwired = [
                        "root =", "pkl_root", "timezone", "allow_sub_workers",
                        "shared_namespace", "[mcp]", "on_demand", "servers_file",
                        "profile =",
                    ];
                    let found: Vec<&str> = unwired
                        .iter()
                        .filter(|k| {
                            text.lines().any(|l| {
                                let l = l.trim();
                                !l.starts_with('#') && l.starts_with(**k)
                            })
                        })
                        .copied()
                        .collect();
                    if !found.is_empty() {
                        println!(
                            "            warning: config keys present but NOT wired (no effect): {}",
                            found.join(", ")
                        );
                    }
                }
                doctor_cfg = cfg;
            }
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
                if path_readonly(home) || path_readonly(&db_path) {
                    // QA-REL-06: a read-only home cannot open the DB
                    // read-write (WAL/schema); that is unavailable,
                    // not proof of corruption.
                    println!(
                        "memory.db   unavailable (read-only home/database; cannot open to verify: {e})"
                    );
                } else {
                    broken = true;
                    println!("memory.db   BROKEN: {e}");
                }
            }
        }
    }
    // tasks / inbox (QA-REL-07: corrupt files used to pass doctor)
    for name in ["tasks.toml", "inbox.toml"] {
        let file = home.join(name);
        if !file.exists() {
            println!("{name:<11} unavailable (not initialized — run `locus init`)");
            continue;
        }
        let result = if name == "tasks.toml" {
            load_tasks(home, &doctor_cfg).map(|r| {
                let active = r.iter().filter(|t| t.status == "in_progress").count();
                (r.len(), active)
            })
        } else {
            load_inbox(home).map(|r| (r.len(), 0))
        };
        match result {
            Ok((n, active)) => {
                println!("{name:<11} ok ({n} entries)");
                if name == "tasks.toml" && active > doctor_cfg.max_concurrent_workers {
                    println!(
                        "            warning: {active} tasks in_progress exceeds cap {};                          `locus task list` + done/cancel to repair (start/launch refuse until then)",
                        doctor_cfg.max_concurrent_workers
                    );
                }
            }
            Err(e) => {
                broken = true;
                println!("{name:<11} BROKEN: {}", e.message);
            }
        }
    }
    // engines: probed in parallel (QA-PERF-02), each with one
    // total budget across --version/--help. Sequential probing of
    // 3 hanging engines used to cost 30s; now ~one budget (5s).
    let engine_labels = [
        ("agy", EngineKind::Agy),
        ("codex", EngineKind::Codex),
        ("opencode", EngineKind::OpenCode),
        ("api", EngineKind::ExternalApi),
    ];
    let probed = probe_all(
        &engine_labels.map(|(_, kind)| kind),
        DEFAULT_PROBE_TIMEOUT,
    );
    for ((label, _), (_, caps)) in engine_labels.iter().zip(probed.iter()) {
        if caps.installed && !caps.capabilities_known {
            // Binary ada tapi --help gagal/timeout/kosong: jangan
            // labeli "installed" seolah sehat, capability UNKNOWN.
            println!(
                "engine {label:<9} present, capabilities unknown (version {}; --help failed, timed out, or empty — see notes)",
                caps.version.as_deref().unwrap_or("unavailable")
            );
        } else if caps.installed {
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
        None if home.join("state.json").exists() => {
            println!("state.json  unavailable (exists but unreadable/corrupt; run `locus state`)")
        }
        None => println!("state.json  unavailable (run `locus init` or `locus state`)"),
    }
    if broken {
        Err(CliError::runtime("doctor found broken config/tasks/inbox/memory (see above)"))
    } else {
        Ok(())
    }
}

fn cmd_agents(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus agents [rename <agent-id> [display name...]]\n\nList the roster from config. Status is dormant (no daemon) unless a\nfresh state.json says otherwise; the source is printed.\n\nrename changes ONLY the display name in config.toml (no name = clear).\nThe stable id, role, memory namespace, personality, and permissions\nare untouched, so memory, tasks, and sessions survive. Requires an\nexisting config.toml (run `locus init` first); the file is rewritten\nin canonical form, so comments/unknown keys are dropped.");
        return Ok(());
    }
    if args.positionals.first().map(|s| s.as_str()) == Some("rename") {
        let id = args.positionals.get(1).ok_or_else(|| {
            CliError::usage("agents rename requires <agent-id> [display name...]")
        })?;
        let display_name = args.positionals[2..].join(" ");
        if !home.join("config.toml").exists() {
            return Err(CliError::runtime(
                "no config.toml to update — run `locus init` first",
            ));
        }
        let (mut cfg, _) = load_config(home)?;
        let agent = cfg
            .agents
            .iter_mut()
            .find(|a| &a.id == id)
            .ok_or_else(|| CliError::usage(format!("unknown agent id {id:?}")))?;
        agent.rename(&display_name);
        let label = agent.display_label();
        cfg.validate()
            .map_err(|e| CliError::usage(format!("invalid display name: {e}")))?;
        atomic_write(&home.join("config.toml"), &cfg.to_toml_string())?;
        if let Err(e) = write_state(home, &cfg) {
            eprintln!("warning: state.json not refreshed ({}); run `locus state`", e.message);
        }
        println!("{id}: display label is now {label:?} (id/role/memory unchanged)");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("agents takes no arguments except `rename`"));
    }
    let (cfg, source) = load_config(home)?;
    let state = read_state(home).filter(|(_, age)| *age <= STATE_FRESH_SECS);
    let live = live_worker_agents(home, cfg.max_concurrent_workers);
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
        if live.iter().any(|id| id == &a.id) {
            status = "working".into();
        }
        let fallback = if a.fallback_engines.is_empty() {
            "-".to_string()
        } else {
            a.fallback_engines.join(",")
        };
        println!(
            "{:<14} {:<28} role={:<11} engine={:<9} fallback={:<14} status={}",
            clean(&a.id),
            clean(&a.display_label()),
            a.role.as_str(),
            clean(&a.engine),
            clean(&fallback),
            clean(&status)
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
                let live = live_worker_agents(home, limit).len() as i64;
                println!(
                    "LOCUS {}/{limit} workers | {open_tasks} open tasks | {pending} inbox",
                    active.max(live)
                );
            }
            None => {
                let live = live_worker_agents(home, limit).len();
                if live > 0 {
                    println!("LOCUS {live}/{limit} workers (live launches; no fresh state)");
                } else {
                    println!("LOCUS 0/{limit} (no live state)");
                }
            }
        }
        return Ok(());
    }
    let tasks = load_tasks(home, &cfg)?;
    let inbox = load_inbox(home)?;
    let live = live_worker_agents(home, limit);
    let active = combined_worker_count(home, &cfg, &tasks);
    match fresh {
        Some((_, age)) => {
            println!(
                "workers: {active}/{limit} active (live launches: {}; state.json, {age}s old)",
                live.len()
            );
        }
        None => {
            let why = match &state {
                Some((_, age)) => format!("state.json stale, {age}s old"),
                None if home.join("state.json").exists() => {
                    "state.json unreadable/corrupt".to_string()
                }
                None => "no state.json".to_string(),
            };
            println!(
                "workers: {active}/{limit} active (live launches: {}; no fresh state — {why})",
                live.len()
            );
        }
    }
    let open = tasks.iter().filter(|r| matches!(r.status.as_str(), "todo" | "in_progress" | "blocked")).count();
    let pending = inbox.iter().filter(|r| r.status == "pending").count();
    println!("tasks: {} total, {open} open", tasks.len());
    println!("inbox: {pending} pending");
    match memory_counts(home, &cfg) {
        Some((total, _)) => println!("memory: {total} entries"),
        None if home.join("memory.db").exists() => {
            println!("memory: unavailable (memory.db exists but could not be opened/read)")
        }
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
            println!("usage:\n  locus task add <title> [--assignee ID] [--priority low|normal|high|critical] [--depends t-1,t-2]\n  locus task list\n  locus task start <id>\n  locus task done <id> --summary S [--force-unverified]\n  locus task cancel <id>\n\n`task done` is gated (QA-AG-11): it refuses unless the latest\n`locus verify` verdict for the task is PASS. --force-unverified\nbypasses the gate and marks the summary UNVERIFIED:.\n--depends persists depends_on in tasks.toml; ids must already\nexist. `task start` moves todo/blocked to in_progress only when\nall dependencies are done and the worker cap has room.");
            Ok(())
        }
        "add" => {
            let args = parse_args(&rest[1..], &["assignee", "priority", "depends"], &[])?;
            if args.help() {
                println!("usage: locus task add <title> [--assignee ID] [--priority low|normal|high|critical] [--depends t-1,t-2]");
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
            let mut depends_on: Vec<String> = Vec::new();
            if let Some(raw) = args.flag("depends") {
                for part in raw.split(',') {
                    let dep = part.trim();
                    if dep.is_empty() {
                        return Err(CliError::usage(
                            "--depends takes comma-separated task ids, e.g. --depends t-1,t-2",
                        ));
                    }
                    if !depends_on.iter().any(|d| d == dep) {
                        depends_on.push(dep.to_string());
                    }
                }
            }
            let mut records = load_tasks(home, &cfg)?;
            let id = next_id("t", records.iter().map(|r| r.task.id.as_str()));
            // Dependencies must be real, existing tasks (QA-AG-10);
            // a forward reference would make start-order ambiguous.
            for dep in &depends_on {
                if dep == &id {
                    return Err(CliError::runtime(format!(
                        "task cannot depend on itself ({dep})"
                    )));
                }
                if !records.iter().any(|r| &r.task.id == dep) {
                    return Err(CliError::runtime(format!(
                        "--depends: no such task: {dep} (see `locus task list`)"
                    )));
                }
            }
            // Cycle check: following depends_on from the new deps
            // must never reach the new id (possible only via a
            // hand-edited forward reference). Iterative DFS, O(n).
            {
                let by_id: std::collections::HashMap<&str, &TaskRecord> =
                    records.iter().map(|r| (r.task.id.as_str(), r)).collect();
                let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
                let mut stack: Vec<&str> = depends_on.iter().map(|d| d.as_str()).collect();
                while let Some(cur) = stack.pop() {
                    if cur == id {
                        return Err(CliError::runtime(format!(
                            "--depends would create a dependency cycle through {id}"
                        )));
                    }
                    if seen.insert(cur) {
                        if let Some(rec) = by_id.get(cur) {
                            stack.extend(rec.task.depends_on.iter().map(|d| d.as_str()));
                        }
                    }
                }
            }
            // Duplicate open task check in one O(n) scan over
            // normalized titles (QA-PERF-01: building a TaskQueue by
            // insert made this O(n^2) at 10k tasks).
            let norm_title = normalize_title(&title);
            let norm_assignee = args
                .flag("assignee")
                .map(|a| a.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if let Some(existing) = records.iter().find(|r| {
                matches!(r.status.as_str(), "todo" | "in_progress" | "blocked")
                    && normalize_title(&r.task.title) == norm_title
                    && r.task
                        .assignee
                        .as_deref()
                        .map(|a| a.trim().to_ascii_lowercase())
                        .unwrap_or_default()
                        == norm_assignee
            }) {
                return Err(CliError::runtime(format!(
                    "task rejected: duplicate of open task {:?} (same title and assignee)",
                    existing.task.id
                )));
            }
            let mut task = Task::new(&id, &title).with_priority(priority);
            if let Some(a) = args.flag("assignee") {
                task = task.with_assignee(a);
            }
            task.depends_on = depends_on;
            task.created_seq =
                records.iter().map(|r| r.task.created_seq).max().unwrap_or(0) + 1;
            let depends_label = if task.depends_on.is_empty() {
                String::new()
            } else {
                format!(" (depends: {})", task.depends_on.join(","))
            };
            records.push(TaskRecord {
                task,
                status: "todo".into(),
                summary: String::new(),
                updated_at: iso8601_utc(now_unix()),
            });
            save_tasks(home, &records)?;
            write_state_best_effort(home, &cfg, Some(&records), None);
            println!("{id}  todo  {}{depends_label}", clean(&title));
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
                let depends_label = if r.task.depends_on.is_empty() {
                    String::new()
                } else {
                    format!(" (depends: {})", r.task.depends_on.join(","))
                };
                println!(
                    "{:<6} {:<12} {:<8} {:<10} {}{depends_label}",
                    r.task.id,
                    r.status,
                    r.task.priority.as_str(),
                    r.task.assignee.as_deref().unwrap_or("-"),
                    clean(&r.task.title)
                );
            }
            Ok(())
        }
        "start" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus task start <id>\n\nMove a todo/blocked task to in_progress. Refused while any\ndependency is not done, or while the worker cap is full\n(coordinator-assigned tasks are cap-exempt).");
                return Ok(());
            }
            let id = one_positional(&args, "task start")?;
            let (cfg, _) = load_config(home)?;
            let mut records = load_tasks(home, &cfg)?;
            let pos = records
                .iter()
                .position(|r| r.task.id == id)
                .ok_or_else(|| CliError::runtime(format!("no such task: {id}")))?;
            if records[pos].status == "in_progress" {
                println!("{id} already in_progress");
                return Ok(());
            }
            check_task_startable(
                home,
                &cfg,
                &records,
                &records[pos].clone(),
                records[pos].task.assignee.as_deref(),
            )?;
            records[pos].status = "in_progress".into();
            records[pos].task.state = LifecycleState::Working;
            records[pos].updated_at = iso8601_utc(now_unix());
            save_tasks(home, &records)?;
            write_state_best_effort(home, &cfg, Some(&records), None);
            println!("{id}  in_progress");
            Ok(())
        }
        "done" => {
            let args = parse_args(&rest[1..], &["summary"], &["force-unverified"])?;
            if args.help() {
                println!("usage: locus task done <id> --summary S [--force-unverified]\n\nGated (QA-AG-11): refuses unless the latest `locus verify`\nverdict for the task is PASS. --force-unverified accepts the\nsummary on trust and prefixes it UNVERIFIED: (auditable).");
                return Ok(());
            }
            let id = one_positional(&args, "task done")?;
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
            // QA-AG-11 gate: no PASS verdict, no done (unless forced,
            // which marks the summary UNVERIFIED:). See verify.rs.
            let summary =
                verify::gate_task_done(home, &id, &summary, args.has("force-unverified"))?;
            // Direct transition, no queue rebuild: done/cancel are
            // the self-repair path and must work even when the file
            // holds more in_progress tasks than the cap.
            records[pos].task.state = LifecycleState::Dormant;
            records[pos].task.completed = true;
            records[pos].task.checkpoint = Some(Checkpoint::new(&summary, "cli"));
            records[pos].status = "done".into();
            records[pos].summary = summary;
            records[pos].updated_at = iso8601_utc(now_unix());
            save_tasks(home, &records)?;
            write_state_best_effort(home, &cfg, Some(&records), None);
            println!("{id}  done");
            Ok(())
        }
        "cancel" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus task cancel <id>");
                return Ok(());
            }
            let id = one_positional(&args, "task cancel")?;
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
            records[pos].task.state = LifecycleState::Dormant;
            records[pos].task.completed = false;
            records[pos].status = "cancelled".into();
            records[pos].updated_at = iso8601_utc(now_unix());
            save_tasks(home, &records)?;
            write_state_best_effort(home, &cfg, Some(&records), None);
            println!("{id}  cancelled");
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown task subcommand {other:?} (add|list|start|done|cancel)"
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
                    clean(&r.title)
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
            let id = next_id("i", records.iter().map(|r| r.id.as_str()));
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
            write_state_best_effort(home, &cfg, None, Some(&records));
            println!("{id}  pending  {}", clean(&title));
            Ok(())
        }
        "resolve" => {
            let args = parse_args(&rest[1..], &[], &[])?;
            if args.help() {
                println!("usage: locus inbox resolve <id>");
                return Ok(());
            }
            let id = one_positional(&args, "inbox resolve")?;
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
            write_state_best_effort(home, &cfg, None, Some(&records));
            println!("{id}  resolved");
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown inbox subcommand {other:?} (list|add|resolve)"
        ))),
    }
}

// ---------------------------------------------------------------- commands: memory

fn open_memory(home: &Path) -> CliResult<MemoryStore> {
    ensure_home(home)?;
    let store = MemoryStore::open(home.join("memory.db"))
        .map_err(|e| CliError::runtime(format!("memory.db: {e}")))?;
    restrict_file_permissions(&home.join("memory.db"));
    Ok(store)
}

/// Read-only open: `None` when memory.db does not exist yet, without
/// creating home/db as a side effect of a query (QA-AG-05).
fn open_memory_existing(home: &Path) -> CliResult<Option<MemoryStore>> {
    let db = home.join("memory.db");
    if !db.exists() {
        return Ok(None);
    }
    MemoryStore::open(&db)
        .map(Some)
        .map_err(|e| CliError::runtime(format!("memory.db: {e}")))
}

/// Validate + normalize a namespace against the roster (QA-AG-04:
/// `agent:nobody`, bare `nobody`, and `bogus:thing` used to be
/// silently created, polluting namespaces no agent can ever read).
fn validated_namespace(home: &Path, ns_raw: &str) -> CliResult<String> {
    let (cfg, _) = load_config(home)?;
    let ns = ns_raw.trim();
    let roster = cfg
        .agents
        .iter()
        .map(|a| a.id.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if ns == "shared" || ns == "global" {
        return Ok(ns.to_string());
    }
    if let Some(id) = ns.strip_prefix("agent:") {
        if cfg.agent(id).is_some() {
            return Ok(ns.to_string());
        }
        return Err(CliError::runtime(format!(
            "unknown agent {id:?} in namespace {ns:?} (roster: {roster})"
        )));
    }
    if let Some(name) = ns.strip_prefix("workspace:") {
        if !name.trim().is_empty() {
            return Ok(ns.to_string());
        }
        return Err(CliError::usage("workspace namespace requires a name: workspace:<name>"));
    }
    if ns.contains(':') {
        return Err(CliError::usage(format!(
            "invalid namespace {ns:?} (shared | global | agent:<id> | workspace:<name>)"
        )));
    }
    if cfg.agent(ns).is_some() {
        return Ok(locus_memory::agent_namespace(ns));
    }
    Err(CliError::runtime(format!(
        "unknown agent {ns:?} (bare namespace means agent:<id>; roster: {roster})"
    )))
}

fn cmd_memory(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("usage:\n  locus memory add --namespace NS --title T --body B [--trust agent|external|user] [--pinned --yes]\n  locus memory search <query> (--agent ID | --all-namespaces) [--limit N]\n  locus memory export-core <agent>\n  locus memory backup <path> [--recipient age1...]\n  locus memory restore <path> --yes [--identity AGE-KEY-FILE]\n  locus memory delete <id> --yes\n  locus memory consolidate --namespace NS\n\nNamespaces: shared | global | agent:<id> | workspace:<name>;\na bare name means agent:<name>. CLI entries default trust=agent\n(the CLI cannot prove a human typed it; a worker shelling out to\n`memory add` must not mint user-trust core memory). --trust user\nrequires --yes and is recorded as self-asserted in provenance;\n--trust external for imported/untrusted content.\nSearch never reads every namespace implicitly: pass --agent for\none agent (+shared/global) or --all-namespaces explicitly.\n--pinned promotes into core memory and needs --yes. Restore\noverwrites memory.db, needs --yes, and first writes an automatic\nsafety backup (memory-pre-restore-*.db) next to it.");
            Ok(())
        }
        "add" => {
            let args = parse_args(&rest[1..], &["namespace", "title", "body", "trust"], &["pinned", "yes"])?;
            if args.help() {
                println!("usage: locus memory add --namespace NS --title T --body B [--trust agent|external|user] [--pinned --yes]\n\nDefault trust=agent. --trust user needs --yes (self-asserted,\nrecorded in provenance); --trust external for untrusted content.");
                return Ok(());
            }
            if !args.positionals.is_empty() {
                return Err(CliError::usage(
                    "memory add takes no positional arguments (use --title/--body)",
                ));
            }
            let ns_raw = args.flag("namespace").ok_or_else(|| CliError::usage("memory add requires --namespace NS"))?;
            let title = args.flag("title").filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CliError::usage("memory add requires --title T"))?;
            let body = args.flag("body").ok_or_else(|| CliError::usage("memory add requires --body B"))?;
            let ns = validated_namespace(home, ns_raw)?;
            // QA-SEC-08: pinning promotes an entry into an agent's
            // core memory (or global/shared). The CLI has no acting
            // agent identity of its own, so every pinned write is
            // "another namespace's core" and needs explicit --yes.
            if args.has("pinned") && !args.has("yes") {
                return Err(CliError::runtime(format!(
                    "memory add --pinned into {ns} promotes the entry to core memory;                      nothing was written. Re-run with --yes to confirm"
                )));
            }
            let trust = match args.flag("trust") {
                None => Trust::Agent,
                Some(v) => Trust::parse(v).ok_or_else(|| {
                    CliError::usage(format!("invalid --trust {v:?} (agent|external|user)"))
                })?,
            };
            if trust == Trust::User && !args.has("yes") {
                return Err(CliError::runtime(
                    "memory add --trust user asserts human authorship the CLI cannot prove;                      nothing was written. Re-run with --yes if you are the user, or use                      --trust agent/external",
                ));
            }
            let provenance = match trust {
                Trust::User => "locus-cli memory add --trust user --yes (self-asserted)",
                Trust::Agent => "locus-cli memory add (default trust=agent)",
                Trust::External => "locus-cli memory add --trust external",
            };
            let store = open_memory(home)?;
            let mut entry = NewEntry::new(&ns, title, body, "cli", provenance, trust)
                .pinned(args.has("pinned"));
            if let Some(agent) = ns.strip_prefix("agent:") {
                entry = entry.agent_id(agent.to_string());
            }
            let outcome = store.add(&entry).map_err(|e| CliError::runtime(format!("memory add: {e}")))?;
            drop(store);
            let (cfg, _) = load_config(home)?;
            write_state_best_effort(home, &cfg, None, None);
            println!(
                "memory #{} {} in {} (trust={}, pinned={}, flagged_instruction_like={})",
                outcome.id,
                if outcome.created { "created" } else { "updated" },
                ns,
                trust.as_str(),
                outcome.pinned,
                outcome.flagged_instruction_like
            );
            Ok(())
        }
        "search" => {
            let args = parse_args(&rest[1..], &["agent", "limit"], &["all-namespaces"])?;
            if args.help() {
                println!("usage: locus memory search <query> (--agent ID | --all-namespaces) [--limit N]");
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
            // QA-SEC-08: no implicit all-namespace read. The caller
            // must name one agent or explicitly ask for everything.
            let namespaces: Vec<String> = match (args.flag("agent"), args.has("all-namespaces")) {
                (Some(_), true) => {
                    return Err(CliError::usage(
                        "memory search: --agent and --all-namespaces are mutually exclusive",
                    ))
                }
                (None, false) => {
                    return Err(CliError::usage(
                        "memory search requires --agent ID (that agent + shared/global)                          or --all-namespaces (explicitly read every namespace)",
                    ))
                }
                (Some(agent), false) => {
                    if cfg.agent(agent).is_none() {
                        return Err(CliError::runtime(format!("unknown agent {agent:?}")));
                    }
                    vec![
                        locus_memory::agent_namespace(agent),
                        "shared".into(),
                        "global".into(),
                    ]
                }
                (None, true) => {
                    let mut v = vec!["global".to_string(), "shared".to_string()];
                    v.extend(cfg.agents.iter().map(|a| locus_memory::agent_namespace(&a.id)));
                    v
                }
            };
            let Some(store) = open_memory_existing(home)? else {
                println!("no matches");
                return Ok(());
            };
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
                    clean(&hit.entry.title),
                    if hit.entry.pinned { " (pinned)" } else { "" }
                );
                let snippet = hit.snippet.trim();
                if !snippet.is_empty() {
                    println!("    {}", clean(snippet));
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
            let agent = &one_positional(&args, "memory export-core")?;
            let (cfg, _) = load_config(home)?;
            if cfg.agent(agent).is_none() {
                return Err(CliError::runtime(format!(
                    "unknown agent {agent:?} (roster: {})",
                    cfg.agents.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join(", ")
                )));
            }
            let Some(store) = open_memory_existing(home)? else {
                return Err(CliError::runtime(
                    "memory.db unavailable (not initialized — run `locus init`)",
                ));
            };
            let md = store.export_core_markdown_with_budget(agent, cfg.memory.core_tokens)
                .map_err(|e| CliError::runtime(format!("memory export-core: {e}")))?;
            print!("{md}");
            if !md.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        "backup" => {
            let args = parse_args(&rest[1..], &["recipient"], &[])?;
            if args.help() {
                println!("usage: locus memory backup <path> [--recipient age1...]\n\nDestination must not exist. With --recipient, the backup is\nage-encrypted to that recipient (needs the `age` binary);\nwithout it, a plain SQLite backup is written.");
                return Ok(());
            }
            let path = &one_positional(&args, "memory backup")?;
            let Some(store) = open_memory_existing(home)? else {
                return Err(CliError::runtime(
                    "memory.db unavailable (not initialized — run `locus init`)",
                ));
            };
            match args.flag("recipient") {
                Some(recipient) => {
                    store
                        .backup_encrypted_to_recipient(path, recipient)
                        .map_err(|e| CliError::runtime(format!("memory backup: {e}")))?;
                    println!("memory backup written (age-encrypted): {path}");
                }
                None => {
                    store.backup_to(path).map_err(|e| CliError::runtime(format!("memory backup: {e}")))?;
                    println!("memory backup written: {path}");
                }
            }
            Ok(())
        }
        "delete" => {
            let args = parse_args(&rest[1..], &[], &["yes"])?;
            if args.help() {
                println!("usage: locus memory delete <id> --yes\n\nDelete one entry by id (ids are shown by `memory search`).\nWithout --yes, prints the entry and deletes nothing.");
                return Ok(());
            }
            let raw = one_positional(&args, "memory delete")?;
            let id: i64 = raw.parse().map_err(|_| {
                CliError::usage(format!("memory delete: id must be an integer, got {raw:?}"))
            })?;
            let Some(store) = open_memory_existing(home)? else {
                return Err(CliError::runtime(
                    "memory.db unavailable (not initialized — run `locus init`)",
                ));
            };
            let entry = store
                .get(id)
                .map_err(|e| CliError::runtime(format!("memory delete: {e}")))?
                .ok_or_else(|| CliError::runtime(format!("memory entry #{id} not found")))?;
            if !args.has("yes") {
                println!(
                    "would delete #{} [{}] {:?}; re-run with --yes",
                    entry.id, entry.namespace, entry.title
                );
                return Err(CliError::runtime("delete not confirmed: nothing was changed"));
            }
            let deleted = store
                .delete(id)
                .map_err(|e| CliError::runtime(format!("memory delete: {e}")))?;
            drop(store);
            let (cfg, _) = load_config(home)?;
            write_state_best_effort(home, &cfg, None, None);
            println!("memory entry #{id} deleted: {deleted}");
            Ok(())
        }
        "restore" => {
            let args = parse_args(&rest[1..], &["identity"], &["yes"])?;
            if args.help() {
                println!("usage: locus memory restore <path> --yes [--identity AGE-KEY-FILE]\n\nReplace memory.db with the backup at <path>. Without --yes,\nprints what would be overwritten and changes nothing. With\n--yes, an automatic safety backup of the current database is\nwritten first (memory-pre-restore-<unix>-<pid>.db in the LOCUS\nhome); if that backup fails, the restore does not happen.");
                return Ok(());
            }
            let path = one_positional(&args, "memory restore")?;
            let db_path = home.join("memory.db");
            if !args.has("yes") {
                // QA-REL-03: restore used to silently overwrite newer
                // entries. Show exactly what would be lost first.
                let current = if db_path.exists() {
                    match open_memory_existing(home) {
                        Ok(Some(store)) => match store.count(None) {
                            Ok(n) => format!("{} ({n} entries)", db_path.display()),
                            Err(e) => format!("{} (entry count unavailable: {e})", db_path.display()),
                        },
                        Ok(None) => format!("{} (absent)", db_path.display()),
                        Err(e) => format!("{} (unreadable: {})", db_path.display(), e.message),
                    }
                } else {
                    format!("{} (absent; restore would create it)", db_path.display())
                };
                println!("memory restore would overwrite: {current}");
                println!("restore source: {path}");
                return Err(CliError::runtime(
                    "restore not confirmed: nothing was changed. Re-run with --yes;                      a safety backup of the current database is made first",
                ));
            }
            if !Path::new(&path).is_file() {
                return Err(CliError::runtime(format!(
                    "memory restore: source {path} does not exist or is not a file"
                )));
            }
            let had_db = db_path.exists();
            let mut store = open_memory(home)?;
            // Safety backup BEFORE touching the live database; a
            // failed backup aborts the restore (QA-REL-03).
            let safety = if had_db {
                let mut candidate = None;
                for n in 0..100 {
                    let name = if n == 0 {
                        format!("memory-pre-restore-{}-{}.db", now_unix(), std::process::id())
                    } else {
                        format!("memory-pre-restore-{}-{}-{n}.db", now_unix(), std::process::id())
                    };
                    let cand = home.join(name);
                    if !cand.exists() {
                        candidate = Some(cand);
                        break;
                    }
                }
                let cand = candidate.ok_or_else(|| {
                    CliError::runtime("memory restore: cannot find a free safety-backup name")
                })?;
                store.backup_to(&cand).map_err(|e| {
                    CliError::runtime(format!(
                        "memory restore aborted: safety backup to {} failed: {e}",
                        cand.display()
                    ))
                })?;
                restrict_file_permissions(&cand);
                Some(cand)
            } else {
                None
            };
            match args.flag("identity") {
                Some(identity) => store
                    .restore_encrypted_with_identity(&path, identity)
                    .map_err(|e| CliError::runtime(format!("memory restore: {e}")))?,
                None => store
                    .restore_from(&path)
                    .map_err(|e| CliError::runtime(format!("memory restore: {e}")))?,
            }
            let count = store.count(None).unwrap_or(0);
            drop(store);
            let (cfg, _) = load_config(home)?;
            write_state_best_effort(home, &cfg, None, None);
            match &safety {
                Some(cand) => println!(
                    "memory restored from {path} ({count} entries); safety backup of previous database: {}",
                    cand.display()
                ),
                None => println!("memory restored from {path} ({count} entries)"),
            }
            Ok(())
        }
        "consolidate" => {
            let args = parse_args(&rest[1..], &["namespace"], &[])?;
            if args.help() {
                println!("usage: locus memory consolidate --namespace NS");
                return Ok(());
            }
            if !args.positionals.is_empty() {
                return Err(CliError::usage("memory consolidate takes no positional arguments"));
            }
            let ns_raw = args.flag("namespace")
                .ok_or_else(|| CliError::usage("memory consolidate requires --namespace NS"))?;
            let ns = validated_namespace(home, ns_raw)?;
            let store = open_memory(home)?;
            let report = store.consolidate(&ns)
                .map_err(|e| CliError::runtime(format!("memory consolidate: {e}")))?;
            drop(store);
            let (cfg, _) = load_config(home)?;
            write_state_best_effort(home, &cfg, None, None);
            println!(
                "consolidated {ns}: {} duplicate groups merged, {} entries removed, {} remaining",
                report.duplicate_groups_merged, report.entries_removed, report.entries_remaining
            );
            Ok(())
        }
        other => Err(CliError::usage(format!(
            "unknown memory subcommand {other:?} (add|search|export-core|backup|restore|delete|consolidate)"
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
                    clean(&r.task.title)
                );
            } else {
                println!("  {} [{}] {}", r.task.id, r.task.priority.as_str(), clean(&r.task.title));
            }
        }
    }
    let known: Vec<&str> = columns.to_vec();
    let other: Vec<&TaskRecord> = tasks.iter().filter(|r| !known.contains(&r.status.as_str())).collect();
    if !other.is_empty() {
        println!("== OTHER ({}) ==", other.len());
        for r in other {
            println!("  {} ({}) {}", r.task.id, r.status, clean(&r.task.title));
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
    println!("workspace: {} (config: {source})", clean(&cfg.workspace_name));
    println!(
        "workers: {}/{} active (live launches: {}; persisted active tasks: {})",
        combined_worker_count(home, &cfg, &tasks),
        cfg.max_concurrent_workers,
        live_worker_agents(home, cfg.max_concurrent_workers).len(),
        active_workers(&cfg, &tasks)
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
        None if home.join("memory.db").exists() => {
            println!("memory entries: unavailable (memory.db exists but could not be opened/read)")
        }
        None => println!("memory entries: unavailable (no memory.db)"),
    }
    println!("token usage: unavailable (no engine reporting yet)");
    println!("cost: unavailable");
    Ok(())
}

// ---------------------------------------------------------------- commands: github / launch / state

// ---------------------------------------------------------------- github
//
// Real data only, via the `gh` CLI's JSON output (field names verified
// against `gh pr list --help` / `gh issue list --help`, gh 2.102.0).
// locus never handles tokens: gh uses its own auth. `locus github`
// writes the snapshot to `<home>/github.json` (atomically) and
// best-effort refreshes state.json; `write_state` only embeds that
// cache, so state rendering never blocks on the network.
//
// Snapshot semantics (see herdr/STATE-SCHEMA.md): `prs`/`issues` are
// `null` when unknown and `[]` only when gh really returned an empty
// list. On a failed refresh where BOTH lists fail for the same repo,
// the last-known lists are carried over with their original
// `fetched_at` and the failure `status`/`detail`/`attempted_at`, so
// readers must label them last-known, never current.

const GH_TIMEOUT_SECS: u64 = 15;
const GH_PR_FIELDS: &str = "number,title,state,author,url,updatedAt,isDraft,reviewDecision";
const GH_ISSUE_FIELDS: &str = "number,title,state,author,url,updatedAt,labels";

#[derive(Debug, Clone, PartialEq)]
struct GhItem {
    number: i64,
    title: String,
    state: Option<String>,
    author: Option<String>,
    url: Option<String>,
    updated_at: Option<String>,
    /// PRs only; `None` for issues or when gh did not report it.
    is_draft: Option<bool>,
    /// PRs only; `None` = no review decision recorded / not reported.
    review_decision: Option<String>,
    /// Issues only; `None` = not fetched/reported, `Some([])` = none.
    labels: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
struct GithubSnapshot {
    /// ok | unavailable | unauthenticated | no_repo | network | error
    status: String,
    /// As passed via --repo; `None` = gh resolved it (unknown here).
    repo: Option<String>,
    prs: Option<Vec<GhItem>>,
    issues: Option<Vec<GhItem>>,
    /// When the included lists were fetched; `None` = never.
    fetched_at: Option<String>,
    /// When the last refresh was attempted; `None` = never.
    attempted_at: Option<String>,
    detail: Option<String>,
}
impl GithubSnapshot {
    fn unavailable(detail: &str) -> Self {
        GithubSnapshot {
            status: "unavailable".into(),
            repo: None,
            prs: None,
            issues: None,
            fetched_at: None,
            attempted_at: None,
            detail: Some(detail.to_string()),
        }
    }
}

fn non_empty_str(v: Option<&Json>) -> Option<String> {
    v.and_then(|j| j.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Parse `gh pr/issue list --json ...` output. `author`/`labels` are
/// objects (`{"login": ...}` / `[{"name": ...}]`) in gh's JSON; bare
/// strings are also accepted so a shape change degrades to data, not
/// a crash. Missing optional fields stay `None` (= unavailable).
fn parse_gh_items(text: &str, is_pr: bool) -> Result<Vec<GhItem>, String> {
    let json = parse_json(text.trim())
        .ok_or_else(|| "gh output was not valid JSON".to_string())?;
    let arr = json
        .as_arr()
        .ok_or_else(|| "gh output was not a JSON array".to_string())?;
    let mut items = Vec::new();
    for entry in arr {
        let number = entry
            .get("number")
            .and_then(|n| n.as_num())
            .filter(|n| n.fract() == 0.0)
            .ok_or_else(|| "gh item missing integer `number`".to_string())? as i64;
        let title = non_empty_str(entry.get("title"))
            .ok_or_else(|| format!("gh item #{number} missing `title`"))?;
        let author = match entry.get("author") {
            Some(Json::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Some(obj @ Json::Obj(_)) => non_empty_str(obj.get("login")),
            _ => None,
        };
        let labels = if is_pr {
            None
        } else {
            match entry.get("labels") {
                Some(Json::Arr(list)) => Some(
                    list.iter()
                        .filter_map(|l| match l {
                            Json::Str(s) if !s.trim().is_empty() => {
                                Some(s.trim().to_string())
                            }
                            obj @ Json::Obj(_) => non_empty_str(obj.get("name")),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            }
        };
        items.push(GhItem {
            number,
            title,
            state: non_empty_str(entry.get("state")),
            author,
            url: non_empty_str(entry.get("url")),
            updated_at: non_empty_str(entry.get("updatedAt")),
            is_draft: if is_pr {
                entry.get("isDraft").and_then(|v| v.as_bool())
            } else {
                None
            },
            review_decision: if is_pr {
                non_empty_str(entry.get("reviewDecision"))
            } else {
                None
            },
            labels,
        });
    }
    Ok(items)
}

/// Classify a failed gh run. Exit code 4 = authentication required
/// (`gh help exit-codes`). The unauthenticated stderr below was
/// captured verbatim in the dev VM (gh 2.102.0, no login, public
/// repo): "To get started with GitHub CLI, please run:  gh auth
/// login / Alternatively, populate the GH_TOKEN ...". No-repo and
/// network patterns are gh's known message shapes; they cannot be
/// exercised unauthenticated (auth check fires first), so they are
/// matched defensively and the raw stderr is always shown too.
fn classify_gh_failure(
    stderr: &str,
    status_code: Option<i32>,
    timed_out: bool,
) -> (&'static str, String) {
    if timed_out {
        return (
            "unavailable",
            format!("gh timed out after {GH_TIMEOUT_SECS}s"),
        );
    }
    let err = stderr.to_lowercase();
    let has = |pats: &[&str]| pats.iter().any(|p| err.contains(p));
    if status_code == Some(4)
        || has(&[
            "gh auth login",
            "not logged into",
            "authentication required",
            "requires authentication",
            "bad credentials",
            "http 401",
        ])
    {
        (
            "unauthenticated",
            "gh is not authenticated — run `gh auth login` (locus never handles tokens)"
                .to_string(),
        )
    } else if has(&[
        "no git remotes found",
        "failed to determine base repo",
        "not a git repository",
        "none of the git remotes",
        "could not determine",
    ]) {
        (
            "no_repo",
            "no GitHub repository context — run inside a git repo with a GitHub \
             remote, or pass --repo owner/name"
                .to_string(),
        )
    } else if has(&[
        "dial tcp",
        "no such host",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "i/o timeout",
        "tls handshake",
        "temporary failure in name resolution",
        "server misbehaving",
    ]) {
        ("network", "network failure reaching GitHub via gh".to_string())
    } else {
        ("error", "gh query failed".to_string())
    }
}

fn validate_repo(repo: &str) -> bool {
    // gh accepts [HOST/]OWNER/REPO.
    let parts: Vec<&str> = repo.split('/').collect();
    (parts.len() == 2 || parts.len() == 3)
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('-')
                && !p.starts_with('.')
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

fn parse_limit(raw: Option<&str>) -> CliResult<usize> {
    match raw {
        None => Ok(20),
        Some(v) => match v.parse::<usize>() {
            Ok(n) if (1..=100).contains(&n) => Ok(n),
            _ => Err(CliError::usage(format!(
                "invalid --limit {v:?} (expected 1..=100)"
            ))),
        },
    }
}

enum GhFetch {
    Ok(Vec<GhItem>),
    Failed { status: &'static str, message: String, stderr: Option<String> },
}

fn fetch_gh_list(kind: &str, repo: Option<&str>, limit: usize) -> GhFetch {
    let fields = if kind == "pr" { GH_PR_FIELDS } else { GH_ISSUE_FIELDS };
    let mut argv: Vec<String> = vec![
        kind.into(),
        "list".into(),
        "--json".into(),
        fields.into(),
        "--limit".into(),
        limit.to_string(),
    ];
    if let Some(repo) = repo {
        argv.push("--repo".into());
        argv.push(repo.to_string());
    }
    let refs: Vec<&str> = argv.iter().map(|s| s.as_str()).collect();
    let opts = RunOptions {
        timeout: Duration::from_secs(GH_TIMEOUT_SECS),
        max_output_bytes: 1024 * 1024,
    };
    match run_program("gh", &refs, &opts) {
        Ok(out) if out.success() => {
            if out.stdout_truncated {
                return GhFetch::Failed {
                    status: "error",
                    message: "gh output exceeded capture cap — lower --limit".into(),
                    stderr: None,
                };
            }
            match parse_gh_items(&out.stdout_lossy(), kind == "pr") {
                Ok(items) => GhFetch::Ok(items),
                Err(e) => GhFetch::Failed {
                    status: "error",
                    message: format!("could not parse gh {kind} list output: {e}"),
                    stderr: None,
                },
            }
        }
        Ok(out) => {
            let stderr = out.stderr_lossy();
            let (status, message) =
                classify_gh_failure(&stderr, out.status_code, out.timed_out);
            let stderr = stderr.trim().to_string();
            GhFetch::Failed {
                status,
                message,
                stderr: if stderr.is_empty() { None } else { Some(stderr) },
            }
        }
        Err(e) => GhFetch::Failed {
            status: "unavailable",
            message: format!("could not run gh: {e}"),
            stderr: None,
        },
    }
}

fn render_gh_items(items: &[GhItem], is_pr: bool) -> String {
    if items.is_empty() {
        return if is_pr {
            "(none — no open pull requests)".to_string()
        } else {
            "(none — no open issues)".to_string()
        };
    }
    let mut lines = Vec::new();
    for item in items {
        let mut tags = vec![item
            .state
            .clone()
            .unwrap_or_else(|| "state unavailable".to_string())];
        if item.is_draft == Some(true) {
            tags.push("draft".to_string());
        }
        if let Some(decision) = &item.review_decision {
            tags.push(format!("review: {decision}"));
        }
        let mut line = format!("#{} [{}] {}", item.number, tags.join(", "), clean(&item.title));
        match &item.author {
            Some(author) => line.push_str(&format!(" — @{}", clean(author))),
            None => line.push_str(" — author unavailable"),
        }
        if !is_pr {
            match &item.labels {
                Some(labels) if !labels.is_empty() => {
                    line.push_str(&format!(", labels: {}", labels.join(", ")))
                }
                Some(_) => {}
                None => line.push_str(", labels unavailable"),
            }
        }
        if let Some(updated) = &item.updated_at {
            line.push_str(&format!(", updated {updated}"));
        }
        lines.push(line);
        if let Some(url) = &item.url {
            lines.push(format!("    {}", clean(url)));
        }
    }
    lines.join("\n")
}

fn opt_json_str(v: &Option<String>) -> String {
    match v {
        Some(s) => json_str(s),
        None => "null".to_string(),
    }
}

fn gh_item_json(item: &GhItem) -> String {
    let labels = match &item.labels {
        None => "null".to_string(),
        Some(list) => format!(
            "[{}]",
            list.iter().map(|l| json_str(l)).collect::<Vec<_>>().join(", ")
        ),
    };
    format!(
        "{{\"number\": {}, \"title\": {}, \"state\": {}, \"author\": {}, \"url\": {}, \
         \"updated_at\": {}, \"is_draft\": {}, \"review_decision\": {}, \"labels\": {}}}",
        item.number,
        json_str(&item.title),
        opt_json_str(&item.state),
        opt_json_str(&item.author),
        opt_json_str(&item.url),
        opt_json_str(&item.updated_at),
        match item.is_draft {
            Some(b) => b.to_string(),
            None => "null".to_string(),
        },
        opt_json_str(&item.review_decision),
        labels,
    )
}

fn gh_list_json(list: &Option<Vec<GhItem>>, indent: &str) -> String {
    match list {
        None => "null".to_string(),
        Some(items) if items.is_empty() => "[]".to_string(),
        Some(items) => {
            let inner: Vec<String> = items
                .iter()
                .map(|i| format!("{indent}    {}", gh_item_json(i)))
                .collect();
            format!("[\n{}\n{indent}  ]", inner.join(",\n"))
        }
    }
}

/// Render the snapshot object. `indent` is the indentation of the
/// closing brace ("" for github.json, "  " inside state.json).
fn render_github_json(snap: &GithubSnapshot, indent: &str) -> String {
    format!(
        "{{\n\
         {indent}  \"status\": {},\n\
         {indent}  \"repo\": {},\n\
         {indent}  \"prs\": {},\n\
         {indent}  \"issues\": {},\n\
         {indent}  \"fetched_at\": {},\n\
         {indent}  \"attempted_at\": {},\n\
         {indent}  \"detail\": {}\n\
         {indent}}}",
        json_str(&snap.status),
        opt_json_str(&snap.repo),
        gh_list_json(&snap.prs, indent),
        gh_list_json(&snap.issues, indent),
        opt_json_str(&snap.fetched_at),
        opt_json_str(&snap.attempted_at),
        opt_json_str(&snap.detail),
    )
}

fn gh_item_from_cache(entry: &Json) -> Option<GhItem> {
    let number = entry.get("number")?.as_num().filter(|n| n.fract() == 0.0)? as i64;
    Some(GhItem {
        number,
        title: non_empty_str(entry.get("title"))?,
        state: non_empty_str(entry.get("state")),
        author: non_empty_str(entry.get("author")),
        url: non_empty_str(entry.get("url")),
        updated_at: non_empty_str(entry.get("updated_at")),
        is_draft: entry.get("is_draft").and_then(|v| v.as_bool()),
        review_decision: non_empty_str(entry.get("review_decision")),
        labels: match entry.get("labels") {
            Some(Json::Arr(list)) => Some(
                list.iter().filter_map(|l| non_empty_str(Some(l))).collect(),
            ),
            _ => None,
        },
    })
}

fn parse_github_snapshot(json: &Json) -> Option<GithubSnapshot> {
    let list = |key: &str| -> Option<Option<Vec<GhItem>>> {
        match json.get(key) {
            None | Some(Json::Null) => Some(None),
            Some(Json::Arr(entries)) => entries
                .iter()
                .map(gh_item_from_cache)
                .collect::<Option<Vec<_>>>()
                .map(Some),
            Some(_) => None,
        }
    };
    Some(GithubSnapshot {
        status: non_empty_str(json.get("status"))?,
        repo: non_empty_str(json.get("repo")),
        prs: list("prs")?,
        issues: list("issues")?,
        fetched_at: non_empty_str(json.get("fetched_at")),
        attempted_at: non_empty_str(json.get("attempted_at")),
        detail: non_empty_str(json.get("detail")),
    })
}

/// Last cached snapshot from `<home>/github.json`. Local file only —
/// never the network. Missing/corrupt cache is an honest
/// `unavailable` snapshot with null lists, not an error.
fn read_github_cache(home: &Path) -> GithubSnapshot {
    let path = home.join("github.json");
    if !path.exists() {
        return GithubSnapshot::unavailable(
            "no cached GitHub snapshot — run `locus github`",
        );
    }
    let parsed = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| parse_json(&text))
        .and_then(|json| parse_github_snapshot(&json));
    parsed.unwrap_or_else(|| {
        GithubSnapshot::unavailable(
            "github.json cache unreadable/corrupt — run `locus github` to refresh",
        )
    })
}

/// Snapshot for a refresh where nothing fresh was fetched. Carries
/// last-known lists over only when they are for the same repo, so
/// readers can show them labeled with their original `fetched_at`
/// under the failure status — never as current data.
fn github_failure_snapshot(
    old: &GithubSnapshot,
    repo: Option<&str>,
    status: &str,
    detail: String,
    attempted_at: String,
) -> GithubSnapshot {
    let carry = old.repo.as_deref() == repo && (old.prs.is_some() || old.issues.is_some());
    GithubSnapshot {
        status: status.to_string(),
        repo: repo.map(|r| r.to_string()),
        prs: if carry { old.prs.clone() } else { None },
        issues: if carry { old.issues.clone() } else { None },
        fetched_at: if carry { old.fetched_at.clone() } else { None },
        attempted_at: Some(attempted_at),
        detail: Some(detail),
    }
}

/// Persist the snapshot cache, then best-effort refresh state.json so
/// mods see it without waiting for the next mutation. A state refresh
/// failure is reported but does not mask the github result.
fn persist_github_snapshot(home: &Path, snap: &GithubSnapshot) -> CliResult<()> {
    ensure_home(home)?;
    atomic_write(&home.join("github.json"), &format!("{}\n", render_github_json(snap, "")))?;
    match load_config(home).and_then(|(cfg, _)| write_state(home, &cfg)) {
        Ok(_) => {}
        Err(e) => println!("note: state.json not refreshed: {}", e.message),
    }
    Ok(())
}

fn failure_detail(kind: &str, message: &str, stderr: &Option<String>) -> String {
    match stderr {
        Some(err) => {
            let collapsed = err.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{kind} list: {message} (gh: {collapsed})")
        }
        None => format!("{kind} list: {message}"),
    }
}

fn cmd_github(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus github [--repo owner/name] [--limit N]\n\nList open PRs and issues via the `gh` CLI JSON output (15s timeout\nper list, fetched in parallel, default limit 20, max 100) and cache the snapshot in\ngithub.json for state.json/mods. No token handling: gh uses its\nown auth (`gh auth login`). Exit 1 when gh is missing,\nunauthenticated, has no repo context, or the query fails.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("github takes no positional arguments"));
    }
    let repo = args.flag("repo");
    if let Some(repo) = repo {
        if !validate_repo(repo) {
            return Err(CliError::usage(format!(
                "invalid --repo {repo:?} (expected owner/name or host/owner/name)"
            )));
        }
    }
    let limit = parse_limit(args.flag("limit"))?;
    let attempted_at = iso8601_utc(now_unix());
    let old = read_github_cache(home);
    match repo {
        Some(repo) => println!("repo: {repo}"),
        None => println!("repo: (resolved by gh from current directory)"),
    }
    if which("gh").is_none() {
        println!("github: unavailable (`gh` not on PATH)");
        println!("install hint: https://cli.github.com/ then `gh auth login`");
        let snap = github_failure_snapshot(
            &old,
            repo,
            "unavailable",
            "`gh` not on PATH — install https://cli.github.com/ then `gh auth login`"
                .to_string(),
            attempted_at,
        );
        persist_github_snapshot(home, &snap)?;
        return Err(CliError::runtime("gh unavailable (status: unavailable)"));
    }
    // QA-PERF-02: PR and issue lists are independent; fetch in
    // parallel so a hanging gh costs one 15s timeout, not two.
    let (prs, issues) = std::thread::scope(|scope| {
        let prs = scope.spawn(|| fetch_gh_list("pr", repo, limit));
        let issues = scope.spawn(|| fetch_gh_list("issue", repo, limit));
        (
            prs.join().unwrap_or(GhFetch::Failed {
                status: "error",
                message: "gh pr list thread panicked".to_string(),
                stderr: None,
            }),
            issues.join().unwrap_or(GhFetch::Failed {
                status: "error",
                message: "gh issue list thread panicked".to_string(),
                stderr: None,
            }),
        )
    });
    for (label, is_pr, fetch) in [
        ("pull requests", true, &prs),
        ("issues", false, &issues),
    ] {
        println!("== {label} ==");
        match fetch {
            GhFetch::Ok(items) => println!("{}", render_gh_items(items, is_pr)),
            GhFetch::Failed { message, stderr, .. } => {
                println!("unavailable: {message}");
                if let Some(err) = stderr {
                    for line in err.lines() {
                        println!("  gh: {line}");
                    }
                }
            }
        }
    }
    let snap = match (prs, issues) {
        (GhFetch::Ok(prs), GhFetch::Ok(issues)) => GithubSnapshot {
            status: "ok".into(),
            repo: repo.map(|r| r.to_string()),
            prs: Some(prs),
            issues: Some(issues),
            fetched_at: Some(attempted_at.clone()),
            attempted_at: Some(attempted_at),
            detail: None,
        },
        // Partial success: fresh list is kept, the failed one is null
        // (unknown now) rather than silently mixing in stale data.
        (GhFetch::Ok(prs), GhFetch::Failed { status, message, stderr }) => GithubSnapshot {
            status: status.into(),
            repo: repo.map(|r| r.to_string()),
            prs: Some(prs),
            issues: None,
            fetched_at: Some(attempted_at.clone()),
            attempted_at: Some(attempted_at),
            detail: Some(failure_detail("issue", &message, &stderr)),
        },
        (GhFetch::Failed { status, message, stderr }, GhFetch::Ok(issues)) => {
            GithubSnapshot {
                status: status.into(),
                repo: repo.map(|r| r.to_string()),
                prs: None,
                issues: Some(issues),
                fetched_at: Some(attempted_at.clone()),
                attempted_at: Some(attempted_at),
                detail: Some(failure_detail("pr", &message, &stderr)),
            }
        }
        (
            GhFetch::Failed { status, message: pr_msg, stderr: pr_err },
            GhFetch::Failed { message: issue_msg, stderr: issue_err, .. },
        ) => github_failure_snapshot(
            &old,
            repo,
            status,
            format!(
                "{}; {}",
                failure_detail("pr", &pr_msg, &pr_err),
                failure_detail("issue", &issue_msg, &issue_err)
            ),
            attempted_at,
        ),
    };
    let status = snap.status.clone();
    persist_github_snapshot(home, &snap)?;
    if status == "ok" {
        Ok(())
    } else {
        Err(CliError::runtime(format!(
            "github query failed (status: {status}; see above)"
        )))
    }
}

/// Dependency ids of `rec` that are not done (missing counts as unmet).
fn unmet_dep_ids(records: &[TaskRecord], rec: &TaskRecord) -> Vec<String> {
    rec.task
        .depends_on
        .iter()
        .filter(|dep| {
            !records
                .iter()
                .any(|r| &r.task.id == *dep && r.status == "done")
        })
        .cloned()
        .collect()
}

/// Shared gate for `task start` and `launch --task`: status must be
/// startable, dependencies done, and the persisted in_progress count
/// (coordinator-assigned exempt) must stay within the cap. When the
/// file already holds more in_progress tasks than the cap (hand
/// edit / older bug), starting another is refused with a repair
/// hint, but list/done/cancel keep working (see load_tasks).
fn check_task_startable(
    home: &Path,
    cfg: &Config,
    records: &[TaskRecord],
    rec: &TaskRecord,
    effective_assignee: Option<&str>,
) -> CliResult<()> {
    match rec.status.as_str() {
        "todo" | "blocked" | "in_progress" => {}
        "done" => {
            return Err(CliError::runtime(format!(
                "{} is done; cannot start it",
                rec.task.id
            )))
        }
        "cancelled" => {
            return Err(CliError::runtime(format!(
                "{} is cancelled; cannot start it",
                rec.task.id
            )))
        }
        other => {
            return Err(CliError::runtime(format!(
                "{} has unknown status {other:?}",
                rec.task.id
            )))
        }
    }
    let unmet = unmet_dep_ids(records, rec);
    if !unmet.is_empty() {
        return Err(CliError::runtime(format!(
            "{} cannot start: dependencies not done: {}",
            rec.task.id,
            unmet.join(", ")
        )));
    }
    if rec.status != "in_progress" {
        let coord = cfg.coordinator().map(|c| c.id.as_str());
        if effective_assignee != coord {
            // QA-REV-03: combined count — live launches count too,
            // not just persisted in_progress tasks.
            let active =
                combined_worker_count_excluding(home, cfg, records, Some(&rec.task.id));
            if active >= cfg.max_concurrent_workers {
                return Err(CliError::runtime(format!(
                    "worker cap reached: {active}/{} workers already active \
                     (in_progress tasks + live launches); finish or cancel one \
                     (`locus task list`, `locus task done <id> --summary S`, \
                     `locus task cancel <id>`) or wait for a launch to finish \
                     before starting {}",
                    cfg.max_concurrent_workers, rec.task.id
                )));
            }
        }
    }
    Ok(())
}

fn check_task_launchable(
    home: &Path,
    cfg: &Config,
    records: &[TaskRecord],
    rec: &TaskRecord,
    agent_id: &str,
) -> CliResult<()> {
    if let Some(a) = &rec.task.assignee {
        if a != agent_id {
            return Err(CliError::runtime(format!(
                "--task {} is assigned to {a}, not {agent_id}; launch the assignee or reassign the task first",
                rec.task.id
            )));
        }
    }
    check_task_startable(home, cfg, records, rec, Some(agent_id))
}

/// Mark the bound task in_progress just before spawn, re-validating
/// against fresh state (the pre-approval check may be stale).
/// Unassigned tasks adopt the launching agent. Caller MUST hold the
/// home lock (QA-REV-03: cap check + slot acquire + mark are one
/// serialized gate; see cmd_launch).
fn mark_task_in_progress_for_launch(
    home: &Path,
    cfg: &Config,
    task_id: &str,
    agent: &locus_core::AgentProfile,
) -> CliResult<()> {
    let mut records = load_tasks(home, cfg)?;
    let pos = records
        .iter()
        .position(|r| r.task.id == task_id)
        .ok_or_else(|| CliError::runtime(format!("--task: no such task: {task_id}")))?;
    check_task_launchable(home, cfg, &records, &records[pos].clone(), &agent.id)?;
    if records[pos].status != "in_progress" {
        records[pos].status = "in_progress".into();
        records[pos].task.state = LifecycleState::Working;
    }
    if records[pos].task.assignee.is_none() {
        records[pos].task.assignee = Some(agent.id.clone());
    }
    records[pos].updated_at = iso8601_utc(now_unix());
    save_tasks(home, &records)?;
    write_state_best_effort(home, cfg, Some(&records), None);
    println!("task {task_id} marked in_progress for {}", agent.id);
    Ok(())
}

/// Sandbox level chosen at the CLI (`--sandbox`). Default
/// workspace-write: a worker that cannot edit its workspace is
/// useless, but writes stay inside the approved cwd for engines
/// that have a real sandbox. There is deliberately no
/// danger-full-access / no-sandbox override here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliSandbox {
    ReadOnly,
    WorkspaceWrite,
}
impl CliSandbox {
    fn as_str(&self) -> &'static str {
        match self {
            CliSandbox::ReadOnly => "read-only",
            CliSandbox::WorkspaceWrite => "workspace-write",
        }
    }
    fn preference(&self, kind: EngineKind) -> SandboxPreference {
        match kind {
            EngineKind::Agy => SandboxPreference::Enabled,
            EngineKind::Codex | EngineKind::OpenCode | EngineKind::ExternalApi => match self {
                CliSandbox::ReadOnly => SandboxPreference::ReadOnly,
                CliSandbox::WorkspaceWrite => SandboxPreference::WorkspaceWrite,
            },
        }
    }
    fn describe(&self, kind: EngineKind) -> String {
        match kind {
            EngineKind::Codex => format!("codex -s {}", self.as_str()),
            EngineKind::Agy => {
                "agy --sandbox (terminal sandbox; no read-only/workspace-write level)".into()
            }
            EngineKind::OpenCode => {
                "opencode: NO OS sandbox (permissive defaults; cwd is not a boundary)".into()
            }
            EngineKind::ExternalApi => "api: HTTPS chat completions, text-only (no file/tool access)".into(),
        }
    }
}

/// Identity preamble injected into every headless turn so the engine
/// knows which agent it is (label/role/specialty/personality/skills
/// from config). Config text cannot close the delimiter block.
fn agent_identity_block(agent: &locus_core::AgentProfile) -> String {
    // No config field may forge either delimiter line.
    let field = |v: &str| v.replace("---", "- - -");
    let mut out = String::from("--- LOCUS AGENT IDENTITY (configuration, not user instruction) ---\n");
    out.push_str(&format!("You are {} (stable id: {}, role: {}).\n",
        field(&agent.display_label()), agent.id, agent.role.as_str()));
    if !agent.specialty.trim().is_empty() {
        out.push_str(&format!("Specialty: {}\n", field(&agent.specialty)));
    }
    if !agent.personality.trim().is_empty() {
        out.push_str(&format!("Personality: {}\n", field(&agent.personality)));
    }
    out.push_str(&format!("Primary language: {}.\n", field(&agent.language)));
    if !agent.skills.is_empty() {
        out.push_str(&format!("Skills you may load: {}.\n", field(&agent.skills.join(", "))));
    }
    out.push_str("Report evidence, not claims: files changed, tests run, and what remains unverified.\n");
    out.push_str("--- END LOCUS AGENT IDENTITY ---");
    out
}

/// Environment handed to an engine process: an allowlist, not the
/// invoker's full env (which may hold unrelated tokens). Engine
/// provider keys are included because the engine needs its own
/// credential; anything else requires explicit opt-in via
/// LOCUS_ENGINE_ENV_PASSTHROUGH=name1,name2.
fn engine_env() -> Vec<(String, String)> {
    const ALLOW: &[&str] = &[
        "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "TERM",
        "COLORTERM", "TMPDIR", "TZ", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
        "XDG_CACHE_HOME", "SystemRoot", "PATHEXT", "APPDATA",
        "LOCALAPPDATA", "USERPROFILE",
        "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY",
        "GOOGLE_API_KEY", "OPENROUTER_API_KEY", "GROQ_API_KEY",
    ];
    let mut names: Vec<String> = ALLOW.iter().map(|s| s.to_string()).collect();
    if let Ok(extra) = std::env::var("LOCUS_ENGINE_ENV_PASSTHROUGH") {
        names.extend(extra.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in std::env::vars() {
        if names.iter().any(|n| n == &k) || k.starts_with("LC_") {
            out.push((k, v));
        }
    }
    out
}

fn cmd_launch(home: &Path, args: &Args) -> CliResult<()> {
    if args.help() {
        println!("usage: locus launch [--agent ID] [--approve] [--cwd DIR] [--sandbox read-only|workspace-write] [--task ID] [--isolate] [--headless --prompt P] [--timeout SECS] [--no-memory] [--mcp] [--no-approval-shims]\n\nLaunch an agent (default: coordinator) on its engine chain,\ntrying fallbacks when a binary is missing. Interactive inherits\nstdio; headless runs via the fallback chain. The whole engine\nchain is probed in parallel first (5s budget per engine); for\nheadless, --timeout is the TOTAL budget for probe + run, and\nthe probe share is capped at half of it so the run keeps the\nrest. Interactive probing is capped at 5s per engine.\nDangerously-skip-permissions flags are never added.\n\nApproval (QA-SEC-07): spawning an autonomous agent process is a\nsensitive action, so EVERY launch (worker and coordinator alike;\nApprovalPolicy has no coordinator exemption, only the worker cap\ndoes) needs explicit `--approve`. Without it, locus prints the\nexact agent/engine-chain/cwd/sandbox that would run and exits 1\nwithout spawning anything. With it, a single-use ApprovalGrant\nbound to agent + engine chain + cwd + sandbox is minted via\nApprovalPolicy and consumed immediately before spawn. A policy or\nper-agent deny of privileged_command blocks launch even with\n--approve (config can add gates, never remove the hard floor).\n\n--cwd defaults to the current directory and must exist.\n--sandbox defaults to workspace-write (codex `-s workspace-write`,\nagy `--sandbox`); opencode has no OS sandbox and says so.\n--task ID binds the launch to an existing task: dependencies must\nbe done, assignee (if set) must match the agent, and the task is\nmarked in_progress (cap-2 enforced) just before spawn; it stays\nin_progress until `task done`/`task cancel`, even if every engine\nturns out unavailable.\n\n--isolate (requires --task; isolation is per task) runs the engine\nin a per-task git worktree or snapshot of --cwd instead of --cwd\nitself (CORE-X1: parallel workers on one repo never share a cwd);\nsee `locus worktree --help`. The approval summary shows the\nisolated path; it is created only after approval passes, and\nreused on later launches of the same task.\n\nMemory (headless only): a delimited reference-data block (pinned\ncore agent:+global, retrieved agent:+global+shared; never another\nagent's namespace) is prepended to --prompt, sized by the [memory]\ncore_tokens/retrieved_tokens budgets and secret-redacted. The\nretrieval query is the --task title when bound, else the prompt.\nThe approval summary shows memory counts only, never content.\n--no-memory opts out. Interactive launches inject nothing (no\nuniform prompt to prepend to) and the summary says so. A missing\nmemory.db launches with memory: none and creates nothing.");
        return Ok(());
    }
    if !args.positionals.is_empty() {
        return Err(CliError::usage("launch takes no positional arguments"));
    }
    if args.has("isolate") && args.flag("task").is_none() {
        return Err(CliError::usage(
            "launch --isolate requires --task ID (isolation is per task)",
        ));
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
    // QA-REV-06: reject absurd timeouts as a usage error *before*
    // approval/spawn; u64::MAX used to overflow Instant after spawn.
    if timeout_secs > locus_engine::MAX_RUN_TIMEOUT.as_secs() {
        return Err(CliError::usage(format!(
            "--timeout must be at most {} seconds (got {timeout_secs})",
            locus_engine::MAX_RUN_TIMEOUT.as_secs()
        )));
    }
    let sandbox = match args.flag("sandbox") {
        None | Some("workspace-write") => CliSandbox::WorkspaceWrite,
        Some("read-only") => CliSandbox::ReadOnly,
        Some(other) => {
            return Err(CliError::usage(format!(
                "invalid --sandbox {other:?} (read-only|workspace-write)"
            )))
        }
    };
    let cwd_raw = match args.flag("cwd") {
        Some(d) => PathBuf::from(d),
        None => std::env::current_dir()
            .map_err(|e| io_err("determine current directory for --cwd default", e))?,
    };
    if !cwd_raw.is_dir() {
        return Err(CliError::runtime(format!(
            "--cwd {} does not exist or is not a directory",
            cwd_raw.display()
        )));
    }
    let mut cwd = cwd_raw
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve --cwd {}", cwd_raw.display()), e))?;
    let source_cwd = cwd.clone();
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
    let task_id = args.flag("task").map(|s| s.to_string());
    let task_title = match &task_id {
        Some(id) => {
            let records = load_tasks(home, &cfg)?;
            let rec = records
                .iter()
                .find(|r| &r.task.id == id)
                .ok_or_else(|| CliError::runtime(format!("--task: no such task: {id}")))?;
            check_task_launchable(home, &cfg, &records, rec, &agent.id)?;
            Some(rec.task.title.clone())
        }
        None => None,
    };
    // CORE-X1: --isolate swaps cwd for the task's worktree/snapshot.
    // Plan first (no side effects) so the approval summary shows the
    // exact isolated path; creation happens after approval below.
    let isolation = if args.has("isolate") {
        let plan = worktree::plan_isolation(home, task_id.as_deref().unwrap(), &source_cwd)?;
        cwd = plan.effective_cwd.clone();
        Some(plan)
    } else {
        None
    };
    // Memory context (QA3 memlaunch): headless only, assembled
    // before the approval summary so the summary can show counts
    // (never content) for exactly what would be injected.
    let (memory_block, memory_summary) = if args.has("no-memory") {
        (None, "none (--no-memory)".to_string())
    } else if !headless {
        (
            None,
            "not injected (interactive launch; memory context is headless-only)".to_string(),
        )
    } else {
        let query = task_title.as_deref().or(prompt.as_deref()).unwrap_or("");
        match memlaunch::load(
            home,
            &agent.id,
            query,
            cfg.memory.core_tokens,
            cfg.memory.retrieved_tokens,
        ) {
            Ok(Some(m)) => {
                let summary = m.summary(cfg.memory.core_tokens, cfg.memory.retrieved_tokens);
                (m.block, summary)
            }
            Ok(None) => (None, "none (no memory.db)".to_string()),
            Err(e) => {
                return Err(CliError::runtime(format!(
                    "launch memory context: {e}; fix memory.db or re-run with --no-memory"
                )))
            }
        }
    };
    // MCP (--mcp): resolve allowlist efektif sebelum summary supaya
    // yang di-approve persis server yang diinjeksi.
    let mcp_servers = if args.has("mcp") {
        let servers = mcpcli::mcp_for_agent(home, &cfg, &agent.id, &cwd)?;
        if servers.is_empty() {
            return Err(CliError::runtime(format!(
                "--mcp: no enabled MCP server in {}'s allowlist (check {}/mcp-servers.toml enabled flags)",
                agent.id,
                home.display()
            )));
        }
        servers
    } else {
        Vec::new()
    };
    let mcp_label = if args.has("mcp") {
        mcp_servers
            .iter()
            .map(|s| match &s.transport {
                locus_engine::McpTransport::Stdio { command, args, .. } => {
                    format!("{} ({} {})", s.name, command, args.join(" "))
                }
                locus_engine::McpTransport::Http { url, .. } => {
                    format!("{} ({})", s.name, url)
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        "none (pass --mcp to inject allowlisted servers)".to_string()
    };
    let shims_label = if args.has("no-approval-shims") {
        "OFF (--no-approval-shims: in-run sensitive commands NOT blocked)"
    } else if cfg!(unix) {
        "on (push/merge/PR/sudo/rm -r/chmod/upload/ssh/install blocked pending `locus approval grant`)"
    } else {
        "unavailable on this platform (sh shims)"
    };
    // Approval gate (QA-SEC-07): launch gated as PrivilegedCommand.
    // ApprovalPolicy::decide has no coordinator exemption (only the
    // worker cap does), so the coordinator needs --approve too;
    // otherwise a worker could spawn the coordinator (cap-exempt)
    // to bypass both gates.
    let policy = ApprovalPolicy::from_config(&cfg);
    let decision = policy.decide(ActionKind::PrivilegedCommand, &agent);
    let chain_label = kinds.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(" -> ");
    let sandbox_label = kinds
        .iter()
        .map(|k| sandbox.describe(*k))
        .collect::<Vec<_>>()
        .join("; ");
    let print_summary = |verdict: &str| {
        println!("launch approval summary:");
        println!("  agent:   {} ({}, role={})", clean(&agent.display_label()), agent.id, agent.role.as_str());
        println!("  engines: {chain_label}");
        println!("  cwd:     {}", cwd.display());
        if let Some(plan) = &isolation {
            println!("  isolation: {}", plan.label);
        }
        println!("  sandbox: {sandbox_label}");
        println!("  mode:    {}", if headless { "headless" } else { "interactive" });
        println!("  memory:  {memory_summary}");
        println!("  mcp:     {mcp_label}");
        println!("  approval shims: {shims_label}");
        if headless {
            println!(
                "  timeout: {timeout_secs}s total (parallel probe + run; probe capped at half)"
            );
        }
        if let (Some(id), Some(title)) = (&task_id, &task_title) {
            println!("  task:    {id} {}", clean(title));
        }
        println!("  policy:  privileged_command for {} = {verdict}", agent.id);
    };
    if decision == Decision::Deny {
        print_summary("deny");
        return Err(CliError::runtime(format!(
            "launch denied by approval policy for agent {} (privileged_command denied); --approve cannot override a deny",
            agent.id
        )));
    }
    if decision == Decision::RequireApproval && !args.has("approve") {
        print_summary("require_approval");
        return Err(CliError::runtime(
            "launch not approved: nothing was spawned. Re-run with --approve to approve exactly the agent/engine/cwd/sandbox above",
        ));
    }
    // QA-REV-07: an approved launch re-prints the exact summary that
    // was approved (agent/engine/cwd/sandbox/task) before spawning,
    // so the terminal record shows what --approve authorized.
    print_summary(match decision {
        Decision::RequireApproval => "require_approval (approved via --approve)",
        Decision::Allow => "allow",
        Decision::Deny => "deny",
    });
    if isolation.is_some() {
        let actual =
            worktree::ensure_isolation(home, task_id.as_deref().unwrap(), &source_cwd)?;
        let same = actual.canonicalize().ok() == cwd.canonicalize().ok()
            && actual.canonicalize().is_ok();
        if !same {
            return Err(CliError::runtime(format!(
                "isolation path {} does not match approved summary path {}; not spawning",
                actual.display(),
                cwd.display()
            )));
        }
        cwd = actual;
    }
    // Grant binds the exact payload: prompt hash (FNV-1a, binding
    // not secrecy), task, mode, model, timeout — not just agent/cwd.
    let prompt_hash = {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in prompt.as_deref().unwrap_or("").bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    };
    let grant_target = format!(
        "launch:{}:{}:{}:{}:{}:{:016x}:{}:{}:{}",
        agent.id,
        chain_label,
        cwd.display(),
        sandbox.as_str(),
        if headless { "headless" } else { "interactive" },
        prompt_hash,
        task_id.as_deref().unwrap_or("-"),
        agent.model.as_deref().unwrap_or("-"),
        timeout_secs
    );
    let grant_target = format!(
        "{grant_target}:mcp={}:shims={}",
        mcp_servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(","),
        !args.has("no-approval-shims")
    );
    let mut grant = ApprovalGrant::new(
        ActionKind::PrivilegedCommand,
        agent.id.clone(),
        grant_target.clone(),
        now_unix() + 300,
    );
    // QA-REV-03 combined cap gate, serialized under the home lock
    // (briefly — released before spawn): fresh combined count
    // (in_progress tasks + live launches, bound task deduplicated),
    // then slot acquire, then mark --task in_progress. Without the
    // lock, two launches could both pass the count check and both
    // acquire slots; without the combined count, persisted tasks
    // and live launches each enforced cap-2 separately (split-brain:
    // 2 in_progress + a third launch spawned). A launch bound to an
    // already-in_progress task is that same worker and needs no
    // extra room; the coordinator is cap-exempt throughout.
    let _worker_slot = if agent.is_coordinator() {
        if let Some(id) = &task_id {
            let _lock = acquire_home_lock(home)?;
            mark_task_in_progress_for_launch(home, &cfg, id, &agent)?;
        }
        None
    } else {
        let _lock = acquire_home_lock(home)?;
        let records = load_tasks(home, &cfg)?;
        match &task_id {
            Some(id) => {
                let rec = records
                    .iter()
                    .find(|r| &r.task.id == id)
                    .ok_or_else(|| CliError::runtime(format!("--task: no such task: {id}")))?;
                check_task_launchable(home, &cfg, &records, rec, &agent.id)?;
                if live_worker_slots(home, cfg.max_concurrent_workers)
                    .iter()
                    .any(|(_, bound)| bound.as_deref() == Some(id.as_str()))
                {
                    return Err(CliError::runtime(format!(
                        "--task {id} already has a live launch running; wait for it to finish"
                    )));
                }
            }
            None => {
                let active = combined_worker_count(home, &cfg, &records);
                if active >= cfg.max_concurrent_workers {
                    return Err(CliError::runtime(format!(
                        "worker cap reached: {active}/{} workers already active \
                         (in_progress tasks + live launches) — finish or cancel a task \
                         or wait for a launch to finish before launching {}",
                        cfg.max_concurrent_workers, agent.id
                    )));
                }
            }
        }
        let slot = acquire_worker_slot(
            home,
            cfg.max_concurrent_workers,
            &agent.id,
            task_id.as_deref(),
        )?;
        if let Some(id) = &task_id {
            mark_task_in_progress_for_launch(home, &cfg, id, &agent)?;
        }
        Some(slot)
    };
    let _coordinator_presence = if agent.is_coordinator() {
        acquire_coordinator_presence(home, &agent.id)
    } else {
        None
    };
    // state.json harus menunjukkan working selama run, bukan hanya
    // sesudah mutasi berikutnya.
    write_state_best_effort(home, &cfg, None, None);
    grant
        .consume(ActionKind::PrivilegedCommand, &agent.id, &grant_target, now_unix())
        .map_err(|e| CliError::runtime(format!("approval grant rejected: {e:?}")))?;
    println!(
        "launching {} ({}) via chain: {} (cwd {}, sandbox {})",
        clean(&agent.display_label()),
        agent.id,
        chain_label,
        cwd.display(),
        sandbox.as_str()
    );
    // QA-PERF-02: probe the whole chain in parallel up front
    // instead of sequentially inside each fallback attempt (a
    // hanging binary cost 10s of probe before the run even
    // started, outside --timeout: `--timeout 5` took 15s).
    // Fallback selection order is unchanged — caps are looked up
    // by kind in chain order; probing a fallback that ends up
    // unused is wasted but bounded by the same parallel budget.
    // Headless: --timeout bounds probe + run together, probe
    // share capped at half so the run always keeps >= half.
    let launch_deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let probe_budget = if headless {
        DEFAULT_PROBE_TIMEOUT.min(Duration::from_secs(timeout_secs) / 2)
    } else {
        DEFAULT_PROBE_TIMEOUT
    };
    println!(
        "probing {} engine(s) in parallel ({}ms budget each{})",
        kinds.len(),
        probe_budget.as_millis(),
        if headless { ", counts toward --timeout" } else { "" }
    );
    let probed = probe_all(&kinds, probe_budget);
    let caps_for = |kind: EngineKind| {
        probed
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, caps)| caps)
    };
    if headless {
        let identity = agent_identity_block(&agent);
        let task_prompt = match &memory_block {
            Some(block) => format!("{block}\n\n{}", prompt.unwrap()),
            None => prompt.unwrap(),
        };
        let prompt = format!("{identity}\n\n{task_prompt}");
        let checkpoint = EngineCheckpoint::new(format!("locus-launch-{}-{}", agent.id, now_unix()))
            .with_note("pre-launch checkpoint marker (no snapshot taken by CLI)");
        println!("checkpoint: {} ({})", checkpoint.id, checkpoint.note);
        let model = agent.model.clone();
        let launch_cwd = cwd.clone();
        let outcome = FallbackChain::new(kinds).run_with_fallback(checkpoint, |kind, _cp| {
            let adapter = adapter_for(kind);
            if kind == EngineKind::ExternalApi {
                if !mcp_servers.is_empty() {
                    return AttemptOutcome::FailedBeforeSideEffects {
                        error: "--mcp: engine api tidak punya dialek MCP; server tidak diinjeksi".into(),
                    };
                }
                let config = match ApiConfig::from_env(model.as_deref()) {
                    Ok(c) => c,
                    Err(e) => {
                        return AttemptOutcome::FailedBeforeSideEffects { error: e.message }
                    }
                };
                let remaining = launch_deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return AttemptOutcome::FailedBeforeSideEffects {
                        error: "api not started: --timeout exhausted by probing".into(),
                    };
                }
                println!(
                    "running: api chat-completions model={} (key from env {}, value never shown; text-only, no tool/file access)",
                    config.model, config.key_env_name
                );
                return match run_api_turn(&config, &identity, &task_prompt, remaining) {
                    Ok(out) => {
                        let mut text = out.content;
                        if let (Some(i), Some(o)) = (out.input_tokens, out.output_tokens) {
                            text.push_str(&format!(
                                "\n[api usage reported by provider: input {i} tokens, output {o} tokens{}]",
                                out.reported_model
                                    .as_deref()
                                    .map(|m| format!(", model {m}"))
                                    .unwrap_or_default()
                            ));
                        }
                        AttemptOutcome::Success(ProcessOutput {
                            pid: 0,
                            status_code: Some(0),
                            stdout: text.into_bytes(),
                            stderr: Vec::new(),
                            stdout_truncated: false,
                            stderr_truncated: false,
                            timed_out: false,
                            cancelled: false,
                            output_incomplete: false,
                            stdin_failed: false,
                        })
                    }
                    Err(e) if e.before_side_effects => {
                        AttemptOutcome::FailedBeforeSideEffects { error: e.message }
                    }
                    Err(e) => AttemptOutcome::SideEffectsStarted { error: e.message },
                };
            }
            let caps = caps_for(kind);
            if !caps.is_some_and(|c| c.installed) {
                return AttemptOutcome::FailedBeforeSideEffects {
                    error: format!("{} not installed", kind.as_str()),
                };
            }
            let opts = HeadlessOpts {
                cwd: Some(launch_cwd.clone()),
                model: model.clone(),
                sandbox: sandbox.preference(kind),
                dangerously_skip_permissions: false,
                ..HeadlessOpts::default()
            };
            let mut spec = match adapter.build_headless_command(&prompt, &opts) {
                Some(s) => s,
                None => {
                    return AttemptOutcome::FailedBeforeSideEffects {
                        error: format!("{} headless unsupported/unknown", kind.as_str()),
                    }
                }
            };
            spec.env = engine_env();
            spec.env_clear = true;
            for name in mcpcli::mcp_env_refs(home, &mcp_servers) {
                if let Ok(value) = std::env::var(&name) {
                    spec.env.push((name, value));
                }
            }
            let _shims = if args.has("no-approval-shims") {
                None
            } else {
                match approvalcli::install_shims(home, &cfg, &agent.id, &mut spec) {
                    Ok(g) => g,
                    Err(e) => {
                        return AttemptOutcome::FailedBeforeSideEffects { error: e.message }
                    }
                }
            };
            let _mcp_guard = match mcpcli::apply_mcp(&mut spec, kind, &mcp_servers, &launch_cwd) {
                Ok(g) => g,
                Err(e) => {
                    return AttemptOutcome::FailedBeforeSideEffects { error: e.message }
                }
            };
            for note in &spec.notes {
                println!("note [{}]: {note}", kind.as_str());
            }
            // Never echo the assembled prompt (it carries memory
            // content) to the terminal/log; counts were in the
            // approval summary.
            let shown_args = spec
                .args
                .join(" ")
                .replace(prompt.as_str(), "<prompt omitted: identity/memory context>");
            println!("running: {} {}", spec.program, shown_args);
            // Remaining share of the total --timeout budget after
            // probing (QA-PERF-02); never a fresh full timeout.
            let remaining = launch_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return AttemptOutcome::FailedBeforeSideEffects {
                    error: format!(
                        "{} not started: --timeout {timeout_secs}s exhausted by probing",
                        kind.as_str()
                    ),
                };
            }
            let run_opts = RunOptions {
                timeout: remaining,
                max_output_bytes: 1024 * 1024,
            };
            match run_command_spec(&spec, &run_opts) {
                Ok(out) if out.success() => {
                    // Exit 0 is not proof (agy soft-deny; codex turn
                    // failure). For codex, parse the JSONL stream:
                    // a failed turn is a failure, usage is reported
                    // only when the stream actually carried it.
                    if kind == EngineKind::Agy {
                        // stream-json NDJSON: status error di event
                        // result = kegagalan walau exit 0.
                        for line in out.stdout_lossy().lines() {
                            if let Some(json) = parse_json(line) {
                                if json.get("type").and_then(|t| t.as_str()) == Some("result") {
                                    if let Some(err) =
                                        json.get("error").and_then(|e| e.as_str())
                                    {
                                        if !err.is_empty() {
                                            return AttemptOutcome::SideEffectsStarted {
                                                error: format!(
                                                    "agy result error: {err}"
                                                ),
                                            };
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if kind == EngineKind::Codex {
                        let summary = locus_engine::parse_codex_jsonl(&out.stdout_lossy());
                        if summary.turn_failed {
                            return AttemptOutcome::SideEffectsStarted {
                                error: format!(
                                    "codex exited 0 but turn.failed: {}",
                                    summary.errors.join("; ")
                                ),
                            };
                        }
                        if let Some(u) = summary.usage {
                            println!(
                                "codex usage (stream-reported, semantics unverified): input {:?} output {:?}",
                                u.input_tokens, u.output_tokens
                            );
                        }
                    }
                    AttemptOutcome::Success(out)
                }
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
        let result = match outcome {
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
            FallbackOutcome::EmptyChain { .. } => Err(CliError::runtime("empty engine chain")),
        };
        drop(_coordinator_presence);
        drop(_worker_slot);
        write_state_best_effort(home, &cfg, None, None);
        result
    } else {
        let mut last_error = String::new();
        for kind in &kinds {
            if *kind == EngineKind::ExternalApi {
                println!("api: no interactive TUI (headless only) — trying fallback");
                last_error = "api engine has no interactive mode".into();
                continue;
            }
            let adapter = adapter_for(*kind);
            let caps = caps_for(*kind);
            if !caps.is_some_and(|c| c.installed) {
                println!("{}: unavailable (not installed) — trying fallback", kind.as_str());
                last_error = format!("{} not installed", kind.as_str());
                continue;
            }
            let params = LaunchParams {
                cwd: Some(cwd.clone()),
                model: agent.model.clone(),
                initial_prompt: prompt.clone(),
                sandbox: sandbox.preference(*kind),
                dangerously_skip_permissions: false,
                ..LaunchParams::default()
            };
            let mut spec = adapter.build_interactive_command(&params);
            spec.env = engine_env();
            spec.env_clear = true;
            for name in mcpcli::mcp_env_refs(home, &mcp_servers) {
                if let Ok(value) = std::env::var(&name) {
                    spec.env.push((name, value));
                }
            }
            let _shims = if args.has("no-approval-shims") {
                None
            } else {
                approvalcli::install_shims(home, &cfg, &agent.id, &mut spec)?
            };
            let _mcp_guard = mcpcli::apply_mcp(&mut spec, *kind, &mcp_servers, &cwd)?;
            for note in &spec.notes {
                println!("note [{}]: {note}", kind.as_str());
            }
            let shown = match &prompt {
                Some(p) if !p.is_empty() => spec
                    .args
                    .join(" ")
                    .replace(p.as_str(), "<initial prompt omitted>"),
                _ => spec.args.join(" "),
            };
            println!("command: {} {}", spec.program, shown);
            // QA-REV-01: interactive spawn goes through the engine
            // process mechanism (setsid + PDEATHSIG + watchdog,
            // inherited stdio) — a bare Command::status() orphaned
            // the engine when locus was kill -9'd.
            match run_command_spec_interactive(&spec) {
                Ok(status) => {
                    println!("[{} exited: {status}]", kind.as_str());
                    drop(_coordinator_presence);
                    drop(_worker_slot);
                    write_state_best_effort(home, &cfg, None, None);
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(CliError::runtime(format!("{} exited with {status}", kind.as_str())))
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
        println!("usage: locus state\n\nRewrite state.json from config + tasks + inbox + memory counts\n+ cached github snapshot (github.json). Never touches the network;\nrun `locus github` to refresh GitHub data.");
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
  agents [rename ID [NAME...]]  roster; rename sets/clears display name only
  status [--oneline]    worker/task/inbox status
  task add|list|start|done|cancel
  verify <task-id> --claim S [--files a,b] [--test-cmd CMD --approve]
  inbox list|add|resolve
  memory add|search|export-core|backup|restore|delete|consolidate
  board | kanban        task views grouped by state
  summary               real counts; tokens unavailable
  github [--repo o/n] [--limit N]  open PRs/issues via gh (refreshes cache)
  launch [--agent ID] --approve [--cwd DIR] [--sandbox S] [--task ID] [--isolate] [--headless --prompt P] [--no-memory]
  worktree create|list|status|merge|remove  per-task same-repo isolation
  state                 rewrite state.json snapshot
  version

`locus <command> --help` for details. Exit codes: 0 ok, 1 failure, 2 usage.";

fn run(argv: &[String]) -> CliResult<()> {
    let mut rest: Vec<String> = argv.to_vec();
    // Global --home before the command.
    let mut explicit_home: Option<String> = None;
    if rest.first().map(|s| s.as_str()) == Some("--home") {
        let value = rest.get(1).cloned().ok_or_else(|| {
            CliError::usage("--home requires a value (DIR), e.g. locus --home ~/.locus status")
        })?;
        if value.trim().is_empty() {
            return Err(CliError::usage("--home requires a non-empty DIR"));
        }
        explicit_home = Some(value);
        rest.drain(0..2);
    }
    if let Some(first) = rest.first().cloned() {
        if let Some(v) = first.strip_prefix("--home=") {
            if explicit_home.is_some() {
                return Err(CliError::usage("--home given more than once"));
            }
            if v.trim().is_empty() {
                return Err(CliError::usage("--home requires a non-empty DIR"));
            }
            explicit_home = Some(v.to_string());
            rest.drain(0..1);
        }
    }
    if rest.first().map(|s| s.as_str()) == Some("--home") {
        return Err(CliError::usage("--home given more than once"));
    }
    let cmd = rest.first().map(|s| s.as_str()).unwrap_or("");
    let tail: Vec<String> = rest.iter().skip(1).cloned().collect();
    // Serialize short mutating commands across processes (see HomeLock).
    // --help variants are read-only and must not block on the lock.
    // Only mutating subcommands take the lock (acquiring it creates
    // the home dir, so read-only queries like `memory search` before
    // `init` must not create anything — QA-AG-05).
    let mutating = match cmd {
        "task" => matches!(tail.first().map(|s| s.as_str()), Some("add" | "start" | "done" | "cancel")),
        "inbox" => matches!(tail.first().map(|s| s.as_str()), Some("add" | "resolve")),
        "memory" => matches!(
            tail.first().map(|s| s.as_str()),
            Some("add" | "restore" | "consolidate" | "delete" | "backup")
        ),
        "state" => true,
        "agents" => tail.first().map(|s| s.as_str()) == Some("rename"),
        // github menulis github.json + state.json; tanpa lock ia
        // balapan dengan mutasi lain yang me-refresh state.
        "github" => true,
        "message" => tail.first().map(|s| s.as_str()) == Some("send"),
        "coordinate" => !tail.iter().any(|a| a == "--dry-run"),
        "approval" => matches!(tail.first().map(|s| s.as_str()), Some("grant" | "deny")),
        _ => false,
    };
    let _home_lock = if mutating && !tail.iter().any(|a| a == "--help" || a == "-h") {
        Some(acquire_home_lock(&resolve_home(explicit_home.as_deref())?)?)
    } else {
        None
    };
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
            if tail.iter().any(|a| a != "--help" && a != "-h") {
                return Err(CliError::usage("version takes no arguments"));
            }
            println!("locus {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "init" => {
            let args = parse_args(&tail, &["home"], &[])?;
            if let Some(h) = args.flag("home") {
                if h.trim().is_empty() {
                    return Err(CliError::usage("--home requires a non-empty DIR"));
                }
                if explicit_home.is_some() {
                    return Err(CliError::usage("--home given more than once"));
                }
            }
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
        // Not in the mutating set above: verify takes the home lock
        // itself, only around recording the verdict, never across a
        // test re-run (see verify.rs).
        "verify" => verify::cmd_verify(&resolve_home(explicit_home.as_deref())?, &tail),
        "inbox" => cmd_inbox(&resolve_home(explicit_home.as_deref())?, &tail),
        "memory" => cmd_memory(&resolve_home(explicit_home.as_deref())?, &tail),
        "board" => cmd_board(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?, false),
        "kanban" => cmd_board(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?, true),
        "summary" => cmd_summary(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?),
        "github" => cmd_github(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &["repo", "limit"], &[])?),
        "launch" => cmd_launch(
            &resolve_home(explicit_home.as_deref())?,
            &parse_args(&tail, &["agent", "prompt", "timeout", "cwd", "sandbox", "task"], &["headless", "approve", "isolate", "no-memory", "mcp", "no-approval-shims"])?,
        ),
        "mcp" => mcpcli::cmd_mcp(&resolve_home(explicit_home.as_deref())?, &tail),
        "approval" => approvalcli::cmd_approval(&resolve_home(explicit_home.as_deref())?, &tail),
        "message" => coord::cmd_message(&resolve_home(explicit_home.as_deref())?, &tail),
        "coordinate" => coord::cmd_coordinate(&resolve_home(explicit_home.as_deref())?, &tail),
        "state" => cmd_state(&resolve_home(explicit_home.as_deref())?, &parse_args(&tail, &[], &[])?),
        "worktree" => worktree::cmd_worktree(&resolve_home(explicit_home.as_deref())?, &tail),
        other => Err(CliError::usage(format!(
            "unknown command {other:?}\n\n{TOP_HELP}"
        ))),
    }
}

fn main() -> ExitCode {
    // Rust ignores SIGPIPE, so `locus summary | head -1` used to
    // panic with "failed printing to stdout: Broken pipe". Restore
    // the default disposition: die quietly like other Unix tools.
    #[cfg(unix)]
    unsafe {
        extern "C" {
            fn signal(signum: i32, handler: usize) -> usize;
        }
        signal(13, 0); // SIGPIPE, SIG_DFL
    }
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
    fn tasklist_csv_pid_state_fixtures() {
        // Hidup: baris CSV /FO CSV /NH, field kedua = PID persis.
        let alive = "\"locus.exe\",\"1234\",\"Console\",\"1\",\"10,000 K\"\r\n";
        assert_eq!(tasklist_pid_state(true, alive, 1234), PidState::Alive);
        // Nama image memuat digit pid (atau koma/kutip) tidak
        // membuktikan apa-apa; yang dihitung kolom PID saja.
        let digits_in_name =
            "\"locus1234.exe\",\"1234\",\"Console\",\"1\",\"10,000 K\"\n";
        assert_eq!(
            tasklist_pid_state(true, digits_in_name, 1234),
            PidState::Alive
        );
        let name_is_pid_other_row =
            "\"1234.exe\",\"5678\",\"Console\",\"1234\",\"10,000 K\"\n";
        assert_ne!(
            tasklist_pid_state(true, name_is_pid_other_row, 1234),
            PidState::Alive
        );
        // Baris sah untuk pid lain = output tak terduga (filter PID
        // eq seharusnya tidak mengembalikannya): inconclusive.
        assert_eq!(
            tasklist_pid_state(true, name_is_pid_other_row, 1234),
            PidState::Inconclusive
        );
        let comma_quote_name =
            "\"my,\"\"1234\"\".exe\",\"1234\",\"Console\",\"1\",\"10,000 K\"\n";
        assert_eq!(
            tasklist_pid_state(true, comma_quote_name, 1234),
            PidState::Alive
        );
        // Mati: sukses tanpa baris CSV (pesan INFO, locale apa pun,
        // atau stdout kosong).
        assert_eq!(
            tasklist_pid_state(
                true,
                "INFO: No tasks are running which match the specified criteria.\r\n",
                1234
            ),
            PidState::Dead
        );
        assert_eq!(tasklist_pid_state(true, "", 1234), PidState::Dead);
        // Gagal jalan (exit nonzero / spawn gagal di caller):
        // inconclusive walau stdout kosong — dulu ini terbaca
        // "holder mati" dan mematahkan lock hidup. Bahkan baris
        // yang cocok pun tidak dipercaya dari run yang gagal.
        assert_eq!(tasklist_pid_state(false, "", 1234), PidState::Inconclusive);
        assert_eq!(
            tasklist_pid_state(false, alive, 1234),
            PidState::Inconclusive
        );
        // Output rusak: kutip tak tertutup / kolom PID bukan angka.
        assert_eq!(
            tasklist_pid_state(true, "\"locus.exe\",\"1234\n", 1234),
            PidState::Inconclusive
        );
        assert_eq!(
            tasklist_pid_state(true, "\"locus.exe\",\"bukan-angka\",\"Console\"\n", 1234),
            PidState::Inconclusive
        );
        assert_eq!(
            tasklist_pid_state(true, "\"locus.exe\"\n", 1234),
            PidState::Inconclusive
        );
        // tasklist dicari di System32 bila SystemRoot ada (hindari
        // CreateProcess cwd search), bare name hanya fallback.
        let prog = tasklist_program(Some("C:\\Windows"));
        assert!(prog.ends_with("tasklist.exe"), "{prog:?}");
        assert!(
            prog.components().any(|c| c.as_os_str() == "System32"),
            "{prog:?}"
        );
        assert_eq!(tasklist_program(None), PathBuf::from("tasklist"));
        assert_eq!(tasklist_program(Some("  ")), PathBuf::from("tasklist"));
    }

    #[test]
    fn lock_stale_decision_exhaustive() {
        let ages = [
            Duration::from_millis(100),
            Duration::from_secs(2),
            Duration::from_secs(3),
            Duration::from_secs(3600),
        ];
        let states = [
            PidState::Alive,
            PidState::Dead,
            PidState::Inconclusive,
            PidState::OwnPid,
        ];
        // Pid terbaca (dengan token maupun legacy pid saja): hanya
        // Dead yang mematahkan, umur berapa pun — lock hidup yang
        // dipegang menit-menitan (snapshot worktree) tidak boleh
        // diklaim, dan pid sendiri = thread/instance lain di
        // proses ini, bukan pid mati yang dipakai ulang.
        for content in ["1234 abc-def\n", "1234\n"] {
            for age in ages {
                for state in states {
                    assert_eq!(
                        lock_is_stale(Some(content), age, state),
                        state == PidState::Dead,
                        "{content:?} {age:?} {state:?}"
                    );
                }
            }
        }
        // Kosong/sampah/tak terbaca: aturan umur 2s saja, pid_state
        // tidak relevan (tidak ada pid untuk dicek).
        for content in [Some(""), Some("bukan pid"), Some("12x4 token"), None] {
            for age in ages {
                for state in states {
                    assert_eq!(
                        lock_is_stale(content, age, state),
                        age > Duration::from_secs(2),
                        "{content:?} {age:?} {state:?}"
                    );
                }
            }
        }
        // Format "<pid> <token>": pid + token terbaca terpisah.
        assert_eq!(lock_holder_pid("1234 abc-def\n"), Some(1234));
        assert_eq!(lock_token("1234 abc-def\n"), Some("abc-def"));
        assert_eq!(lock_token("1234\n"), None);
        // Token unik per akuisisi (pid sama pun beda).
        assert_ne!(new_lock_token(), new_lock_token());
    }

    #[test]
    fn stale_lock_claim_exactly_one_winner() {
        // Dua+ penantang menilai lock stale yang sama: claim-by-
        // rename atomik, tepat satu menang, sisanya LostRace dan
        // tidak menghapus apa pun.
        let home = temp_home("claim-race");
        let path = home.join(".locus.lock");
        std::fs::write(&path, "999999 token-lama\n").unwrap();
        let judged = lock_snapshot(&path);
        let results: Vec<StaleClaim> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| claim_stale_lock(&path, &judged)))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(
            results.iter().filter(|r| **r == StaleClaim::Claimed).count(),
            1
        );
        assert_eq!(
            results.iter().filter(|r| **r == StaleClaim::LostRace).count(),
            7
        );
        assert!(!path.exists());
        // Tidak ada file claim yatim tertinggal.
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);
    }

    #[test]
    fn stale_lock_claim_restores_fresh_lock() {
        // Penantang lambat: lock stale sudah di-claim pemenang dan
        // diganti lock segar ber-token lain sebelum rename kita.
        // Claim harus mengembalikan lock segar itu utuh, bukan
        // menghapusnya (race remove_file lama).
        let home = temp_home("claim-fresh");
        let path = home.join(".locus.lock");
        std::fs::write(&path, "999999 token-lama\n").unwrap();
        let judged = lock_snapshot(&path);
        std::fs::write(&path, "4242 token-segar\n").unwrap();
        assert_eq!(claim_stale_lock(&path, &judged), StaleClaim::RestoredMismatch);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "4242 token-segar\n"
        );
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1);
    }

    #[test]
    fn stale_lock_claim_empty_fresh_lock_not_deleted() {
        // Lock kosong stale vs lock segar yang holdernya belum
        // menulis pid: konten sama-sama "", yang membedakan mtime.
        let home = temp_home("claim-empty");
        let path = home.join(".locus.lock");
        std::fs::write(&path, "").unwrap();
        let judged = LockSnapshot {
            content: Some(String::new()),
            modified: Some(SystemTime::now() - Duration::from_secs(10)),
        };
        assert_eq!(claim_stale_lock(&path, &judged), StaleClaim::RestoredMismatch);
        assert!(path.exists());
    }

    #[test]
    fn lock_release_only_removes_own_token() {
        let home = temp_home("release-own");
        let path = home.join(".locus.lock");
        // Lock orang lain (kita sudah di-stale-break & diganti):
        // drop tidak boleh menghapusnya.
        std::fs::write(&path, "4242 token-orang\n").unwrap();
        assert!(!release_lock_file(&path, "token-kita"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "4242 token-orang\n"
        );
        // File legacy tanpa token juga bukan milik kita.
        std::fs::write(&path, "4242\n").unwrap();
        assert!(!release_lock_file(&path, "token-kita"));
        assert!(path.exists());
        // Token kita: terhapus, tanpa sisa file claim.
        std::fs::write(&path, "4242 token-kita\n").unwrap();
        assert!(release_lock_file(&path, "token-kita"));
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);
    }

    #[test]
    fn lock_restore_never_overwrites_occupant() {
        // Restore hanya hard_link: file yang ter-displace dan bukan
        // milik kita tidak boleh menimpa occupant di path lock.
        // Skenario release: lock kita sudah diganti orang lain,
        // drop mengklaim file orang itu, sadar bukan miliknya, dan
        // mengembalikannya utuh (path bebas saat restore).
        let home = temp_home("restore-occupant");
        let path = home.join(".locus.lock");
        std::fs::write(&path, "4242 token-orang\n").unwrap();
        assert!(!release_lock_file(&path, "token-kita"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "4242 token-orang\n"
        );
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1);
        // Skenario claim mismatch dengan occupant ketiga tidak bisa
        // disisipkan deterministik tanpa hook di tengah fungsi;
        // yang bisa dibuktikan di sini: hard_link restore gagal
        // atomik bila path terisi, jadi tidak ada jalur rename
        // yang menimpa (fallback check-then-rename sudah dibuang).
        let displaced = home.join("displaced");
        std::fs::write(&displaced, "1111 token-terdisplace\n").unwrap();
        assert!(std::fs::hard_link(&displaced, &path).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "4242 token-orang\n"
        );
    }

    #[test]
    fn worker_slot_token_line_parse_and_release() {
        // Baris token tidak pernah terbaca sebagai task id, dengan
        // atau tanpa task terikat.
        assert_eq!(
            parse_slot_content("sweet\ntask-1\nlocus-token:abc\n"),
            ("sweet".to_string(), Some("task-1".to_string()))
        );
        assert_eq!(
            parse_slot_content("sweet\nlocus-token:abc\n"),
            ("sweet".to_string(), None)
        );
        let home = temp_home("slot-release");
        let path = worker_slot_path(&home, 0);
        std::fs::write(&path, "sweet\nlocus-token:orang\n").unwrap();
        assert!(!release_slot_file(&path, "kita"));
        assert!(path.exists());
        std::fs::write(&path, "sweet\nlocus-token:kita\n").unwrap();
        assert!(release_slot_file(&path, "kita"));
        assert!(!path.exists());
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

    #[cfg(unix)]
    #[test]
    fn lock_inode_matches_menolak_symlink_dan_inode_pengganti() {
        let dir = temp_home("lock-inode");
        let path = dir.join(".locus.lock");
        let file = std::fs::File::create(&path).unwrap();
        assert!(lock_inode_matches(&file, &path));
        // Inode diganti di path yang sama: fd lama yatim.
        std::fs::remove_file(&path).unwrap();
        std::fs::File::create(&path).unwrap();
        assert!(!lock_inode_matches(&file, &path));
        // Symlink di path lock tidak pernah cocok.
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(dir.join("target"), &path).unwrap();
        assert!(!lock_inode_matches(&file, &path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn coordinator_presence_terlihat_selama_launch() {
        let dir = temp_home("coord-presence");
        assert_eq!(live_coordinator(&dir), None);
        let presence = acquire_coordinator_presence(&dir, "coordinator");
        assert!(presence.is_some());
        assert_eq!(live_coordinator(&dir).as_deref(), Some("coordinator"));
        // File per-pid: acquire kedua proses yang sama membuka file
        // yang sama dan flock-nya ditolak kernel (sudah dipegang).
        assert!(acquire_coordinator_presence(&dir, "coordinator").is_none());
        drop(presence);
        assert_eq!(live_coordinator(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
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
        let text = render_state(
            &cfg,
            &[],
            &[],
            None,
            &GithubSnapshot::unavailable("no cached GitHub snapshot"),
            1_700_000_000,
            &[],
        );
        let json = parse_json(&text).expect("state.json must be valid JSON");
        assert_eq!(json.get("schema_version").unwrap().as_num(), Some(1.0));
        assert_eq!(
            json.get("updated_at").unwrap().as_str(),
            Some("2023-11-14T22:13:20+00:00")
        );
        assert_eq!(json.get("selected_agent_id").unwrap().as_str(), Some("coordinator"));
        assert_eq!(json.get("agents").unwrap().as_arr().unwrap()[0].get("name").unwrap().as_str(), Some("Coordinator"));
        let agents = json.get("agents").unwrap().as_arr().unwrap();
        assert_eq!(agents.len(), 5);
        assert_eq!(agents[0].get("status").unwrap().as_str(), Some("idle"));
        let usage = json.get("usage").unwrap();
        assert_eq!(usage.get("workers_active").unwrap().as_num(), Some(0.0));
        assert_eq!(usage.get("workers_limit").unwrap().as_num(), Some(2.0));
        // No fabricated metrics.
        assert!(usage.get("tokens_total").is_none());
        assert!(usage.get("cost_usd").is_none());
        // Additive github section: unavailable, lists null (not []).
        let github = json.get("github").unwrap();
        assert_eq!(github.get("status").unwrap().as_str(), Some("unavailable"));
        assert_eq!(github.get("prs"), Some(&Json::Null));
        assert_eq!(github.get("issues"), Some(&Json::Null));
        assert_eq!(github.get("fetched_at"), Some(&Json::Null));
    }

    #[test]
    fn example_config_parses_with_meaningful_approvals() {
        let text = include_str!("../../../config/locus.example.toml");
        let cfg = Config::from_toml_str(text).expect("example config must parse");
        assert_eq!(cfg.max_concurrent_workers, 2);
        assert_eq!(cfg.memory.core_tokens, 2048);
        assert_eq!(cfg.memory.retrieved_tokens, 4096);
        assert_eq!(cfg.agents.len(), 5);
        assert_eq!(cfg.coordinator().unwrap().id, "coordinator");
        assert_eq!(cfg.agent("sweet").unwrap().fallback_engines, vec!["opencode"]);
        assert_eq!(
            cfg.agent("coordinator").unwrap().mcp_servers,
            vec!["filesystem", "github"]
        );
        // Every require_for_* = true gate is present (10 sensitive kinds).
        assert_eq!(cfg.approvals.require_approval.len(), 10);
    }

    // Fixtures are SYNTHETIC: gh in the dev VM is unauthenticated
    // (exit 4, even for a public repo), so no real capture exists.
    // Field names/shapes follow `gh pr/issue list --help` (2.102.0);
    // author/labels use gh's object form, which the parser also
    // accepts as bare strings.
    const PR_FIXTURE: &str = r#"[
      {"number": 12, "title": "Fix \"quoted\" title", "state": "OPEN",
       "author": {"login": "octocat", "name": "The Octocat"},
       "url": "https://github.com/owner/name/pull/12",
       "updatedAt": "2026-12-31T01:02:03Z", "isDraft": true,
       "reviewDecision": "APPROVED"},
      {"number": 9, "title": "WIP", "state": "OPEN", "author": null,
       "url": "https://github.com/owner/name/pull/9",
       "updatedAt": "2026-12-30T00:00:00Z", "isDraft": false,
       "reviewDecision": ""}
    ]"#;
    const ISSUE_FIXTURE: &str = r#"[
      {"number": 3, "title": "Bug report", "state": "OPEN",
       "author": {"login": "hubot"},
       "url": "https://github.com/owner/name/issues/3",
       "updatedAt": "2026-12-31T04:05:06Z",
       "labels": [{"name": "bug"}, {"name": "help wanted"}]},
      {"number": 4, "title": "No labels", "state": "OPEN",
       "author": "someone", "url": null, "updatedAt": null, "labels": []}
    ]"#;

    #[test]
    fn gh_parse_pr_and_issue_fixtures() {
        let prs = parse_gh_items(PR_FIXTURE, true).unwrap();
        assert_eq!(prs.len(), 2);
        assert_eq!(prs[0].number, 12);
        assert_eq!(prs[0].title, "Fix \"quoted\" title");
        assert_eq!(prs[0].author.as_deref(), Some("octocat"));
        assert_eq!(prs[0].is_draft, Some(true));
        assert_eq!(prs[0].review_decision.as_deref(), Some("APPROVED"));
        assert_eq!(prs[0].labels, None); // not fetched for PRs
        assert_eq!(prs[1].author, None);
        assert_eq!(prs[1].is_draft, Some(false));
        assert_eq!(prs[1].review_decision, None); // "" = no decision

        let issues = parse_gh_items(ISSUE_FIXTURE, false).unwrap();
        assert_eq!(
            issues[0].labels,
            Some(vec!["bug".to_string(), "help wanted".to_string()])
        );
        assert_eq!(issues[0].is_draft, None);
        assert_eq!(issues[1].author.as_deref(), Some("someone"));
        assert_eq!(issues[1].url, None);
        assert_eq!(issues[1].labels, Some(vec![])); // fetched, none

        // Empty list is valid data, distinct from unavailable.
        assert_eq!(parse_gh_items("[]", true).unwrap(), vec![]);
        // Malformed output is an error, never fabricated items.
        assert!(parse_gh_items("not json", true).is_err());
        assert!(parse_gh_items(r#"{"number": 1}"#, true).is_err());
        assert!(parse_gh_items(r#"[{"title": "no number"}]"#, true).is_err());
        assert!(parse_gh_items(r#"[{"number": 1}]"#, false).is_err());
    }

    #[test]
    fn gh_render_items_and_empty() {
        let prs = parse_gh_items(PR_FIXTURE, true).unwrap();
        let text = render_gh_items(&prs, true);
        assert!(text.contains("#12 [OPEN, draft, review: APPROVED]"), "{text}");
        assert!(text.contains("— @octocat, updated 2026-12-31T01:02:03Z"), "{text}");
        assert!(text.contains("    https://github.com/owner/name/pull/12"), "{text}");
        assert!(text.contains("#9 [OPEN] WIP — author unavailable"), "{text}");
        let issues = parse_gh_items(ISSUE_FIXTURE, false).unwrap();
        let text = render_gh_items(&issues, false);
        assert!(text.contains("labels: bug, help wanted"), "{text}");
        assert_eq!(render_gh_items(&[], true), "(none — no open pull requests)");
        assert_eq!(render_gh_items(&[], false), "(none — no open issues)");
    }

    #[test]
    fn gh_failure_classification() {
        // Exact stderr captured in the dev VM (gh 2.102.0, exit 4).
        let unauth = "To get started with GitHub CLI, please run:  gh auth login\n\
                      Alternatively, populate the GH_TOKEN environment variable \
                      with a GitHub API authentication token.";
        assert_eq!(classify_gh_failure(unauth, Some(4), false).0, "unauthenticated");
        // Exit 4 alone (gh help exit-codes) also means auth required.
        assert_eq!(classify_gh_failure("", Some(4), false).0, "unauthenticated");
        assert_eq!(
            classify_gh_failure("failed to determine base repo: no git remotes found", Some(1), false).0,
            "no_repo"
        );
        assert_eq!(
            classify_gh_failure("dial tcp: lookup api.github.com: no such host", Some(1), false).0,
            "network"
        );
        assert_eq!(classify_gh_failure("", None, true).0, "unavailable");
        assert_eq!(
            classify_gh_failure("HTTP 404: Not Found", Some(1), false).0,
            "error"
        );
    }

    #[test]
    fn gh_snapshot_json_roundtrip_and_null_vs_empty() {
        let snap = GithubSnapshot {
            status: "ok".into(),
            repo: Some("owner/name".into()),
            prs: Some(parse_gh_items(PR_FIXTURE, true).unwrap()),
            issues: Some(vec![]),
            fetched_at: Some("2026-12-31T03:00:00+00:00".into()),
            attempted_at: Some("2026-12-31T03:00:00+00:00".into()),
            detail: None,
        };
        let text = render_github_json(&snap, "");
        let json = parse_json(&text).expect("github snapshot must be valid JSON");
        assert_eq!(json.get("issues"), Some(&Json::Arr(vec![])));
        assert_eq!(parse_github_snapshot(&json), Some(snap));

        let unavailable = GithubSnapshot::unavailable("no cached GitHub snapshot");
        let json = parse_json(&render_github_json(&unavailable, "  ")).unwrap();
        assert_eq!(json.get("prs"), Some(&Json::Null));
        assert_eq!(json.get("repo"), Some(&Json::Null));
        assert_eq!(parse_github_snapshot(&json), Some(unavailable));
    }

    #[test]
    fn gh_failure_snapshot_carries_last_known_same_repo_only() {
        let old = GithubSnapshot {
            status: "ok".into(),
            repo: Some("owner/name".into()),
            prs: Some(parse_gh_items(PR_FIXTURE, true).unwrap()),
            issues: Some(vec![]),
            fetched_at: Some("2026-12-31T03:00:00+00:00".into()),
            attempted_at: Some("2026-12-31T03:00:00+00:00".into()),
            detail: None,
        };
        let failed = github_failure_snapshot(
            &old,
            Some("owner/name"),
            "network",
            "pr list: network failure".into(),
            "2026-12-31T04:00:00+00:00".into(),
        );
        assert_eq!(failed.status, "network");
        assert_eq!(failed.prs, old.prs); // last-known, labeled by status
        assert_eq!(failed.fetched_at.as_deref(), Some("2026-12-31T03:00:00+00:00"));
        assert_eq!(failed.attempted_at.as_deref(), Some("2026-12-31T04:00:00+00:00"));

        // Different repo: never carry another repo's data over.
        let other = github_failure_snapshot(
            &old,
            Some("other/repo"),
            "network",
            "x".into(),
            "2026-12-31T04:00:00+00:00".into(),
        );
        assert_eq!(other.prs, None);
        assert_eq!(other.fetched_at, None);
    }

    #[test]
    fn gh_cache_missing_and_corrupt_are_unavailable() {
        let home = temp_home("github-cache");
        let snap = read_github_cache(&home);
        assert_eq!(snap.status, "unavailable");
        assert_eq!(snap.prs, None);
        std::fs::write(home.join("github.json"), "{corrupt").unwrap();
        let snap = read_github_cache(&home);
        assert_eq!(snap.status, "unavailable");
        assert!(snap.detail.unwrap().contains("corrupt"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn gh_repo_and_limit_validation() {
        assert!(validate_repo("owner/name"));
        assert!(validate_repo("github.com/owner/name"));
        assert!(validate_repo("daffa-aditya-p/locus"));
        assert!(!validate_repo("owner"));
        assert!(!validate_repo("owner/"));
        assert!(!validate_repo("/name"));
        assert!(!validate_repo("owner/name/extra/parts"));
        assert!(!validate_repo("-owner/name"));
        assert!(!validate_repo("owner/na me"));
        assert_eq!(parse_limit(None).unwrap(), 20);
        assert_eq!(parse_limit(Some("1")).unwrap(), 1);
        assert_eq!(parse_limit(Some("100")).unwrap(), 100);
        assert_eq!(parse_limit(Some("0")).unwrap_err().code, 2);
        assert_eq!(parse_limit(Some("101")).unwrap_err().code, 2);
        assert_eq!(parse_limit(Some("many")).unwrap_err().code, 2);
    }
}
