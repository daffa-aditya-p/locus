//! verify — evidence gate for task completion (QA-AG-11).
//!
//! `locus task done --summary S` used to accept any summary: a worker
//! could claim success with no artifacts and the task closed. This
//! module is the verifier layer that closes that hole:
//!
//! * `locus verify <task-id> --claim S (--files a.rs,b.rs |
//!   --test-cmd "CMD") [...]` checks the claim against evidence the
//!   verifier collects itself, never against worker-reported output:
//!   claimed files must really be changed in git (vs HEAD/index, or
//!   untracked), and a declared test command is re-run here, with its
//!   real exit code and output compared to the declared expectation.
//! * Every verdict (PASS and FAIL) is appended to
//!   `<home>/verifications.toml`, so the decision is durable and
//!   inspectable. PASS also marks the task done with the claim as its
//!   summary; FAIL leaves the task open and exits nonzero.
//! * `locus task done` is gated: without a PASS verdict as the latest
//!   verification for the task it refuses, unless `--force-unverified`
//!   is given, which prefixes the summary with `UNVERIFIED:` and
//!   records an `unverified` verdict so the bypass stays auditable.
//!
//! Honest limit: this verifies evidence *consistency* (the claimed
//! files changed; the declared test really produces the declared
//! result when re-run). It does not verify that the change is
//! semantically correct — a worker can still change the wrong code
//! and declare a weak test. Choosing meaningful files/tests remains
//! the coordinator's job. There is also no baseline: a stale or
//! unrelated dirty file that predates the task, plus a trivial
//! passing test, still PASSes — verify cannot tell who made a
//! change or when. A PASS verdict likewise has no expiry; it is
//! bound to its claim (`task done --summary` must equal it), not
//! to a point in time.
//!
//! Re-running a worker-declared command is code execution, so it is
//! gated like `launch`: without `--approve`, verify prints exactly
//! what would run and refuses without spawning it. The command is
//! argv-split (quotes honoured, shell metacharacters rejected — no
//! shell is ever involved unless the declared command itself is e.g.
//! `sh -c ...`, which the preview shows verbatim), runs with cwd as
//! its working directory, a minimized environment (allowlist below;
//! API keys and other secrets are not passed through), stdin closed,
//! and a hard timeout. Spawning goes through the engine process
//! runner (`locus_engine::spawn_command_spec`): own session/group
//! via setsid, Linux PR_SET_PDEATHSIG, and a watchdog that SIGKILLs
//! the whole group if locus itself dies or the leader exits leaving
//! group members behind — a killed locus must not orphan the test
//! tree, and a background child left after a normal exit is
//! terminated, not left dormant. Residual: a grandchild that calls
//! setsid itself leaves the group and is out of reach (same limit
//! as the engine runner; no cgroup containment here), and Windows
//! has no parent-death guard.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{
    acquire_home_lock, atomic_write, clean, ensure_home, io_err, iso8601_utc, load_config,
    load_tasks, now_unix, one_positional, parse_args, root_tables, save_tasks, table_str,
    toml_quote, write_state_best_effort, Checkpoint, CliError, CliResult, LifecycleState,
    TomlValue,
};

/// Default / maximum `--timeout` for the re-run test command.
const DEFAULT_TIMEOUT_SECS: u64 = 120;
const MAX_TIMEOUT_SECS: u64 = 3600;
/// Captured stdout/stderr kept per stream for `--expect-output`
/// matching (head) — beyond this the output is counted and tailed
/// but the middle is not searched.
const CAPTURE_CAP: usize = 4 * 1024 * 1024;
/// Environment variables passed to the re-run test command. Anything
/// else (API keys, tokens, LOCUS_HOME, ...) is deliberately dropped.
const ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "SystemRoot",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "TEMP",
    "TMP",
    "CARGO_HOME",
    "RUSTUP_HOME",
];

const VERIFY_HELP: &str = "\
usage: locus verify <task-id> --claim S [--cwd DIR] [--agent ID]
              [--files a.rs,b.rs] [--test-cmd \"CMD\" [--approve]
              [--expect-exit N] [--expect-output SUBSTR]
              [--timeout SECS]]

Verify a worker's completion claim against evidence collected here,
not worker-reported output (QA-AG-11). At least one evidence source
is required: a claim alone is rejected.

  --claim S          what the worker claims was done (becomes the
                     task summary on PASS)
  --cwd DIR          workspace the claim is about (default: current
                     directory; must exist)
  --agent ID         worker the claim is attributed to; if the task
                     has an assignee it must match. Without --agent
                     the assignee is recorded in the verdict but not
                     enforced (the coordinator may verify on behalf
                     of a worker).
  --files a,b        files the claim says changed, strictly relative
                     to --cwd (no repo-root fallback: --cwd repo/sub
                     --files a.txt means sub/a.txt). In a git work
                     tree each must be a content-bearing change vs
                     HEAD/index or untracked (clean tree = FAIL):
                     mode-only changes, symlinks, and submodule /
                     nested-repo directories are rejected; a deleted
                     file counts only as an explicitly DELETED
                     verdict line. Outside git each must merely exist
                     as a regular file — weaker, labelled WEAK. If a
                     .git exists at or above --cwd, git failure is a
                     FAIL, never a silent WEAK downgrade.
  --test-cmd \"CMD\"   test command to RE-RUN here; worker-reported
                     test output is never trusted. Argv-split, no
                     shell: metacharacters (; & | < > ` $) outside
                     quotes are rejected. Declare e.g. sh -c '...'
                     explicitly if a shell is really needed.
  --approve          required to actually re-run --test-cmd (code
                     execution, same approval model as `launch`).
                     Without it, verify prints what would run and
                     refuses without spawning anything.
  --expect-exit N    expected exit code of --test-cmd (default 0)
  --expect-output X  substring that must appear in the re-run's real
                     stdout+stderr (catches fabricated test reports)
  --timeout SECS     kill the re-run after SECS (default 120,
                     max 3600; whole process group on Unix).
                     Background children left in the group after
                     the command exits are terminated too; if
                     locus itself is killed, the group is killed
                     with it (unix; a child that setsids away
                     escapes, as with any process-group scheme)

The re-run gets cwd as working directory, closed stdin, and a
minimized environment (PATH/HOME/LANG/TMPDIR/CARGO_HOME/... only —
no API keys or tokens). This is not an OS sandbox: an approved
command runs with your user's privileges, so approve only commands
you would run yourself.

Lifecycle: verify refuses a blocked task and a task whose
--depends dependencies are not all done (todo with dependencies
done, or in_progress, may verify). File evidence is rechecked
after the test re-run, so a test command that checks out, commits,
or deletes the claimed files destroys its own evidence and FAILs.

Verdict lines are printed per check. PASS records the verdict in
<home>/verifications.toml and marks the task done with the claim as
summary. FAIL records the verdict, leaves the task open, exits 1.
`locus task done` refuses without a latest PASS verdict here, and
its --summary must equal the verified claim, unless
--force-unverified (summary is then prefixed UNVERIFIED:). A PASS
has no expiry.

Ordering with isolation: if --cwd is under <home>/worktrees or
<home>/snapshots, PASS marks the task done before that isolation
is merged — run `locus worktree merge` after PASS
(verify -> merge), or merge first and verify in the main tree.

Limit: this proves evidence consistency (files changed, declared
test really passes), not that the change is correct. There is no
baseline: a stale/unrelated dirty file plus a trivial test still
PASSes.";

// ------------------------------------------------------------ records

/// One durable verdict in `<home>/verifications.toml`.
#[derive(Debug, Clone, PartialEq)]
struct Verification {
    task_id: String,
    /// "pass" | "fail" | "unverified" (forced task done).
    verdict: String,
    claim: String,
    cwd: String,
    files: Vec<String>,
    changed_files: Vec<String>,
    test_cmd: String,
    exit_code: Option<i64>,
    checks: Vec<String>,
    verified_at: String,
}

fn verifications_path(home: &Path) -> PathBuf {
    home.join("verifications.toml")
}

/// String-array field that, when present, must be an array of strings
/// (same corrupt-file discipline as tasks/inbox, QA-REV-05).
fn table_str_array(
    t: &BTreeMap<String, TomlValue>,
    key: &str,
    path: &Path,
    ctx: &str,
) -> CliResult<Vec<String>> {
    match t.get(key) {
        None => Ok(Vec::new()),
        Some(TomlValue::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    TomlValue::String(s) => out.push(s.clone()),
                    other => {
                        return Err(CliError::runtime(format!(
                            "{}: corrupt: {ctx} field {key:?} must be an array of strings, got {} — file left untouched",
                            path.display(),
                            crate::toml_type_name(other)
                        )))
                    }
                }
            }
            Ok(out)
        }
        Some(other) => Err(CliError::runtime(format!(
            "{}: corrupt: {ctx} field {key:?} must be an array of strings, got {} — file left untouched",
            path.display(),
            crate::toml_type_name(other)
        ))),
    }
}

fn load_verifications(home: &Path) -> CliResult<Vec<Verification>> {
    let path = verifications_path(home);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root = crate::parse_toml(&text)
        .map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let mut out = Vec::new();
    if let Some(tables) = root_tables(&root, "verifications", &path)? {
        for t in tables {
            let task_id = table_str(t, "task_id", &path, "verification")?.unwrap_or_default();
            let ctx = format!("verification for task {task_id:?}");
            let verdict = table_str(t, "verdict", &path, &ctx)?.unwrap_or_default();
            if !matches!(verdict.as_str(), "pass" | "fail" | "unverified") {
                return Err(CliError::runtime(format!(
                    "{}: corrupt: {ctx} has unknown verdict {verdict:?} — file left untouched",
                    path.display()
                )));
            }
            let exit_code = match t.get("exit_code") {
                None => None,
                Some(TomlValue::Integer(n)) => Some(*n),
                Some(other) => {
                    return Err(CliError::runtime(format!(
                        "{}: corrupt: {ctx} field \"exit_code\" must be an integer, got {} — file left untouched",
                        path.display(),
                        crate::toml_type_name(other)
                    )))
                }
            };
            out.push(Verification {
                task_id,
                verdict,
                claim: table_str(t, "claim", &path, &ctx)?.unwrap_or_default(),
                cwd: table_str(t, "cwd", &path, &ctx)?.unwrap_or_default(),
                files: table_str_array(t, "files", &path, &ctx)?,
                changed_files: table_str_array(t, "changed_files", &path, &ctx)?,
                test_cmd: table_str(t, "test_cmd", &path, &ctx)?.unwrap_or_default(),
                exit_code,
                checks: table_str_array(t, "checks", &path, &ctx)?,
                verified_at: table_str(t, "verified_at", &path, &ctx)?.unwrap_or_default(),
            });
        }
    }
    Ok(out)
}

fn save_verifications(home: &Path, records: &[Verification]) -> CliResult<()> {
    ensure_home(home)?;
    let mut out = String::from(
        "# LOCUS verifications — append-only verdicts from `locus verify` (QA-AG-11).\n\
         # verdict: pass|fail|unverified (forced `task done --force-unverified`).\n",
    );
    let quoted = |items: &[String]| -> String {
        items
            .iter()
            .map(|s| toml_quote(s))
            .collect::<Vec<_>>()
            .join(", ")
    };
    for r in records {
        out.push_str("\n[[verifications]]\n");
        out.push_str(&format!("task_id = {}\n", toml_quote(&r.task_id)));
        out.push_str(&format!("verdict = {}\n", toml_quote(&r.verdict)));
        out.push_str(&format!("claim = {}\n", toml_quote(&r.claim)));
        if !r.cwd.is_empty() {
            out.push_str(&format!("cwd = {}\n", toml_quote(&r.cwd)));
        }
        if !r.files.is_empty() {
            out.push_str(&format!("files = [{}]\n", quoted(&r.files)));
        }
        if !r.changed_files.is_empty() {
            out.push_str(&format!("changed_files = [{}]\n", quoted(&r.changed_files)));
        }
        if !r.test_cmd.is_empty() {
            out.push_str(&format!("test_cmd = {}\n", toml_quote(&r.test_cmd)));
        }
        if let Some(code) = r.exit_code {
            out.push_str(&format!("exit_code = {code}\n"));
        }
        if !r.checks.is_empty() {
            out.push_str(&format!("checks = [{}]\n", quoted(&r.checks)));
        }
        out.push_str(&format!("verified_at = {}\n", toml_quote(&r.verified_at)));
    }
    atomic_write(&verifications_path(home), &out)
}

/// Append one verdict. Caller must hold the home lock (or accept the
/// best-effort race, as the forced-done audit record does — `task
/// done` itself already runs under the lock from dispatch).
fn append_verification(home: &Path, record: Verification) -> CliResult<()> {
    let mut records = load_verifications(home)?;
    records.push(record);
    save_verifications(home, &records)
}

/// Latest verdict recorded for a task, if any. The latest governs:
/// a PASS followed by a FAIL (claim re-checked, evidence gone) must
/// not let `task done` through on the stale PASS.
fn latest_record(home: &Path, task_id: &str) -> CliResult<Option<Verification>> {
    Ok(load_verifications(home)?
        .into_iter()
        .rev()
        .find(|r| r.task_id == task_id))
}

// ------------------------------------------------------------ task done gate

/// Gate for `locus task done` (QA-AG-11). Returns the summary to
/// persist: unchanged when the latest verification PASSed, prefixed
/// `UNVERIFIED:` when forced. Refuses otherwise.
pub(crate) fn gate_task_done(
    home: &Path,
    task_id: &str,
    summary: &str,
    force_unverified: bool,
) -> CliResult<String> {
    if force_unverified {
        let marked = if summary.starts_with("UNVERIFIED:") {
            summary.to_string()
        } else {
            format!("UNVERIFIED: {summary}")
        };
        // Audit record is best-effort: the UNVERIFIED: prefix in
        // tasks.toml is the primary marker, and a corrupt
        // verifications.toml must not brick the repair path.
        let record = Verification {
            task_id: task_id.to_string(),
            verdict: "unverified".into(),
            claim: summary.to_string(),
            cwd: String::new(),
            files: Vec::new(),
            changed_files: Vec::new(),
            test_cmd: String::new(),
            exit_code: None,
            checks: vec!["UNVERIFIED forced via --force-unverified".into()],
            verified_at: iso8601_utc(now_unix()),
        };
        if let Err(e) = append_verification(home, record) {
            eprintln!(
                "locus: warning: could not record unverified verdict: {}",
                e.message
            );
        }
        eprintln!(
            "locus: warning: {task_id} marked done WITHOUT verification (--force-unverified); \
             summary is prefixed UNVERIFIED:"
        );
        return Ok(marked);
    }
    // Lifecycle binding: a PASS obtained earlier (or recorded by
    // hand) must not close a task that is now blocked or whose
    // dependencies are not done. --force-unverified above remains
    // the auditable repair path. A task record that cannot be
    // loaded here does not brick the gate: `task done` itself
    // already loaded it before calling.
    if let Ok((cfg, _)) = load_config(home) {
        if let Ok(records) = load_tasks(home, &cfg) {
            if let Some(rec) = records.iter().find(|r| r.task.id == task_id) {
                if rec.status == "blocked" {
                    return Err(CliError::runtime(format!(
                        "refusing to mark {task_id} done: it is blocked;                          unblock/start it and re-verify, or use --force-unverified"
                    )));
                }
                let unmet = crate::unmet_dep_ids(&records, rec);
                if !unmet.is_empty() {
                    return Err(CliError::runtime(format!(
                        "refusing to mark {task_id} done: dependencies not done: {}",
                        unmet.join(", ")
                    )));
                }
            }
        }
    }
    match latest_record(home, task_id)? {
        // Summary binding: the PASS covers its claim, not any
        // summary invented afterwards.
        Some(r) if r.verdict == "pass" && r.claim == summary => Ok(summary.to_string()),
        Some(r) if r.verdict == "pass" => Err(CliError::runtime(format!(
            "refusing to mark {task_id} done: --summary must equal the verified claim {:?}              (the PASS verdict covers that claim, not a different summary);              re-verify the new claim or use --force-unverified",
            clean(&r.claim)
        ))),
        other => {
            let state = match other.as_ref().map(|r| r.verdict.as_str()) {
                Some("fail") => "its latest verification FAILED",
                Some(_) => "its latest verification is not a PASS",
                None => "it has no verification verdict",
            };
            Err(CliError::runtime(format!(
                "refusing to mark {task_id} done: {state} (QA-AG-11). \
                 Verify the claim against evidence first:\n  \
                 locus verify {task_id} --cwd DIR --claim \"{}\" --files a.rs,b.rs\n  \
                 locus verify {task_id} --cwd DIR --claim \"{}\" --test-cmd \"CMD\" --approve\n\
                 or, if you accept the claim on trust, re-run with --force-unverified \
                 (the summary will be marked UNVERIFIED:)",
                clean(summary),
                clean(summary)
            )))
        }
    }
}

// ------------------------------------------------------------ checks

#[derive(Debug)]
struct Check {
    pass: bool,
    label: String,
}
impl Check {
    fn pass(label: String) -> Self {
        Check { pass: true, label }
    }
    fn fail(label: String) -> Self {
        Check { pass: false, label }
    }
    fn line(&self) -> String {
        format!("{} {}", if self.pass { "PASS" } else { "FAIL" }, self.label)
    }
}

/// Normalize a claimed file: must be a relative path inside --cwd.
/// Returns the `/`-joined form used for git matching and records.
fn normalize_claimed(raw: &str) -> CliResult<String> {
    let path = Path::new(raw);
    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CliError::usage(format!(
                    "--files entry {raw:?} must be a relative path inside --cwd (no absolute paths, no ..)"
                )))
            }
        }
    }
    if parts.is_empty() {
        return Err(CliError::usage(format!(
            "--files entry {raw:?} is not a file path"
        )));
    }
    Ok(parts.join("/"))
}

/// Run git (argv spawn, no shell) in `cwd`. None = git not spawnable.
///
/// The child environment is an allowlist (same as the test re-run):
/// inherited GIT_DIR / GIT_WORK_TREE / GIT_INDEX_FILE / GIT_CONFIG*
/// etc. must never redirect evidence collection to another repo or
/// break it into a WEAK downgrade.
fn run_git(cwd: &Path, args: &[&str]) -> Option<(i32, String)> {
    let mut cmd = Command::new("git");
    cmd.arg("--no-optional-locks")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env_clear()
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    for key in ENV_ALLOWLIST {
        if let Ok(value) = std::env::var(key) {
            cmd.env(key, value);
        }
    }
    let out = cmd.output().ok()?;
    Some((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

/// Nearest `.git` marker at or above `cwd`, if any (directory for a
/// normal repo, file for a linked worktree/submodule). Its presence
/// means git evidence is expected: any git failure is then a FAIL,
/// never a silent downgrade to WEAK existence checks.
fn git_marker_at_or_above(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .map(|dir| dir.join(".git"))
        .find(|marker| marker.symlink_metadata().is_ok())
}

/// Parse `git status --porcelain=v1 -z` output into path -> XY code.
/// Paths are repo-root-relative in -z mode. Renames/copies carry a
/// second NUL-separated field (the original path); both count as
/// changed.
fn parse_porcelain_z(text: &str) -> BTreeMap<String, String> {
    let mut changed = BTreeMap::new();
    let mut fields = text.split('\0');
    while let Some(entry) = fields.next() {
        if entry.len() < 4 {
            continue;
        }
        let (xy, path) = entry.split_at(2);
        let path = path.strip_prefix(' ').unwrap_or(path);
        if !path.is_empty() {
            changed.insert(path.to_string(), xy.to_string());
        }
        if xy.contains('R') || xy.contains('C') {
            if let Some(orig) = fields.next() {
                if !orig.is_empty() {
                    changed.insert(orig.to_string(), xy.to_string());
                }
            }
        }
    }
    changed
}

/// Index mode of a repo-root-relative path (`git ls-files -s`), e.g.
/// 100644 regular, 120000 symlink, 160000 submodule gitlink. None =
/// not in the index (untracked) or git failed.
fn index_mode(cwd: &Path, root_rel: &str) -> Option<String> {
    let spec = format!(":(top,literal){root_rel}");
    let (code, out) = run_git(cwd, &["ls-files", "-s", "--", &spec])?;
    if code != 0 {
        return None;
    }
    out.split_whitespace().next().map(|m| m.to_string())
}

/// True when `git diff HEAD` for the path carries no content change
/// (numstat empty, or every line 0 added / 0 deleted — a mode-only
/// change). Binary changes report `-` counts and count as content.
fn content_diff_is_empty(cwd: &Path, root_rel: &str) -> bool {
    let spec = format!(":(top,literal){root_rel}");
    match run_git(cwd, &["diff", "--numstat", "HEAD", "--", &spec]) {
        Some((0, out)) => out.lines().all(|line| {
            let mut cols = line.split('\t');
            matches!(
                (cols.next(), cols.next()),
                (Some("0"), Some("0")) | (None, _)
            )
        }),
        // Cannot prove content: treat as no content evidence.
        _ => true,
    }
}

/// Judge one claimed file that git reports as changed. Evidence must
/// be content-bearing: symlinks, submodule gitlinks, and mode-only
/// changes are rejected; a deletion passes only under an explicit
/// DELETED label so it cannot masquerade as created/edited content.
fn judge_changed_file(cwd: &Path, file: &str, root_rel: &str, xy: &str) -> Check {
    let shown = clean(root_rel);
    // Gitlink/symlink index entries are rejected before the DELETED
    // label: a staged gitlink with no directory on disk reports
    // status "AD" and must not pass as a deletion.
    match index_mode(cwd, root_rel).as_deref() {
        Some("160000") => {
            return Check::fail(format!(
                "file {shown} is a submodule gitlink (status {xy:?}), not \
                 content-bearing file evidence; verify inside the submodule"
            ));
        }
        Some("120000") => {
            return Check::fail(format!(
                "file {shown} is a tracked symlink (status {xy:?}) — a link \
                 target is not content-bearing evidence"
            ));
        }
        _ => {}
    }
    if xy == "AD" {
        // Staged as new, then deleted from the work tree: net zero
        // vs HEAD, so there is no change to claim at all.
        return Check::fail(format!(
            "file {shown} was added then deleted (status {xy:?}) — no net \
             change vs HEAD, not evidence"
        ));
    }
    if xy.contains('D') {
        return Check::pass(format!(
            "file {shown} DELETED in git (status {xy:?}) — deletion is the claimed \
             change; no file content remains as evidence"
        ));
    }
    // Nested repo / submodule directory reported as `?? dir/`.
    if root_rel.ends_with('/') {
        return Check::fail(format!(
            "file {} is a submodule/nested-repo directory, not content-bearing \
             file evidence; claim the changed files inside it in that repo",
            clean(file)
        ));
    }
    let on_disk = cwd.join(file);
    if let Ok(meta) = on_disk.symlink_metadata() {
        if meta.file_type().is_symlink() {
            return Check::fail(format!(
                "file {shown} is a symlink (status {xy:?}) — a link target is not \
                 content-bearing evidence; claim the real file"
            ));
        }
        if meta.is_dir() {
            return Check::fail(format!(
                "file {shown} is a directory (submodule or nested repo), not \
                 content-bearing file evidence"
            ));
        }
    }
    // Tracked modification with no content diff = mode-only (chmod).
    // Untracked/added/renamed paths are new content by construction.
    if xy.contains('M') && content_diff_is_empty(cwd, root_rel) {
        return Check::fail(format!(
            "file {shown} changed mode-only in git (status {xy:?}, no content \
             diff vs HEAD) — not content-bearing evidence"
        ));
    }
    Check::pass(format!("file {shown} changed in git (status {xy:?})"))
}

/// File-evidence checks. Returns (checks, changed_files_evidence).
/// Claimed paths are strictly relative to `cwd`: they map to
/// repo-root-relative paths through the cwd prefix only, with no
/// repo-root fallback.
fn check_files(cwd: &Path, claimed: &[String]) -> (Vec<Check>, Vec<String>) {
    let mut checks = Vec::new();
    let git_probe = run_git(cwd, &["rev-parse", "--is-inside-work-tree"]);
    let in_git = matches!(&git_probe, Some((0, out)) if out.trim() == "true");
    if in_git {
        // Prefix of cwd inside the repo ("" at the root), so claimed
        // paths relative to --cwd map to repo-root-relative paths.
        let prefix = run_git(cwd, &["rev-parse", "--show-prefix"])
            .filter(|(code, _)| *code == 0)
            .map(|(_, out)| out.trim_end_matches(['\n', '\r']).to_string())
            .unwrap_or_default();
        match run_git(
            cwd,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        ) {
            Some((0, out)) => {
                let changed = parse_porcelain_z(&out);
                let changed_list: Vec<String> = changed.keys().cloned().collect();
                if changed.is_empty() {
                    checks.push(Check::fail(
                        "git: working tree is clean — no changes vs HEAD, but the claim \
                         says files changed"
                            .into(),
                    ));
                }
                for file in claimed {
                    let root_rel = format!("{prefix}{file}");
                    // A nested repo shows as `?? dir/`; match that
                    // form too so it is judged (and rejected) as a
                    // submodule instead of merely "not changed".
                    let dir_form = format!("{root_rel}/");
                    let hit = changed
                        .get(&root_rel)
                        .map(|xy| (root_rel.clone(), xy.clone()))
                        .or_else(|| {
                            changed
                                .get(&dir_form)
                                .map(|xy| (dir_form.clone(), xy.clone()))
                        });
                    match hit {
                        Some((path, xy)) => checks.push(judge_changed_file(cwd, file, &path, &xy)),
                        None => checks.push(Check::fail(format!(
                            "file {} is NOT changed in git (not modified/staged/untracked vs HEAD; \
                             a committed or gitignored file is not evidence of this claim; \
                             claimed paths are strictly relative to --cwd)",
                            clean(file)
                        ))),
                    }
                }
                return (checks, changed_list);
            }
            other => {
                let detail = match other {
                    Some((code, _)) => format!("git status exited {code}"),
                    None => "git could not be spawned".to_string(),
                };
                checks.push(Check::fail(format!(
                    "git: could not collect change evidence ({detail})"
                )));
                return (checks, Vec::new());
            }
        }
    }
    // Not inside a git work tree according to git. If a .git marker
    // exists at/above cwd, this is a git failure (missing binary,
    // corrupt repo, cwd inside .git, ...) — FAIL, never downgrade
    // to WEAK existence evidence inside a repo.
    if let Some(marker) = git_marker_at_or_above(cwd) {
        let detail = match &git_probe {
            None => "git binary could not be spawned (PATH?)".to_string(),
            Some((code, out)) => {
                format!("git rev-parse exited {code} (output {:?})", out.trim())
            }
        };
        checks.push(Check::fail(format!(
            "git: {} exists at/above --cwd but git evidence collection failed \
             ({detail}); refusing to downgrade to WEAK existence checks inside \
             a git repo",
            marker.display()
        )));
        return (checks, Vec::new());
    }
    // True non-git cwd: existence only, labelled weak. A symlink is
    // still not content-bearing evidence.
    for file in claimed {
        let path = cwd.join(file);
        match path.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() => checks.push(Check::fail(format!(
                "file {} is a symlink — not content-bearing evidence (WEAK check: \
                 not a git work tree)",
                clean(file)
            ))),
            Ok(meta) if meta.is_file() => checks.push(Check::pass(format!(
                "file {} exists ({} bytes) — WEAK evidence (not a git work tree: \
                 existence only, no change detection)",
                clean(file),
                meta.len()
            ))),
            Ok(_) => checks.push(Check::fail(format!(
                "file {} exists but is not a regular file — WEAK check \
                 (not a git work tree)",
                clean(file)
            ))),
            Err(_) => checks.push(Check::fail(format!(
                "file {} does not exist under --cwd — WEAK check \
                 (not a git work tree)",
                clean(file)
            ))),
        }
    }
    (checks, Vec::new())
}

// ------------------------------------------------------------ test re-run

/// Split a declared test command into argv. Quotes (single/double)
/// group words; backslash escapes a following quote/backslash/space/
/// metacharacter and is literal otherwise (Windows paths survive).
/// Shell metacharacters outside quotes are rejected: no shell runs,
/// so `a; b` or `a | b` would silently not mean what the worker
/// declared — refuse instead of guessing.
fn split_argv(cmd: &str) -> Result<Vec<String>, String> {
    let mut argv: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut chars = cmd.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            Some('"') => match c {
                '"' => quote = None,
                '\\' => match chars.peek() {
                    Some(&n @ ('"' | '\\' | '$' | '`')) => {
                        cur.push(n);
                        chars.next();
                    }
                    _ => cur.push('\\'),
                },
                _ => cur.push(c),
            },
            _ => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    started = true;
                }
                '\\' => match chars.peek() {
                    Some(
                        &n @ ('\'' | '"' | '\\' | ' ' | '\t' | ';' | '&' | '|' | '<' | '>' | '`'
                        | '$'),
                    ) => {
                        cur.push(n);
                        chars.next();
                        started = true;
                    }
                    _ => {
                        cur.push('\\');
                        started = true;
                    }
                },
                c if c.is_whitespace() => {
                    if started {
                        argv.push(std::mem::take(&mut cur));
                        started = false;
                    }
                }
                ';' | '&' | '|' | '<' | '>' | '`' | '$' | '\n' | '\r' => {
                    return Err(format!(
                        "shell metacharacter {c:?} in --test-cmd: verify runs argv directly, \
                         no shell. Declare a single command, or explicitly declare \
                         sh -c '...' if a shell is really needed (it will be shown in the \
                         --approve preview)"
                    ));
                }
                _ => {
                    cur.push(c);
                    started = true;
                }
            },
        }
    }
    if let Some(q) = quote {
        return Err(format!("unterminated {q} quote in --test-cmd"));
    }
    if started {
        argv.push(cur);
    }
    if argv.is_empty() || argv[0].trim().is_empty() {
        return Err("--test-cmd is empty".to_string());
    }
    Ok(argv)
}

#[derive(Clone)]
struct CapturedStream {
    /// Head of the stream, up to CAPTURE_CAP bytes (searched).
    head: Vec<u8>,
    /// Last bytes of the stream (printed as evidence tail).
    tail: Vec<u8>,
    total: u64,
}

/// Live capture shared between a reader thread and the collector.
/// The reader appends each chunk as it arrives, so output already
/// produced is never discarded just because a grandchild keeps the
/// pipe open past the collect deadline (the old channel design
/// dropped the whole stream in that case).
struct StreamCapture {
    state: Mutex<CapturedStream>,
    done: AtomicBool,
}

impl StreamCapture {
    fn snapshot(&self) -> CapturedStream {
        self.state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| empty_stream())
    }
}

fn read_stream(mut pipe: impl Read + Send + 'static) -> Arc<StreamCapture> {
    let capture = Arc::new(StreamCapture {
        state: Mutex::new(empty_stream()),
        done: AtomicBool::new(false),
    });
    let writer = Arc::clone(&capture);
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut s) = writer.state.lock() {
                        s.total += n as u64;
                        if s.head.len() < CAPTURE_CAP {
                            let take = (CAPTURE_CAP - s.head.len()).min(n);
                            s.head.extend_from_slice(&buf[..take]);
                        }
                        s.tail.extend_from_slice(&buf[..n]);
                        if s.tail.len() > 8192 {
                            let excess = s.tail.len() - 8192;
                            s.tail.drain(..excess);
                        }
                    }
                }
            }
        }
        writer.done.store(true, Ordering::SeqCst);
    });
    capture
}

struct TestRun {
    exit_code: Option<i32>,
    signal: Option<i32>,
    timed_out: bool,
    spawn_error: Option<String>,
    stdout: CapturedStream,
    stderr: CapturedStream,
}

fn empty_stream() -> CapturedStream {
    CapturedStream {
        head: Vec::new(),
        tail: Vec::new(),
        total: 0,
    }
}

/// True while any process remains in the group led by `pid`
/// (unix). The leader may already be reaped; leftover members —
/// including the engine runner's watchdog, briefly — keep the
/// group alive under the same id.
fn group_exists(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        // SAFETY: signal 0 is an existence check only; negative pid
        // targets the group the engine runner setsid'd for us.
        unsafe { kill(-(pid as i32), 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Signal the whole group led by `pid` (unix). Used for leftover
/// members after the leader has been reaped, where
/// `locus_engine::kill_process_group`'s child-kill fallback no
/// longer applies.
fn signal_group(pid: u32, hard: bool) {
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        // SAFETY: plain libc call; negative pid targets our child's
        // group. SIGTERM = 15, SIGKILL = 9 on Linux/macOS/BSD.
        unsafe {
            kill(-(pid as i32), if hard { 9 } else { 15 });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = hard;
    }
}

/// Re-run the declared command ourselves. The worker's reported
/// output is never consulted; this run is the evidence.
///
/// Spawned via the engine process runner, not a bare
/// `process_group(0)`: setsid + Linux PR_SET_PDEATHSIG + watchdog
/// mean the test tree dies with locus (SIGKILL/crash included)
/// instead of orphaning, and leftover group members after a
/// normal exit are terminated below (the watchdog would also get
/// them within ~100 ms; doing it here makes the verdict wait for
/// it deterministically). Capture stays local (head + tail +
/// total per stream) because `run_command_spec`'s bounded head
/// alone would lose the tail `--expect-output` and the printed
/// evidence rely on; exit code / signal / timeout semantics are
/// likewise preserved exactly. Spawn from this long-lived thread:
/// PDEATHSIG fires on death of the spawning thread.
fn run_test_cmd(argv: &[String], cwd: &Path, timeout: Duration) -> TestRun {
    let spec = locus_engine::CommandSpec {
        program: argv[0].clone(),
        args: argv[1..].to_vec(),
        env: ENV_ALLOWLIST
            .iter()
            .filter_map(|key| {
                std::env::var(key)
                    .ok()
                    .map(|value| (key.to_string(), value))
            })
            .collect(),
        cwd: Some(cwd.to_path_buf()),
        notes: Vec::new(),
        stdin_data: None,
        prompt_file: None,
        // Minimized environment: only the allowlist above, no
        // inherited API keys/tokens/LOCUS_HOME.
        env_clear: true,
    };
    let mut child = match locus_engine::spawn_command_spec(&spec) {
        Ok(child) => child,
        Err(e) => {
            return TestRun {
                exit_code: None,
                signal: None,
                timed_out: false,
                spawn_error: Some(format!("could not spawn {:?}: {e}", argv[0])),
                stdout: empty_stream(),
                stderr: empty_stream(),
            }
        }
    };
    let pid = child.id();
    let out_rx = child.stdout.take().map(read_stream);
    let err_rx = child.stderr.take().map(read_stream);
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = 'wait: loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    // TERM the whole group, short grace, then KILL
                    // the group and reap (engine-runner semantics).
                    locus_engine::kill_process_group(&mut child, false);
                    let grace_end = Instant::now() + Duration::from_millis(300);
                    loop {
                        match child.try_wait() {
                            Ok(Some(status)) => break 'wait Some(status),
                            Ok(None) if Instant::now() >= grace_end => {
                                locus_engine::kill_process_group(&mut child, true);
                                break 'wait child.wait().ok();
                            }
                            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                            Err(_) => break 'wait None,
                        }
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
            Err(_) => break None,
        }
    };
    if timed_out {
        // The leader may have died on SIGTERM during the grace
        // while a grandchild ignored it: SIGKILL the leftover
        // group unconditionally so a timeout leaves no orphans.
        signal_group(pid, true);
    }
    // Readers finish at pipe EOF. Bound the wait (one overall
    // deadline for both streams, partial output kept) in case a
    // detached grandchild keeps a pipe open — but first terminate
    // any leftover group members, on the normal-exit path too: a
    // background child the test command left behind (holding a
    // pipe or fully detached) must not outlive the verdict. The
    // watchdog is a group member until it notices the leader is
    // gone, so the group existing briefly is expected; TERM ends
    // it along with any real leftover.
    let readers_pending = |out: &Option<Arc<StreamCapture>>, err: &Option<Arc<StreamCapture>>| {
        [out, err]
            .iter()
            .any(|c| c.as_ref().is_some_and(|c| !c.done.load(Ordering::SeqCst)))
    };
    let wait_readers = |until: Instant| {
        while readers_pending(&out_rx, &err_rx) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let collect_deadline = Instant::now() + Duration::from_secs(2);
    wait_readers(Instant::now() + Duration::from_millis(300));
    if readers_pending(&out_rx, &err_rx) || group_exists(pid) {
        signal_group(pid, false);
        wait_readers(Instant::now() + Duration::from_millis(300));
        if readers_pending(&out_rx, &err_rx) || group_exists(pid) {
            signal_group(pid, true);
            wait_readers(collect_deadline);
        }
    }
    let stdout = out_rx.map(|c| c.snapshot()).unwrap_or_else(empty_stream);
    let stderr = err_rx.map(|c| c.snapshot()).unwrap_or_else(empty_stream);
    #[cfg(unix)]
    let signal = {
        use std::os::unix::process::ExitStatusExt;
        status.and_then(|s| s.signal())
    };
    #[cfg(not(unix))]
    let signal = None;
    TestRun {
        exit_code: status.and_then(|s| s.code()),
        signal,
        timed_out,
        spawn_error: None,
        stdout,
        stderr,
    }
}

/// Last lines of combined output, cleaned for the terminal.
fn output_tail(run: &TestRun) -> String {
    let mut text = String::from_utf8_lossy(&run.stdout.tail).into_owned();
    text.push_str(&String::from_utf8_lossy(&run.stderr.tail));
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(15);
    lines[start..]
        .iter()
        .map(|l| clean(l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// "worktrees" / "snapshots" when `cwd` is inside the per-task
/// isolation area under home (PASS there marks done before merge).
fn isolation_kind(home: &Path, cwd: &Path) -> Option<&'static str> {
    let home_canon = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    ["worktrees", "snapshots"]
        .into_iter()
        .find(|kind| cwd.starts_with(home_canon.join(kind)))
}

// ------------------------------------------------------------ command

pub(crate) fn cmd_verify(home: &Path, tail: &[String]) -> CliResult<()> {
    let args = parse_args(
        tail,
        &[
            "claim",
            "cwd",
            "agent",
            "files",
            "test-cmd",
            "expect-exit",
            "expect-output",
            "timeout",
        ],
        &["approve"],
    )?;
    if args.help() {
        println!("{VERIFY_HELP}");
        return Ok(());
    }
    let task_id = one_positional(&args, "verify")?;
    let claim = args
        .flag("claim")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| CliError::usage("verify requires --claim S (what the worker claims)"))?
        .to_string();
    let mut claimed_files: Vec<String> = Vec::new();
    if let Some(raw) = args.flag("files") {
        for part in raw.split(',') {
            let part = part.trim();
            if part.is_empty() {
                return Err(CliError::usage(
                    "--files takes comma-separated relative paths, e.g. --files src/a.rs,src/b.rs",
                ));
            }
            let normalized = normalize_claimed(part)?;
            if !claimed_files.contains(&normalized) {
                claimed_files.push(normalized);
            }
        }
    }
    let test_cmd = args
        .flag("test-cmd")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string());
    if claimed_files.is_empty() && test_cmd.is_none() {
        return Err(CliError::usage(
            "verify requires evidence: --files a.rs,b.rs and/or --test-cmd \"CMD\" \
             (a claim alone is never accepted, QA-AG-11)",
        ));
    }
    if test_cmd.is_none()
        && (args.flag("expect-exit").is_some() || args.flag("expect-output").is_some())
    {
        return Err(CliError::usage(
            "--expect-exit/--expect-output only make sense with --test-cmd",
        ));
    }
    let expect_exit: i32 = match args.flag("expect-exit") {
        Some(v) => {
            let n: i32 = v
                .parse()
                .map_err(|_| CliError::usage(format!("invalid --expect-exit {v:?} (0-255)")))?;
            if !(0..=255).contains(&n) {
                return Err(CliError::usage(format!(
                    "invalid --expect-exit {v:?} (0-255)"
                )));
            }
            n
        }
        None => 0,
    };
    let expect_output = args.flag("expect-output").map(|s| s.to_string());
    if let Some(x) = &expect_output {
        if x.is_empty() {
            return Err(CliError::usage("--expect-output must not be empty"));
        }
    }
    let timeout_secs: u64 = match args.flag("timeout") {
        Some(v) => v
            .parse()
            .map_err(|_| CliError::usage(format!("invalid --timeout {v:?} (seconds)")))?,
        None => DEFAULT_TIMEOUT_SECS,
    };
    if timeout_secs == 0 || timeout_secs > MAX_TIMEOUT_SECS {
        return Err(CliError::usage(format!(
            "--timeout must be 1..={MAX_TIMEOUT_SECS} seconds"
        )));
    }
    let cwd = match args.flag("cwd") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir().map_err(|e| io_err("current directory", e))?,
    };
    if !cwd.is_dir() {
        return Err(CliError::runtime(format!(
            "--cwd {} does not exist or is not a directory",
            cwd.display()
        )));
    }
    // Record the absolute path in the verdict: "." is useless audit
    // evidence a week later.
    let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
    // Tokenize before touching state: a malformed declared command is
    // a usage error, not a verdict on the claim.
    let test_argv = match &test_cmd {
        Some(cmd) => Some(split_argv(cmd).map_err(CliError::usage)?),
        None => None,
    };

    // The task must exist and be open before any evidence work (and
    // certainly before re-running anything).
    let (cfg, _) = load_config(home)?;
    let records = load_tasks(home, &cfg)?;
    let rec = records
        .iter()
        .find(|r| r.task.id == task_id)
        .ok_or_else(|| CliError::runtime(format!("no such task: {task_id}")))?;
    if rec.status == "done" || rec.status == "cancelled" {
        return Err(CliError::runtime(format!(
            "{task_id} is already {}; nothing to verify",
            rec.status
        )));
    }
    // Lifecycle binding (same dependency rule as `task start` /
    // `launch --task`): evidence alone must not close a task that
    // could not legitimately have been worked on. todo (with
    // dependencies done) and in_progress may verify; blocked may
    // not. Refused before any evidence work or test re-run, and no
    // verdict is recorded for a lifecycle refusal.
    if rec.status == "blocked" {
        return Err(CliError::runtime(format!(
            "{task_id} is blocked; unblock/start it before verifying a completion claim"
        )));
    }
    if !matches!(rec.status.as_str(), "todo" | "in_progress") {
        return Err(CliError::runtime(format!(
            "{task_id} has unknown status {:?}; refusing to verify",
            rec.status
        )));
    }
    let unmet = crate::unmet_dep_ids(&records, rec);
    if !unmet.is_empty() {
        return Err(CliError::runtime(format!(
            "{task_id} cannot be verified done: dependencies not done: {}",
            unmet.join(", ")
        )));
    }
    let agent = args
        .flag("agent")
        .filter(|a| !a.trim().is_empty())
        .map(|a| a.to_string());
    if let Some(agent) = &agent {
        if cfg.agent(agent).is_none() {
            return Err(CliError::runtime(format!(
                "unknown --agent {agent:?} (roster: {})",
                cfg.agents
                    .iter()
                    .map(|a| a.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    if let (Some(agent), Some(assignee)) = (&agent, &rec.task.assignee) {
        if agent != assignee {
            return Err(CliError::runtime(format!(
                "{task_id} is assigned to {assignee}, not {agent}; verify as the                  assignee (--agent {assignee}) or reassign the task first"
            )));
        }
    }

    println!("verify {task_id}: claim {:?}", clean(&claim));
    println!("  cwd: {}", cwd.display());

    let mut checks: Vec<Check> = Vec::new();
    // Bind the verdict to the lifecycle state it was judged under.
    let lifecycle = Check::pass(format!(
        "task {task_id} lifecycle: status {}, dependencies done, assignee {}{}",
        rec.status,
        rec.task.assignee.as_deref().unwrap_or("-"),
        match &agent {
            Some(a) => format!(", verified as --agent {a}"),
            None => ", no --agent given (assignee not enforced)".to_string(),
        }
    ));
    println!("  {}", clean(&lifecycle.line()));
    checks.push(lifecycle);
    let mut changed_files: Vec<String> = Vec::new();
    if !claimed_files.is_empty() {
        let (file_checks, changed) = check_files(&cwd, &claimed_files);
        changed_files = changed;
        for check in &file_checks {
            println!("  {}", clean(&check.line()));
        }
        if !changed_files.is_empty() {
            let shown: Vec<String> = changed_files.iter().take(20).map(|f| clean(f)).collect();
            let more = if changed_files.len() > 20 {
                format!(" (+{} more)", changed_files.len() - 20)
            } else {
                String::new()
            };
            println!(
                "  evidence: {} changed file(s) in git: {}{more}",
                changed_files.len(),
                shown.join(", ")
            );
        }
        checks.extend(file_checks);
    }

    let mut exit_code: Option<i64> = None;
    if let (Some(cmd), Some(argv)) = (&test_cmd, &test_argv) {
        if checks.iter().any(|c| !c.pass) {
            // Already rejected on file evidence; do not execute a
            // worker-declared command for a dead claim.
            println!("  note: --test-cmd not re-run (file evidence already FAILED)");
        } else if !args.has("approve") {
            println!("  would re-run (NOT executed): argv {argv:?}");
            println!(
                "  in cwd {}, timeout {timeout_secs}s, minimized env ({}), stdin closed",
                cwd.display(),
                ENV_ALLOWLIST.join("/")
            );
            println!(
                "  expected: exit {expect_exit}{}",
                expect_output
                    .as_ref()
                    .map(|x| format!(", output containing {x:?}"))
                    .unwrap_or_default()
            );
            return Err(CliError::runtime(format!(
                "refusing to re-run the declared test command without --approve \
                 (code execution, same approval model as `launch`): {cmd:?} — \
                 no verdict recorded, {task_id} not done"
            )));
        } else {
            println!("  re-running declared test command: argv {argv:?}");
            let checks_before_test = checks.len();
            let run = run_test_cmd(argv, &cwd, Duration::from_secs(timeout_secs));
            exit_code = run.exit_code.map(|c| c as i64);
            if let Some(err) = &run.spawn_error {
                checks.push(Check::fail(format!("test command {err}")));
            } else if run.timed_out {
                checks.push(Check::fail(format!(
                    "test command timed out after {timeout_secs}s and was killed \
                     (expected exit {expect_exit})"
                )));
            } else {
                match run.exit_code {
                    Some(code) if code == expect_exit => checks.push(Check::pass(format!(
                        "test exit code {code} == expected {expect_exit} (re-run here, \
                         not worker-reported)"
                    ))),
                    Some(code) => checks.push(Check::fail(format!(
                        "test exit code {code} != expected {expect_exit} (re-run here; \
                         the declared test does not pass as claimed)"
                    ))),
                    None => checks.push(Check::fail(format!(
                        "test command died by signal {} (expected exit {expect_exit})",
                        run.signal
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| "?".into())
                    ))),
                }
            }
            if let Some(needle) = &expect_output {
                if run.spawn_error.is_none() {
                    let found = contains_bytes(&run.stdout.head, needle.as_bytes())
                        || contains_bytes(&run.stderr.head, needle.as_bytes())
                        || contains_bytes(&run.stdout.tail, needle.as_bytes())
                        || contains_bytes(&run.stderr.tail, needle.as_bytes());
                    if found {
                        checks.push(Check::pass(format!(
                            "test output contains expected {needle:?} (real re-run output)"
                        )));
                    } else {
                        checks.push(Check::fail(format!(
                            "test output does NOT contain expected {needle:?} \
                             ({} stdout + {} stderr bytes captured; fabricated or \
                             stale test report?)",
                            run.stdout.total, run.stderr.total
                        )));
                    }
                }
            }
            let tail_text = output_tail(&run);
            if !tail_text.trim().is_empty() {
                println!("  --- re-run output tail ---");
                for line in tail_text.lines() {
                    println!("  | {line}");
                }
                println!("  --- end output tail ---");
            }
            // Print the test checks after the output they judge.
            for check in &checks[checks_before_test..] {
                println!("  {}", clean(&check.line()));
            }
            // Evidence must survive the test re-run: a command that
            // checks out / commits / deletes the claimed files
            // destroys its own evidence and FAILs, however green it
            // was. Recheck with the same strict semantics.
            if !claimed_files.is_empty() {
                let (rechecks, changed) = check_files(&cwd, &claimed_files);
                changed_files = changed;
                for check in &rechecks {
                    let relabelled = Check {
                        pass: check.pass,
                        label: format!("after test re-run: {}", check.label),
                    };
                    println!("  {}", clean(&relabelled.line()));
                    checks.push(relabelled);
                }
            }
        }
    }

    let passed = !checks.is_empty() && checks.iter().all(|c| c.pass);
    let record = Verification {
        task_id: task_id.clone(),
        verdict: if passed { "pass" } else { "fail" }.into(),
        claim: claim.clone(),
        cwd: cwd.display().to_string(),
        files: claimed_files.clone(),
        changed_files: changed_files.clone(),
        test_cmd: test_cmd.clone().unwrap_or_default(),
        exit_code,
        checks: checks.iter().map(|c| c.line()).collect(),
        verified_at: iso8601_utc(now_unix()),
    };

    // Record + (on PASS) mark done under the home lock. The lock is
    // taken only here, never across the test re-run, so a long test
    // does not block other mutating commands (same reasoning as
    // `launch` staying unlocked).
    let _lock = acquire_home_lock(home)?;
    append_verification(home, record)?;
    if passed {
        let (cfg, _) = load_config(home)?;
        let mut records = load_tasks(home, &cfg)?;
        let pos = records
            .iter()
            .position(|r| r.task.id == task_id)
            .ok_or_else(|| CliError::runtime(format!("no such task: {task_id}")))?;
        if records[pos].status == "done" {
            println!(
                "verdict: PASS (recorded in {}); {task_id} was already done",
                verifications_path(home).display()
            );
            return Ok(());
        }
        if records[pos].status == "cancelled" {
            return Err(CliError::runtime(format!(
                "verdict PASS recorded, but {task_id} was cancelled meanwhile; not marking done"
            )));
        }
        if records[pos].status == "blocked" {
            return Err(CliError::runtime(format!(
                "verdict PASS recorded, but {task_id} was blocked meanwhile; not marking done"
            )));
        }
        let unmet = crate::unmet_dep_ids(&records, &records[pos].clone());
        if !unmet.is_empty() {
            return Err(CliError::runtime(format!(
                "verdict PASS recorded, but {task_id} dependencies are not done: {};                  not marking done",
                unmet.join(", ")
            )));
        }
        records[pos].task.state = LifecycleState::Dormant;
        records[pos].task.completed = true;
        records[pos].task.checkpoint = Some(Checkpoint::new(&claim, "verify"));
        records[pos].status = "done".into();
        records[pos].summary = claim.clone();
        records[pos].updated_at = iso8601_utc(now_unix());
        save_tasks(home, &records)?;
        write_state_best_effort(home, &cfg, Some(&records), None);
        println!(
            "verdict: PASS (recorded in {}); {task_id} done",
            verifications_path(home).display()
        );
        if let Some(kind) = isolation_kind(home, &cwd) {
            println!(
                "warning: {task_id} done but isolation not merged (--cwd is under                  <home>/{kind}); run `locus worktree merge` to land it                  (ordering: verify -> merge)"
            );
        }
        Ok(())
    } else {
        println!(
            "verdict: FAIL (recorded in {}); {task_id} NOT done",
            verifications_path(home).display()
        );
        Err(CliError::runtime(format!(
            "verification FAILED for {task_id}: claim rejected, task left open \
             (see verdict lines above and {})",
            verifications_path(home).display()
        )))
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

// ------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_argv_quotes_and_rejects_metachars() {
        assert_eq!(
            split_argv("cargo test -p locus-cli").unwrap(),
            vec!["cargo", "test", "-p", "locus-cli"]
        );
        assert_eq!(
            split_argv("sh -c 'echo a; echo b'").unwrap(),
            vec!["sh", "-c", "echo a; echo b"]
        );
        assert_eq!(
            split_argv(r#"python -c "print('hi there')""#).unwrap(),
            vec!["python", "-c", "print('hi there')"]
        );
        assert_eq!(
            split_argv(r"C:\tools\test.exe --flag").unwrap(),
            vec![r"C:\tools\test.exe", "--flag"]
        );
        for bad in [
            "cargo test; rm -rf .",
            "cargo test && echo ok",
            "cargo test | tee log",
            "echo $(whoami)",
            "echo `whoami`",
            "cargo test > out.txt",
            "echo 'unterminated",
            "   ",
        ] {
            assert!(split_argv(bad).is_err(), "must reject {bad:?}");
        }
    }

    #[test]
    fn parse_porcelain_z_handles_rename_and_untracked() {
        let text = " M src/a.rs\0?? new.txt\0R  src/new.rs\0src/old.rs\0A  staged.rs\0";
        let changed = parse_porcelain_z(text);
        assert_eq!(changed.get("src/a.rs").map(|s| s.as_str()), Some(" M"));
        assert_eq!(changed.get("new.txt").map(|s| s.as_str()), Some("??"));
        assert_eq!(changed.get("src/new.rs").map(|s| s.as_str()), Some("R "));
        assert_eq!(changed.get("src/old.rs").map(|s| s.as_str()), Some("R "));
        assert_eq!(changed.get("staged.rs").map(|s| s.as_str()), Some("A "));
        assert_eq!(changed.len(), 5);
        assert!(parse_porcelain_z("").is_empty());
    }

    #[test]
    fn normalize_claimed_rejects_escape() {
        assert_eq!(normalize_claimed("./src/a.rs").unwrap(), "src/a.rs");
        assert!(normalize_claimed("../secret").is_err());
        assert!(normalize_claimed("/etc/passwd").is_err());
        assert!(normalize_claimed(".").is_err());
    }
}
