//! QA-AG-11 verification-layer tests: a worker's "done" claim is
//! checked against evidence the verifier collects itself (real git
//! state in temp repos, test commands really re-run), never against
//! worker-reported output. Fake claims must be rejected and leave
//! the task open; genuine evidence passes and closes the task.
//! `task done` without a PASS verdict is refused; the forced bypass
//! is marked UNVERIFIED. Dummy data only; HOME isolated.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "locus-qa-verify-{tag}-{}-{n}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn locus(home: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_locus"));
    cmd.arg("--home").arg(home).args(args);
    cmd.env_remove("LOCUS_HOME");
    cmd.env("HOME", home);
    cmd.stdin(Stdio::null());
    cmd
}
fn run(home: &Path, args: &[&str]) -> Output {
    locus(home, args).output().unwrap()
}
fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}
fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "locus {args:?} failed: {}",
        combined(&out)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Home with one open task t-1.
fn home_with_task(tag: &str) -> TempDir {
    let h = TempDir::new(tag);
    ok(&h.0, &["init"]);
    ok(
        &h.0,
        &["task", "add", "perbaiki parser", "--assignee", "sweet"],
    );
    h
}

fn task_status(home: &Path, id: &str) -> String {
    let list = ok(home, &["task", "list"]);
    list.lines()
        .find(|l| l.starts_with(id))
        .unwrap_or_else(|| panic!("{id} not in task list: {list}"))
        .to_string()
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Real temp git repo with one committed file src.rs, clean tree.
fn git_repo(tag: &str) -> TempDir {
    let repo = TempDir::new(tag);
    git(&repo.0, &["init", "-q", "."]);
    git(&repo.0, &["config", "user.email", "qa@example.invalid"]);
    git(&repo.0, &["config", "user.name", "QA"]);
    git(&repo.0, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.0.join("src.rs"), "fn main() {}\n").unwrap();
    git(&repo.0, &["add", "-A"]);
    git(&repo.0, &["commit", "-qm", "base"]);
    repo
}

fn verify_args<'a>(repo: &'a Path, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec![
        "verify",
        "t-1",
        "--cwd",
        repo.to_str().unwrap(),
        "--claim",
        "parser diperbaiki",
    ];
    args.extend_from_slice(extra);
    args
}

#[test]
fn claim_only_is_rejected() {
    let h = home_with_task("claimonly");
    let repo = git_repo("claimonly");
    let out = run(&h.0, &verify_args(&repo.0, &[]));
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
    assert!(combined(&out).contains("evidence"), "{}", combined(&out));
    assert!(task_status(&h.0, "t-1").contains("todo"));
}

#[test]
fn fake_success_clean_tree_is_rejected() {
    // Worker claims src.rs changed; tree is clean. Classic QA-AG-11.
    let h = home_with_task("clean");
    let repo = git_repo("clean");
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("FAIL"), "{text}");
    assert!(text.contains("clean"), "{text}");
    assert!(text.contains("verdict: FAIL"), "{text}");
    assert!(!task_status(&h.0, "t-1").contains("done"));
    // Verdict recorded durably, task still cannot be closed by hand.
    let verdicts = std::fs::read_to_string(h.0.join("verifications.toml")).unwrap();
    assert!(verdicts.contains("verdict = \"fail\""), "{verdicts}");
    let out = run(&h.0, &["task", "done", "t-1", "--summary", "percaya saja"]);
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("FAILED"), "{}", combined(&out));
}

#[test]
fn claimed_file_not_changed_is_rejected() {
    // Something changed, but not the claimed file.
    let h = home_with_task("wrongfile");
    let repo = git_repo("wrongfile");
    std::fs::write(repo.0.join("other.txt"), "noise\n").unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("NOT changed"), "{}", combined(&out));
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn genuine_change_and_passing_test_is_accepted() {
    let h = home_with_task("genuine");
    let repo = git_repo("genuine");
    std::fs::write(repo.0.join("src.rs"), "fn main() { /* fixed */ }\n").unwrap();
    // Real test command, re-run by the verifier; output must match.
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--files",
                "src.rs",
                "--test-cmd",
                "git diff --stat",
                "--expect-output",
                "src.rs",
                "--approve",
            ],
        ),
    );
    assert!(out.status.success(), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("PASS file src.rs changed"), "{text}");
    assert!(text.contains("PASS test exit code 0"), "{text}");
    assert!(text.contains("verdict: PASS"), "{text}");
    assert!(task_status(&h.0, "t-1").contains("done"));
    let tasks = std::fs::read_to_string(h.0.join("tasks.toml")).unwrap();
    assert!(tasks.contains("summary = \"parser diperbaiki\""), "{tasks}");
    let verdicts = std::fs::read_to_string(h.0.join("verifications.toml")).unwrap();
    assert!(verdicts.contains("verdict = \"pass\""), "{verdicts}");
    assert!(verdicts.contains("exit_code = 0"), "{verdicts}");
    // Idempotent done after PASS.
    let again = ok(&h.0, &["task", "done", "t-1", "--summary", "lagi"]);
    assert!(again.contains("already done"), "{again}");
}

#[test]
fn untracked_new_file_is_evidence() {
    let h = home_with_task("untracked");
    let repo = git_repo("untracked");
    std::fs::write(repo.0.join("new_module.rs"), "pub fn x() {}\n").unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "new_module.rs"]));
    assert!(out.status.success(), "{}", combined(&out));
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn fake_test_report_failing_command_is_rejected() {
    // Worker reports "tests pass"; the declared command really fails.
    let h = home_with_task("faketest");
    let repo = git_repo("faketest");
    std::fs::write(repo.0.join("src.rs"), "fn main() { /* fixed */ }\n").unwrap();
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--files",
                "src.rs",
                "--test-cmd",
                "git rev-parse --verify refs/heads/tidak-ada",
                "--approve",
            ],
        ),
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("FAIL test exit code"), "{text}");
    assert!(text.contains("verdict: FAIL"), "{text}");
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn wrong_output_is_rejected() {
    // Command passes but does not produce the claimed output:
    // fabricated/stale test report.
    let h = home_with_task("wrongout");
    let repo = git_repo("wrongout");
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--test-cmd",
                "git --version",
                "--expect-output",
                "test result: ok. 42 passed",
                "--approve",
            ],
        ),
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("does NOT contain expected"),
        "{}",
        combined(&out)
    );
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn test_cmd_without_approve_is_not_executed() {
    let h = home_with_task("noapprove");
    let repo = git_repo("noapprove");
    // If this ran, it would create a file in the repo.
    #[cfg(unix)]
    let cmd = "sh -c 'touch executed.txt'";
    #[cfg(not(unix))]
    let cmd = "cmd /C \"type nul > executed.txt\"";
    let out = run(&h.0, &verify_args(&repo.0, &["--test-cmd", cmd]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("would re-run (NOT executed)"), "{text}");
    assert!(text.contains("--approve"), "{text}");
    assert!(
        !repo.0.join("executed.txt").exists(),
        "command must not run without --approve"
    );
    assert!(!task_status(&h.0, "t-1").contains("done"));
    // No verdict recorded for a preview refusal.
    assert!(!h.0.join("verifications.toml").exists());
}

#[test]
fn shell_metachars_in_test_cmd_are_rejected() {
    let h = home_with_task("metachar");
    let repo = git_repo("metachar");
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &["--test-cmd", "git --version; echo pwned", "--approve"],
        ),
    );
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
    assert!(
        combined(&out).contains("metacharacter"),
        "{}",
        combined(&out)
    );
}

#[test]
fn task_done_gate_and_force_unverified() {
    let h = home_with_task("gate");
    // No verification at all: refused, with instructions.
    let out = run(&h.0, &["task", "done", "t-1", "--summary", "beres"]);
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("refusing to mark t-1 done"), "{text}");
    assert!(text.contains("locus verify t-1"), "{text}");
    assert!(!task_status(&h.0, "t-1").contains("done"));
    // Forced bypass works but is marked auditable everywhere.
    let out = run(
        &h.0,
        &[
            "task",
            "done",
            "t-1",
            "--summary",
            "beres",
            "--force-unverified",
        ],
    );
    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        combined(&out).contains("WITHOUT verification"),
        "{}",
        combined(&out)
    );
    assert!(task_status(&h.0, "t-1").contains("done"));
    let tasks = std::fs::read_to_string(h.0.join("tasks.toml")).unwrap();
    assert!(tasks.contains("summary = \"UNVERIFIED: beres\""), "{tasks}");
    let verdicts = std::fs::read_to_string(h.0.join("verifications.toml")).unwrap();
    assert!(verdicts.contains("verdict = \"unverified\""), "{verdicts}");
}

#[test]
fn non_git_cwd_existence_is_weak_evidence() {
    let h = home_with_task("nogit");
    let dir = TempDir::new("nogit-cwd");
    // Missing file: FAIL even in weak mode.
    let out = run(&h.0, &verify_args(&dir.0, &["--files", "hasil.txt"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("WEAK"), "{}", combined(&out));
    // Existing file: PASS, still labelled WEAK.
    std::fs::write(dir.0.join("hasil.txt"), "isi\n").unwrap();
    let out = run(&h.0, &verify_args(&dir.0, &["--files", "hasil.txt"]));
    assert!(out.status.success(), "{}", combined(&out));
    assert!(combined(&out).contains("WEAK"), "{}", combined(&out));
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn verify_unknown_or_terminal_task_is_refused() {
    let h = home_with_task("unknown");
    let repo = git_repo("unknown");
    let out = run(
        &h.0,
        &[
            "verify",
            "t-99",
            "--cwd",
            repo.0.to_str().unwrap(),
            "--claim",
            "x",
            "--files",
            "src.rs",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("no such task"),
        "{}",
        combined(&out)
    );
    ok(
        &h.0,
        &[
            "task",
            "done",
            "t-1",
            "--summary",
            "x",
            "--force-unverified",
        ],
    );
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("already done"),
        "{}",
        combined(&out)
    );
}

#[cfg(unix)]
#[test]
fn test_cmd_timeout_is_killed_and_rejected() {
    let h = home_with_task("timeout");
    let repo = git_repo("timeout");
    let started = std::time::Instant::now();
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--test-cmd",
                "sh -c 'sleep 30'",
                "--timeout",
                "1",
                "--approve",
            ],
        ),
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "timeout must kill promptly, took {:?}",
        started.elapsed()
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("timed out"), "{}", combined(&out));
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[cfg(unix)]
#[test]
fn test_cmd_env_is_minimized() {
    // Secrets in the parent env must not leak into the re-run.
    let h = home_with_task("envmin");
    let repo = git_repo("envmin");
    let out = locus(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--test-cmd",
                "sh -c 'echo \"key=[$QA_FAKE_SECRET]\"'",
                "--expect-output",
                "key=[]",
                "--approve",
            ],
        ),
    )
    .env("QA_FAKE_SECRET", "should-not-leak")
    .output()
    .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        !combined(&out).contains("should-not-leak"),
        "{}",
        combined(&out)
    );
}

// ------------------------------------------------------------ QA3 review-fix B

#[test]
fn git_env_poison_in_repo_never_downgrades_to_weak() {
    // GIT_DIR/GIT_WORK_TREE poison must be scrubbed from the git
    // child env: a clean committed file stays FAIL (not WEAK PASS),
    // and a genuine change still PASSes on real git evidence.
    let h = home_with_task("gitpoison");
    let repo = git_repo("gitpoison");
    let out = locus(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]))
        .env("GIT_DIR", "/nonexistent-locus-qa")
        .env("GIT_WORK_TREE", "/nonexistent-locus-qa")
        .env("GIT_INDEX_FILE", "/nonexistent-locus-qa/index")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(!combined(&out).contains("WEAK"), "{}", combined(&out));
    assert!(!task_status(&h.0, "t-1").contains("done"));
    std::fs::write(repo.0.join("src.rs"), "fn main() { /* fixed */ }\n").unwrap();
    let out = locus(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]))
        .env("GIT_DIR", "/nonexistent-locus-qa")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(!combined(&out).contains("WEAK"), "{}", combined(&out));
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn missing_git_binary_in_repo_fails_not_weak() {
    // .git exists at/above --cwd but git cannot run (PATH without
    // git): FAIL, never a silent WEAK existence PASS.
    let h = home_with_task("nogitbin");
    let repo = git_repo("nogitbin");
    let out = locus(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]))
        .env("PATH", "/nonexistent-locus-qa")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains(".git"), "{text}");
    assert!(!text.contains("WEAK evidence"), "{text}");
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn unmet_dependency_and_blocked_task_are_refused() {
    let h = home_with_task("deps");
    let repo = git_repo("deps");
    std::fs::write(repo.0.join("src.rs"), "fn main() { /* fixed */ }\n").unwrap();
    ok(
        &h.0,
        &[
            "task",
            "add",
            "lanjutan",
            "--assignee",
            "sweet",
            "--depends",
            "t-1",
        ],
    );
    // t-2 depends on unfinished t-1: genuine evidence is not enough.
    let out = run(
        &h.0,
        &[
            "verify",
            "t-2",
            "--cwd",
            repo.0.to_str().unwrap(),
            "--claim",
            "lanjutan beres",
            "--files",
            "src.rs",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("dependencies not done"),
        "{}",
        combined(&out)
    );
    assert!(!task_status(&h.0, "t-2").contains("done"));
    // Blocked task: refused even with genuine evidence.
    let tasks_path = h.0.join("tasks.toml");
    let tasks = std::fs::read_to_string(&tasks_path).unwrap();
    std::fs::write(
        &tasks_path,
        tasks.replacen("status = \"todo\"", "status = \"blocked\"", 1),
    )
    .unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("blocked"), "{}", combined(&out));
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn agent_flag_must_match_assignee_when_given() {
    let h = home_with_task("agentflag");
    let repo = git_repo("agentflag");
    std::fs::write(repo.0.join("src.rs"), "fn main() { /* fixed */ }\n").unwrap();
    let out = run(
        &h.0,
        &verify_args(&repo.0, &["--files", "src.rs", "--agent", "hantu"]),
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("unknown --agent"),
        "{}",
        combined(&out)
    );
    let out = run(
        &h.0,
        &verify_args(&repo.0, &["--files", "src.rs", "--agent", "suro"]),
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("assigned to sweet"),
        "{}",
        combined(&out)
    );
    assert!(!task_status(&h.0, "t-1").contains("done"));
    let out = run(
        &h.0,
        &verify_args(&repo.0, &["--files", "src.rs", "--agent", "sweet"]),
    );
    assert!(out.status.success(), "{}", combined(&out));
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn test_cmd_that_undoes_evidence_is_rejected() {
    // File evidence is rechecked AFTER the test re-run: a test
    // command that checks the claimed file back out destroys the
    // evidence and must FAIL, however green the command itself is.
    let h = home_with_task("undotest");
    let repo = git_repo("undotest");
    std::fs::write(repo.0.join("src.rs"), "fn main() { /* fixed */ }\n").unwrap();
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--files",
                "src.rs",
                "--test-cmd",
                "git checkout -- src.rs",
                "--approve",
            ],
        ),
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("after test re-run"), "{text}");
    assert!(text.contains("verdict: FAIL"), "{text}");
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn cwd_subdir_claims_are_strictly_cwd_relative() {
    // --cwd repo/sub --files a.txt must mean sub/a.txt; a changed
    // root a.txt is not evidence (no repo-root fallback).
    let h = home_with_task("subdir");
    let repo = git_repo("subdir");
    std::fs::create_dir_all(repo.0.join("sub")).unwrap();
    std::fs::write(repo.0.join("src.rs"), "fn main() { /* root */ }\n").unwrap();
    let sub = repo.0.join("sub");
    let out = run(&h.0, &verify_args(&sub, &["--files", "src.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("NOT changed"), "{}", combined(&out));
    assert!(!task_status(&h.0, "t-1").contains("done"));
    // The same claim passes once sub/src.rs really exists/changed.
    std::fs::write(sub.join("src.rs"), "pub fn sub() {}\n").unwrap();
    let out = run(&h.0, &verify_args(&sub, &["--files", "src.rs"]));
    assert!(out.status.success(), "{}", combined(&out));
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[cfg(unix)]
#[test]
fn mode_only_symlink_and_submodule_claims_are_rejected() {
    let h = home_with_task("weakclaims");
    let repo = git_repo("weakclaims");
    git(&repo.0, &["config", "core.fileMode", "true"]);
    // Mode-only change: no content diff, not evidence.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        repo.0.join("src.rs"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("mode-only"), "{}", combined(&out));
    git(&repo.0, &["checkout", "--", "src.rs"]);
    // Untracked symlink: not content-bearing evidence.
    std::os::unix::fs::symlink("src.rs", repo.0.join("link.rs")).unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "link.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("symlink"), "{}", combined(&out));
    std::fs::remove_file(repo.0.join("link.rs")).unwrap();
    // Nested git repo (submodule-shaped) directory claim.
    let nested = repo.0.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    git(&nested, &["init", "-q", "."]);
    std::fs::write(nested.join("f.txt"), "x\n").unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "nested"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("submodule"), "{}", combined(&out));
    std::fs::remove_dir_all(&nested).unwrap();
    // Tracked gitlink (submodule entry) claim.
    let head = Command::new("git")
        .arg("-C")
        .arg(&repo.0)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let sha = String::from_utf8_lossy(&head.stdout).trim().to_string();
    git(
        &repo.0,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{sha},submod"),
        ],
    );
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "submod"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("submodule"), "{}", combined(&out));
    git(&repo.0, &["rm", "-q", "--cached", "submod"]);
    // Added then deleted: net zero vs HEAD, not evidence.
    std::fs::write(repo.0.join("temp.rs"), "pub fn t() {}\n").unwrap();
    git(&repo.0, &["add", "temp.rs"]);
    std::fs::remove_file(repo.0.join("temp.rs")).unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "temp.rs"]));
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("no net"), "{}", combined(&out));
    assert!(!task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn deleted_file_claim_is_labelled_deleted() {
    let h = home_with_task("deleted");
    let repo = git_repo("deleted");
    std::fs::remove_file(repo.0.join("src.rs")).unwrap();
    let out = run(&h.0, &verify_args(&repo.0, &["--files", "src.rs"]));
    assert!(out.status.success(), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("DELETED"), "{text}");
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn task_done_summary_must_equal_pass_claim() {
    // A recorded PASS (e.g. verify PASSed but marking done was
    // interrupted) binds `task done` to the verified claim: a
    // different summary is refused without --force-unverified.
    let h = home_with_task("summarybind");
    std::fs::write(
        h.0.join("verifications.toml"),
        "[[verifications]]\ntask_id = \"t-1\"\nverdict = \"pass\"\n\
         claim = \"parser diperbaiki\"\nverified_at = \"2026-01-01T00:00:00Z\"\n",
    )
    .unwrap();
    let out = run(
        &h.0,
        &["task", "done", "t-1", "--summary", "klaim lain sama sekali"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("verified claim"),
        "{}",
        combined(&out)
    );
    assert!(!task_status(&h.0, "t-1").contains("done"));
    let out = run(
        &h.0,
        &["task", "done", "t-1", "--summary", "parser diperbaiki"],
    );
    assert!(out.status.success(), "{}", combined(&out));
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[cfg(unix)]
#[test]
fn grandchild_holding_pipe_keeps_partial_output() {
    // The test command exits but a grandchild keeps stdout open:
    // output already captured must still be used for
    // --expect-output (not discarded on collect timeout).
    let h = home_with_task("grandchild");
    let repo = git_repo("grandchild");
    let started = std::time::Instant::now();
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--test-cmd",
                "sh -c 'echo partial-evidence; (sleep 3 &); exit 0'",
                "--expect-output",
                "partial-evidence",
                "--approve",
            ],
        ),
    );
    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(4),
        "collect deadline must be overall, took {:?}",
        started.elapsed()
    );
    assert!(task_status(&h.0, "t-1").contains("done"));
}

#[test]
fn pass_inside_isolation_worktree_warns_not_merged() {
    // PASS inside <home>/worktrees/<task> marks done before the
    // isolation is merged; the verdict must say so.
    let h = home_with_task("isowarn");
    let iso = h.0.join("worktrees").join("t-1");
    std::fs::create_dir_all(&iso).unwrap();
    git(&iso, &["init", "-q", "."]);
    git(&iso, &["config", "user.email", "qa@example.invalid"]);
    git(&iso, &["config", "user.name", "QA"]);
    git(&iso, &["config", "commit.gpgsign", "false"]);
    std::fs::write(iso.join("src.rs"), "fn main() {}\n").unwrap();
    git(&iso, &["add", "-A"]);
    git(&iso, &["commit", "-qm", "base"]);
    std::fs::write(iso.join("src.rs"), "fn main() { /* fixed */ }\n").unwrap();
    let out = run(&h.0, &verify_args(&iso, &["--files", "src.rs"]));
    assert!(out.status.success(), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("isolation not merged"), "{text}");
    assert!(text.contains("locus worktree merge"), "{text}");
}

// ------------------------------------------------------------ orphan guard
// Verify runner spawns via the engine process runner (setsid +
// PDEATHSIG + watchdog): timeout, normal exit, and locus itself
// being killed must none of them leave the test tree behind.

#[cfg(unix)]
fn read_pid_file(path: &Path) -> u32 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                if pid > 0 {
                    return pid;
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "pid file {} never appeared",
            path.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    // kill(pid, 0) existence check via the kill utility; a zombie
    // reparented to init is reaped there, so gone means gone.
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(unix)]
fn assert_pid_dies(pid: u32, what: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while pid_alive(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    if pid_alive(pid) {
        // Do not leak the sleeper into the rest of the suite.
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
        panic!("{what} (pid {pid}) still alive after verify finished");
    }
}

#[cfg(unix)]
#[test]
fn timeout_kills_grandchild_too() {
    let h = home_with_task("timeout-gc");
    let repo = git_repo("timeout-gc");
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--test-cmd",
                "sh -c 'sleep 30 & echo $! > gc.pid; wait'",
                "--timeout",
                "1",
                "--approve",
            ],
        ),
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("timed out"), "{}", combined(&out));
    let gc = read_pid_file(&repo.0.join("gc.pid"));
    assert_pid_dies(gc, "grandchild of timed-out test command");
}

#[cfg(unix)]
#[test]
fn normal_exit_leftover_background_child_killed() {
    // Leader exits 0 at once; the background child is fully
    // detached from the pipes, so only the leftover-group kill
    // (and the watchdog) can end it. It must not outlive the PASS.
    let h = home_with_task("leftover");
    let repo = git_repo("leftover");
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--test-cmd",
                "sh -c 'sleep 30 >/dev/null 2>&1 & echo $! > gc.pid; echo done-evidence; exit 0'",
                "--expect-output",
                "done-evidence",
                "--approve",
            ],
        ),
    );
    assert!(out.status.success(), "{}", combined(&out));
    let gc = read_pid_file(&repo.0.join("gc.pid"));
    assert_pid_dies(gc, "leftover background child after normal exit");
}

#[cfg(unix)]
#[test]
fn locus_killed_test_tree_not_orphaned() {
    // Parent-death: SIGKILL locus mid re-run; PDEATHSIG kills the
    // leader and the watchdog SIGKILLs the group, so neither the
    // leader nor its grandchild survives as an orphan.
    let h = home_with_task("pdeath");
    let repo = git_repo("pdeath");
    let mut child = locus(
        &h.0,
        &verify_args(
            &repo.0,
            &[
                "--test-cmd",
                "sh -c 'echo $$ > leader.pid; sleep 30 & echo $! > gc.pid; wait'",
                "--timeout",
                "60",
                "--approve",
            ],
        ),
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    let leader = read_pid_file(&repo.0.join("leader.pid"));
    let gc = read_pid_file(&repo.0.join("gc.pid"));
    assert!(pid_alive(leader), "leader should be running pre-kill");
    child.kill().unwrap(); // SIGKILL locus itself
    let _ = child.wait();
    assert_pid_dies(leader, "test leader after locus SIGKILL");
    assert_pid_dies(gc, "test grandchild after locus SIGKILL");
}

#[cfg(unix)]
#[test]
fn signal_death_reported_with_signal_number() {
    // Exit-status semantics preserved through the engine runner:
    // death by signal is reported as such, not as an exit code.
    let h = home_with_task("signal");
    let repo = git_repo("signal");
    let out = run(
        &h.0,
        &verify_args(
            &repo.0,
            &["--test-cmd", "sh -c 'kill -TERM $$'", "--approve"],
        ),
    );
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("died by signal 15"),
        "{}",
        combined(&out)
    );
}
