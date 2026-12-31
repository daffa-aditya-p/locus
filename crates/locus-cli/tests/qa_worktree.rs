//! QA CORE-X1: isolasi same-repo per task (git worktree / snapshot).
//! Fixture git asli dengan config user lokal; fake engine hanya fault
//! injection untuk membuktikan cwd launch, bukan bukti kemampuan agent.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempHome(PathBuf);
impl TempHome {
    fn new(tag: &str) -> TempHome {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "locus-qa-worktree-{tag}-{}-{n}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempHome(path.canonicalize().unwrap())
    }
    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
}
impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn locus(home: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_locus"));
    cmd.arg("--home").arg(home).args(args);
    cmd.env_remove("LOCUS_HOME");
    cmd.stdin(Stdio::null());
    cmd
}
fn run(home: &Path, args: &[&str]) -> Output {
    locus(home, args).output().unwrap()
}
fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "locus {args:?} failed: {}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}
fn err_text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {} failed: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn make_repo(parent: &Path) -> PathBuf {
    let repo = parent.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main", "."]);
    git(&repo, &["config", "user.email", "qa@locus.test"]);
    git(&repo, &["config", "user.name", "Locus QA"]);
    std::fs::write(repo.join("f.txt"), "satu\ndua\ntiga\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    repo
}

fn commit_all(dir: &Path, msg: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", msg]);
}

fn create_ok(home: &Path, task: &str, cwd: &Path) -> String {
    ok(
        home,
        &[
            "worktree",
            "create",
            "--task",
            task,
            "--cwd",
            cwd.to_str().unwrap(),
        ],
    )
}

#[test]
fn parallel_worktrees_same_repo_edits_dont_leak() {
    let h = TempHome::new("parallel");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    // Commit kedua: --base harus dihormati.
    std::fs::write(repo.join("f.txt"), "satu-v2\ndua\ntiga\n").unwrap();
    commit_all(&repo, "v2");

    let out = ok(
        &home,
        &[
            "worktree",
            "create",
            "--task",
            "t-1",
            "--cwd",
            repo.to_str().unwrap(),
            "--base",
            "HEAD~1",
        ],
    );
    assert!(out.contains("kind=git"), "{out}");
    assert!(out.contains("branch=locus/t-1"), "{out}");
    create_ok(&home, "t-2", &repo);
    let wt1 = home.join("worktrees/t-1");
    let wt2 = home.join("worktrees/t-2");
    assert_eq!(
        std::fs::read_to_string(wt1.join("f.txt")).unwrap(),
        "satu\ndua\ntiga\n"
    );
    assert_eq!(
        std::fs::read_to_string(wt2.join("f.txt")).unwrap(),
        "satu-v2\ndua\ntiga\n"
    );

    // Dua worker mengedit file yang sama + file baru masing-masing.
    std::fs::write(wt1.join("f.txt"), "worker-1\n").unwrap();
    std::fs::write(wt1.join("only-1.txt"), "1\n").unwrap();
    std::fs::write(wt2.join("f.txt"), "worker-2\n").unwrap();
    std::fs::write(wt2.join("only-2.txt"), "2\n").unwrap();

    assert_eq!(
        std::fs::read_to_string(wt1.join("f.txt")).unwrap(),
        "worker-1\n"
    );
    assert_eq!(
        std::fs::read_to_string(wt2.join("f.txt")).unwrap(),
        "worker-2\n"
    );
    assert!(!wt1.join("only-2.txt").exists(), "edit t-2 bocor ke t-1");
    assert!(!wt2.join("only-1.txt").exists(), "edit t-1 bocor ke t-2");
    assert_eq!(
        std::fs::read_to_string(repo.join("f.txt")).unwrap(),
        "satu-v2\ndua\ntiga\n",
        "source berubah oleh worker"
    );
    assert!(!repo.join("only-1.txt").exists());

    let list = ok(&home, &["worktree", "list"]);
    assert!(list.contains("t-1 git"), "{list}");
    assert!(list.contains("t-2 git"), "{list}");
    assert!(list.contains("dirty=2"), "dirty count salah: {list}");
    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(status.contains("ahead=0"), "{status}");
    // Metadata durabel tercatat.
    let meta = std::fs::read_to_string(home.join("worktrees.toml")).unwrap();
    assert!(meta.contains("task = \"t-1\""), "{meta}");
    assert!(meta.contains("kind = \"git\""), "{meta}");
}

#[test]
fn create_refuses_dirty_source_and_duplicate() {
    let h = TempHome::new("dirty-src");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    std::fs::write(repo.join("untracked.txt"), "x\n").unwrap();
    let out = run(
        &home,
        &[
            "worktree",
            "create",
            "--task",
            "t-1",
            "--cwd",
            repo.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success(), "dirty source diterima");
    assert!(err_text(&out).contains("dirty"), "{}", err_text(&out));
    assert!(!home.join("worktrees/t-1").exists());

    std::fs::remove_file(repo.join("untracked.txt")).unwrap();
    create_ok(&home, "t-1", &repo);
    let dup = run(
        &home,
        &[
            "worktree",
            "create",
            "--task",
            "t-1",
            "--cwd",
            repo.to_str().unwrap(),
        ],
    );
    assert!(!dup.status.success(), "create duplikat diterima");
    assert!(
        err_text(&dup).contains("already has isolation"),
        "{}",
        err_text(&dup)
    );
}

#[test]
fn task_id_traversal_refused() {
    let h = TempHome::new("traversal");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    for bad in ["../evil", "..", "a/b", "/tmp/evil", "-x", ".hidden"] {
        let out = run(
            &home,
            &[
                "worktree",
                "create",
                "--task",
                bad,
                "--cwd",
                repo.to_str().unwrap(),
            ],
        );
        assert_eq!(out.status.code(), Some(2), "--task {bad:?} diterima");
    }
    assert!(!h.0.join("evil").exists());
    assert!(!home.join("evil").exists());
    assert!(ok(&home, &["worktree", "list"]).contains("no worktree isolation"));
}

#[test]
fn merge_clean_succeeds_and_requires_approve() {
    let h = TempHome::new("merge-clean");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let wt = home.join("worktrees/t-1");
    std::fs::write(wt.join("f.txt"), "hasil-worker\ndua\ntiga\n").unwrap();
    std::fs::write(wt.join("baru.txt"), "baru\n").unwrap();

    // Dirty worktree: merge ditolak walau --approve.
    let dirty = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(!dirty.status.success());
    assert!(
        err_text(&dirty).contains("uncommitted"),
        "{}",
        err_text(&dirty)
    );

    commit_all(&wt, "worker");
    let head_before = git(&repo, &["rev-parse", "HEAD"]);
    // Tanpa --approve: plan dicetak, ditolak, source utuh.
    let noapprove = run(&home, &["worktree", "merge", "--task", "t-1"]);
    assert!(
        !noapprove.status.success(),
        "merge tanpa --approve diterima"
    );
    assert!(
        err_text(&noapprove).contains("merge plan"),
        "{}",
        err_text(&noapprove)
    );
    assert!(
        err_text(&noapprove).contains("not approved"),
        "{}",
        err_text(&noapprove)
    );
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head_before);
    assert!(!repo.join("baru.txt").exists());

    let merged = ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(merged.contains("merged:"), "{merged}");
    assert!(merged.contains("resulting commit"), "{merged}");
    assert_eq!(
        std::fs::read_to_string(repo.join("f.txt")).unwrap(),
        "hasil-worker\ndua\ntiga\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("baru.txt")).unwrap(),
        "baru\n"
    );
    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(
        status.contains("ahead=0"),
        "setelah merge ahead bukan 0: {status}"
    );
    // Merge kedua: no-op jujur.
    let again = ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(again.contains("nothing to do"), "{again}");
    // Remove setelah merge bersih tanpa --force.
    ok(&home, &["worktree", "remove", "--task", "t-1"]);
    assert!(!wt.exists());
    assert!(git(&repo, &["branch", "--list", "locus/t-1"]).is_empty());
}

#[test]
fn merge_conflict_detected_source_untouched() {
    let h = TempHome::new("merge-conflict");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let wt = home.join("worktrees/t-1");
    std::fs::write(wt.join("f.txt"), "versi-worker\ndua\ntiga\n").unwrap();
    commit_all(&wt, "worker");
    std::fs::write(repo.join("f.txt"), "versi-source\ndua\ntiga\n").unwrap();
    commit_all(&repo, "source");
    let head_before = git(&repo, &["rev-parse", "HEAD"]);

    let out = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(!out.status.success(), "merge konflik diterima");
    let text = err_text(&out);
    assert!(text.contains("conflict"), "{text}");
    assert!(text.contains("f.txt"), "file konflik tidak disebut: {text}");
    assert_eq!(
        git(&repo, &["rev-parse", "HEAD"]),
        head_before,
        "HEAD source bergerak"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("f.txt")).unwrap(),
        "versi-source\ndua\ntiga\n"
    );
    assert!(
        !repo.join(".git/MERGE_HEAD").exists(),
        "sisa merge di source"
    );
    assert_eq!(
        git(&repo, &["status", "--porcelain"]),
        "",
        "source jadi dirty"
    );
    assert_eq!(
        std::fs::read_to_string(wt.join("f.txt")).unwrap(),
        "versi-worker\ndua\ntiga\n"
    );
    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(status.contains("ahead=1"), "{status}");
}

#[test]
fn remove_dirty_or_unmerged_refused_force_works() {
    let h = TempHome::new("remove");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let wt = home.join("worktrees/t-1");
    std::fs::write(wt.join("f.txt"), "belum-commit\n").unwrap();
    let dirty = run(&home, &["worktree", "remove", "--task", "t-1"]);
    assert!(!dirty.status.success(), "remove dirty diterima");
    assert!(wt.exists());

    commit_all(&wt, "worker");
    let unmerged = run(&home, &["worktree", "remove", "--task", "t-1"]);
    assert!(!unmerged.status.success(), "remove unmerged diterima");
    assert!(
        err_text(&unmerged).contains("not merged"),
        "{}",
        err_text(&unmerged)
    );
    assert!(wt.exists());

    let forced = ok(&home, &["worktree", "remove", "--task", "t-1", "--force"]);
    assert!(forced.contains("removed:"), "{forced}");
    assert!(!wt.exists());
    assert!(
        git(&repo, &["branch", "--list", "locus/t-1"]).is_empty(),
        "branch tersisa"
    );
    assert!(ok(&home, &["worktree", "list"]).contains("no worktree isolation"));
    let meta = std::fs::read_to_string(home.join("worktrees.toml")).unwrap();
    assert!(!meta.contains("t-1"), "metadata tersisa: {meta}");
}

#[test]
fn snapshot_isolation_merge_and_conflict() {
    let h = TempHome::new("snapshot");
    let home = h.home();
    ok(&home, &["init"]);
    let src = h.0.join("plain");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::create_dir_all(src.join("node_modules/pkg")).unwrap();
    std::fs::create_dir_all(src.join("target")).unwrap();
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    std::fs::write(src.join("sub/b.txt"), "b\n").unwrap();
    std::fs::write(src.join("node_modules/pkg/x.js"), "x\n").unwrap();
    std::fs::write(src.join("target/y"), "y\n").unwrap();

    let out = create_ok(&home, "t-1", &src);
    assert!(out.contains("kind=snapshot"), "{out}");
    let snap = home.join("snapshots/t-1");
    assert!(snap.join("a.txt").exists());
    assert!(
        !snap.join("node_modules").exists(),
        "node_modules ikut tersalin"
    );
    assert!(!snap.join("target").exists(), "target ikut tersalin");

    std::fs::write(snap.join("a.txt"), "dari-worker\n").unwrap();
    std::fs::write(snap.join("c.txt"), "c\n").unwrap();
    std::fs::remove_file(snap.join("sub/b.txt")).unwrap();
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "asli\n",
        "source bocor"
    );
    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(status.contains("dirty=3"), "{status}");
    assert!(status.contains("ahead=n/a"), "{status}");

    let noapprove = run(&home, &["worktree", "merge", "--task", "t-1"]);
    assert!(!noapprove.status.success());
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "asli\n"
    );

    let merged = ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(merged.contains("merged:"), "{merged}");
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "dari-worker\n"
    );
    assert_eq!(std::fs::read_to_string(src.join("c.txt")).unwrap(), "c\n");
    assert!(
        !src.join("sub/b.txt").exists(),
        "penghapusan tidak diteruskan"
    );
    assert!(
        src.join("node_modules/pkg/x.js").exists(),
        "excluded dir disentuh merge"
    );

    // Berubah di kedua sisi = konflik, source utuh.
    std::fs::write(snap.join("a.txt"), "worker-lagi\n").unwrap();
    std::fs::write(src.join("a.txt"), "source-lagi\n").unwrap();
    let conflict = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(
        !conflict.status.success(),
        "snapshot merge konflik diterima"
    );
    assert!(
        err_text(&conflict).contains("a.txt"),
        "{}",
        err_text(&conflict)
    );
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "source-lagi\n"
    );

    let dirty_remove = run(&home, &["worktree", "remove", "--task", "t-1"]);
    assert!(
        !dirty_remove.status.success(),
        "remove snapshot dirty diterima"
    );
    ok(&home, &["worktree", "remove", "--task", "t-1", "--force"]);
    assert!(!snap.exists());
    assert!(!home.join("snapshots/t-1.orig.toml").exists());
}

#[test]
fn snapshot_over_cap_refused_before_copying() {
    let h = TempHome::new("snapshot-cap");
    let home = h.home();
    ok(&home, &["init"]);
    let src = h.0.join("plain");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("kecil.txt"), "x\n").unwrap();
    // Sparse 300 MiB > cap 256 MiB, tanpa menulis data beneran.
    let big = std::fs::File::create(src.join("besar.bin")).unwrap();
    big.set_len(300 * 1024 * 1024).unwrap();
    drop(big);
    let out = run(
        &home,
        &[
            "worktree",
            "create",
            "--task",
            "t-1",
            "--cwd",
            src.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success(), "snapshot di atas cap diterima");
    assert!(err_text(&out).contains("cap"), "{}", err_text(&out));
    assert!(
        !home.join("snapshots/t-1").exists(),
        "copy parsial tertinggal"
    );
}

/// CORE-X1 end-to-end: dua launch paralel --isolate pada repo yang
/// sama jalan di worktree masing-masing (fake engine mencatat pwd).
#[cfg(unix)]
#[test]
fn launch_isolate_parallel_workers_use_own_worktrees() {
    use std::os::unix::fs::PermissionsExt;
    let h = TempHome::new("launch-isolate");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    let cfg_path = home.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("engine = \"agy\"", "engine = \"codex\"");
    std::fs::write(&cfg_path, cfg).unwrap();
    let bin_dir = h.0.join("fakebin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("codex");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'codex-cli 0.0.0-fake'; exit 0; fi\nif [ \"$1\" = \"--help\" ]; then echo 'usage: codex exec resume mcp --json -s --sandbox'; exit 0; fi\npwd > pwd.txt\necho marker > marker.txt\nsleep 1\npwd\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    ok(&home, &["task", "add", "kerja satu", "--assignee", "sweet"]);
    ok(&home, &["task", "add", "kerja dua", "--assignee", "suro"]);

    // --isolate tanpa --task = usage error.
    let no_task = locus(
        &home,
        &["launch", "--agent", "sweet", "--isolate", "--approve"],
    )
    .env("PATH", &path_env)
    .output()
    .unwrap();
    assert_eq!(no_task.status.code(), Some(2), "{}", err_text(&no_task));

    // Tanpa --approve: summary menunjukkan path isolasi, tapi belum
    // ada worktree yang dibuat dan tidak ada yang spawn.
    let wt1 = home.join("worktrees/t-1");
    let unapproved = locus(
        &home,
        &[
            "launch",
            "--agent",
            "sweet",
            "--task",
            "t-1",
            "--cwd",
            repo.to_str().unwrap(),
            "--isolate",
            "--headless",
            "--prompt",
            "kerja",
        ],
    )
    .env("PATH", &path_env)
    .output()
    .unwrap();
    assert!(!unapproved.status.success());
    let text = err_text(&unapproved);
    assert!(text.contains("isolation:"), "summary tanpa isolasi: {text}");
    assert!(
        text.contains(&wt1.display().to_string()),
        "summary path salah: {text}"
    );
    assert!(!wt1.exists(), "worktree dibuat sebelum approval");

    let spawn = |agent: &str, task: &str| {
        locus(
            &home,
            &[
                "launch",
                "--agent",
                agent,
                "--task",
                task,
                "--cwd",
                repo.to_str().unwrap(),
                "--isolate",
                "--approve",
                "--headless",
                "--prompt",
                "kerja",
                "--timeout",
                "30",
            ],
        )
        .env("PATH", &path_env)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
    };
    let a = spawn("sweet", "t-1");
    let b = spawn("suro", "t-2");
    let out_a = a.wait_with_output().unwrap();
    let out_b = b.wait_with_output().unwrap();
    assert!(out_a.status.success(), "launch t-1: {}", err_text(&out_a));
    assert!(out_b.status.success(), "launch t-2: {}", err_text(&out_b));

    let wt2 = home.join("worktrees/t-2");
    for wt in [&wt1, &wt2] {
        assert!(
            wt.join("marker.txt").exists(),
            "marker tidak di {}",
            wt.display()
        );
        let pwd = std::fs::read_to_string(wt.join("pwd.txt")).unwrap();
        assert_eq!(
            PathBuf::from(pwd.trim()).canonicalize().unwrap(),
            wt.canonicalize().unwrap(),
            "engine jalan di cwd yang salah"
        );
    }
    assert!(
        !repo.join("marker.txt").exists(),
        "worker menulis ke source repo"
    );
    assert!(
        !repo.join("pwd.txt").exists(),
        "worker menulis ke source repo"
    );
    assert_eq!(
        git(&repo, &["status", "--porcelain"]),
        "",
        "source jadi dirty"
    );
    let list = ok(&home, &["worktree", "list"]);
    assert!(
        list.contains("t-1 git") && list.contains("t-2 git"),
        "{list}"
    );
}

// ------------------------------------------------------------ QA3 fix A

fn make_plain(parent: &Path) -> PathBuf {
    let src = parent.join("plain");
    std::fs::create_dir_all(&src).unwrap();
    src
}

/// P1-1 varian A: source punya symlink dir -> luar (dilewati saat
/// create); worker membuat file di bawah nama yang sama di snapshot;
/// merge tidak boleh menulis ke luar source.
#[cfg(unix)]
#[test]
fn snapshot_merge_symlinked_parent_in_source_refused() {
    let h = TempHome::new("snap-link-parent-a");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    let outside = h.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    std::os::unix::fs::symlink(&outside, src.join("linkdir")).unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::create_dir_all(snap.join("linkdir")).unwrap();
    std::fs::write(snap.join("linkdir/new.txt"), "dari-worker\n").unwrap();

    let out = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(!out.status.success(), "merge lewat symlink parent diterima");
    assert!(
        !outside.join("new.txt").exists(),
        "merge menulis keluar source lewat symlink parent"
    );
}

/// P1-1 varian B: direktori asli di source diganti symlink ke luar
/// setelah create, isi luar == manifest asli; merge tidak boleh
/// menimpa file luar.
#[cfg(unix)]
#[test]
fn snapshot_merge_dir_replaced_by_symlink_refused() {
    let h = TempHome::new("snap-link-parent-b");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("sub/f.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::write(snap.join("sub/f.txt"), "dari-worker\n").unwrap();
    // Ganti sub/ di source dengan symlink ke direktori luar yang
    // isinya persis sama dengan manifest asli.
    let outside = h.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("f.txt"), "asli\n").unwrap();
    std::fs::remove_dir_all(src.join("sub")).unwrap();
    std::os::unix::fs::symlink(&outside, src.join("sub")).unwrap();

    let out = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(
        !out.status.success(),
        "merge lewat symlink pengganti diterima"
    );
    assert_eq!(
        std::fs::read_to_string(outside.join("f.txt")).unwrap(),
        "asli\n",
        "file luar tertimpa merge"
    );
}

/// P1-1 jalur delete: file dihapus di snapshot, tapi parent di source
/// sudah jadi symlink ke luar dengan isi == asli; merge tidak boleh
/// menghapus file luar.
#[cfg(unix)]
#[test]
fn snapshot_merge_delete_through_symlinked_parent_refused() {
    let h = TempHome::new("snap-link-delete");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("sub/f.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::remove_file(snap.join("sub/f.txt")).unwrap();
    let outside = h.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("f.txt"), "asli\n").unwrap();
    std::fs::remove_dir_all(src.join("sub")).unwrap();
    std::os::unix::fs::symlink(&outside, src.join("sub")).unwrap();

    let out = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(
        !out.status.success(),
        "delete lewat symlink parent diterima"
    );
    assert!(outside.join("f.txt").exists(), "file luar terhapus merge");
}

/// P1-1 hardlink: file source adalah hardlink ke file luar; copy-back
/// tidak boleh mengubah inode bersama (victim di luar utuh), tapi
/// file source sendiri tetap ter-update.
#[cfg(unix)]
#[test]
fn snapshot_merge_hardlinked_source_does_not_touch_victim() {
    let h = TempHome::new("snap-hardlink");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    let victim = h.0.join("victim.txt");
    std::fs::write(&victim, "asli\n").unwrap();
    std::fs::hard_link(&victim, src.join("a.txt")).unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::write(snap.join("a.txt"), "dari-worker\n").unwrap();

    ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "dari-worker\n"
    );
    assert_eq!(
        std::fs::read_to_string(&victim).unwrap(),
        "asli\n",
        "hardlink victim di luar ikut berubah"
    );
}

fn edit_metadata(home: &Path, from: &str, to: &str) {
    let path = home.join("worktrees.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(from),
        "metadata tidak berisi {from:?}: {text}"
    );
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// P2-3: record hasil edit tangan dengan path di luar
/// <home>/snapshots/<task> tidak boleh membuat remove --force
/// menghapus direktori korban.
#[test]
fn forged_record_path_remove_refused_victim_intact() {
    let h = TempHome::new("forged-path");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let victim = h.0.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("precious.txt"), "jangan hapus\n").unwrap();
    let snap = home.join("snapshots/t-1");
    edit_metadata(
        &home,
        &format!("path = {:?}", snap.to_string_lossy()),
        &format!("path = {:?}", victim.to_string_lossy()),
    );
    let out = run(&home, &["worktree", "remove", "--task", "t-1", "--force"]);
    assert!(!out.status.success(), "remove record palsu diterima");
    assert!(
        victim.join("precious.txt").exists(),
        "direktori korban terhapus"
    );
    assert!(snap.exists(), "snapshot asli ikut terhapus");
}

/// P2-3: branch hasil edit tangan (bukan locus/<task>) ditolak;
/// branch korban (main) dan worktree utuh.
#[test]
fn forged_record_branch_refused() {
    let h = TempHome::new("forged-branch");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    edit_metadata(&home, "branch = \"locus/t-1\"", "branch = \"main\"");
    let out = run(&home, &["worktree", "remove", "--task", "t-1", "--force"]);
    assert!(!out.status.success(), "remove branch palsu diterima");
    assert!(home.join("worktrees/t-1").exists(), "worktree terhapus");
    assert!(
        !git(&repo, &["branch", "--list", "main"]).is_empty(),
        "branch main korban terhapus"
    );
}

/// P2-3: source snapshot hasil edit tangan ke root filesystem
/// ditolak saat merge, tidak ada yang ditulis.
#[test]
fn forged_snapshot_source_root_merge_refused() {
    let h = TempHome::new("forged-source");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    std::fs::write(home.join("snapshots/t-1/a.txt"), "dari-worker\n").unwrap();
    edit_metadata(
        &home,
        &format!("source = {:?}", src.to_string_lossy()),
        "source = \"/\"",
    );
    let out = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(!out.status.success(), "merge ke source palsu / diterima");
}

/// P2-3: source git hasil edit tangan ke repo lain ditolak saat
/// merge/remove (worktree bukan milik repo itu).
#[test]
fn forged_git_source_other_repo_refused() {
    let h = TempHome::new("forged-git-source");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let other_parent = h.0.join("other");
    std::fs::create_dir_all(&other_parent).unwrap();
    let other = make_repo(&other_parent);
    edit_metadata(
        &home,
        &format!("source = {:?}", repo.to_string_lossy()),
        &format!("source = {:?}", other.to_string_lossy()),
    );
    let merge = run(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(!merge.status.success(), "merge ke repo palsu diterima");
    let remove = run(&home, &["worktree", "remove", "--task", "t-1", "--force"]);
    assert!(!remove.status.success(), "remove via repo palsu diterima");
    assert!(home.join("worktrees/t-1").exists(), "worktree terhapus");
}

/// P2-7 git: file ignored di worktree adalah kerja yang tidak
/// dibawa merge dan hilang saat remove; status menghitungnya,
/// merge memperingatkan, remove tanpa --force menolak.
#[test]
fn git_ignored_file_counted_merge_warns_remove_refused() {
    let h = TempHome::new("git-ignored");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    std::fs::write(repo.join(".gitignore"), "precious.txt\n").unwrap();
    commit_all(&repo, "ignore precious");
    create_ok(&home, "t-1", &repo);
    let wt = home.join("worktrees/t-1");
    std::fs::write(wt.join("precious.txt"), "kerja worker\n").unwrap();

    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(status.contains("ignored=1"), "status: {status}");
    assert!(status.contains("dirty=0"), "status: {status}");

    let merge = ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(
        merge.contains("ignored"),
        "merge tidak memperingatkan ignored: {merge}"
    );

    let remove = run(&home, &["worktree", "remove", "--task", "t-1"]);
    assert!(!remove.status.success(), "remove membuang ignored senyap");
    assert!(
        err_text(&remove).contains("ignored"),
        "{}",
        err_text(&remove)
    );
    assert!(wt.join("precious.txt").exists(), "precious hilang");
    ok(&home, &["worktree", "remove", "--task", "t-1", "--force"]);
    assert!(!wt.exists());
}

/// P2-7 snapshot: perubahan mode saja (chmod +x) terlihat di status,
/// menghalangi remove, dan diteruskan merge ke source.
#[cfg(unix)]
#[test]
fn snapshot_mode_only_change_counted_and_merged() {
    use std::os::unix::fs::PermissionsExt;
    let h = TempHome::new("snap-mode");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
    std::fs::set_permissions(src.join("run.sh"), std::fs::Permissions::from_mode(0o644)).unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::set_permissions(snap.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();

    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(
        status.contains("dirty=1"),
        "mode-only tidak terlihat: {status}"
    );
    let remove = run(&home, &["worktree", "remove", "--task", "t-1"]);
    assert!(!remove.status.success(), "remove membuang mode-only senyap");

    ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    let mode = std::fs::metadata(src.join("run.sh"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o755, "mode tidak diteruskan merge");
    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(status.contains("dirty=0"), "setelah merge: {status}");
    ok(&home, &["worktree", "remove", "--task", "t-1"]);
}

/// P2-7 snapshot: isi direktori terkecuali (target/) dan direktori
/// kosong baru dihitung status, diperingatkan merge (tidak disalin),
/// dan menghalangi remove tanpa --force.
#[test]
fn snapshot_excluded_and_empty_dir_counted_remove_refused() {
    let h = TempHome::new("snap-excluded");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::create_dir_all(snap.join("target")).unwrap();
    std::fs::write(snap.join("target/work.txt"), "hasil build\n").unwrap();
    std::fs::create_dir_all(snap.join("empty-new")).unwrap();

    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(status.contains("excluded=1"), "status: {status}");
    assert!(status.contains("new_empty_dirs=1"), "status: {status}");
    assert!(status.contains("dirty=0"), "status: {status}");

    let merge = ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(
        merge.contains("excluded") && merge.contains("not copied"),
        "merge tidak memperingatkan: {merge}"
    );
    assert!(!src.join("target/work.txt").exists(), "excluded ikut merge");
    assert!(!src.join("empty-new").exists(), "empty dir ikut merge");

    let remove = run(&home, &["worktree", "remove", "--task", "t-1"]);
    assert!(!remove.status.success(), "remove membuang excluded senyap");
    assert!(snap.join("target/work.txt").exists());
    ok(&home, &["worktree", "remove", "--task", "t-1", "--force"]);
    assert!(!snap.exists());
}

/// P2-7 compat: manifest format lama (tanpa mode/dirs) tetap bisa
/// dibaca; perubahan mode tidak terdeteksi (residual terdokumentasi)
/// tapi status/remove tidak rusak.
#[cfg(unix)]
#[test]
fn snapshot_old_manifest_without_mode_still_loads() {
    use std::os::unix::fs::PermissionsExt;
    let h = TempHome::new("snap-old-manifest");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let manifest = home.join("snapshots/t-1.orig.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let old: String = text
        .split("\n[[dirs]]")
        .next()
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("mode ="))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&manifest, old).unwrap();
    let snap = home.join("snapshots/t-1");
    std::fs::set_permissions(snap.join("a.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let status = ok(&home, &["worktree", "status", "--task", "t-1"]);
    assert!(status.contains("dirty=0"), "manifest lama: {status}");
    ok(&home, &["worktree", "remove", "--task", "t-1"]);
}

// ------------------------------------------------------------ crash journal
// Tanam journal + state parsial seolah crash di tengah operasi,
// lalu perintah worktree berikutnya wajib memulihkan ke state
// konsisten atau menolak presisi dengan journal dipertahankan.

fn journal_file(home: &Path) -> PathBuf {
    home.join("worktrees.journal.toml")
}

#[allow(clippy::too_many_arguments)]
fn plant_journal(
    home: &Path,
    op: &str,
    phase: &str,
    task: &str,
    kind: &str,
    source: &Path,
    path: &Path,
    branch: &str,
    base: &str,
    extra: &str,
) {
    let text = format!(
        "version = 1\nop = \"{op}\"\nphase = \"{phase}\"\ntask = \"{task}\"\nkind = \"{kind}\"\nsource = \"{}\"\npath = \"{}\"\nbranch = \"{branch}\"\nbase = \"{base}\"\nsubdir = \"\"\ncreated_at = \"2026-12-31T00:00:00Z\"\nsource_head = \"\"\nresult = \"\"\nforce = false\n{extra}",
        source.display(),
        path.display()
    );
    std::fs::write(journal_file(home), text).unwrap();
}

fn file_mode_of(path: &Path) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| (m.permissions().mode() & 0o7777) as i64)
            .unwrap_or(-1)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        -1
    }
}

fn branch_exists(repo: &Path, branch: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[test]
fn journal_create_git_prepared_rolls_back() {
    // Crash setelah `git worktree add`, sebelum record tersimpan.
    let h = TempHome::new("journal-create-git");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    let dest = home.join("worktrees/t-9");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "locus/t-9",
            dest.to_str().unwrap(),
            &base,
        ],
    );
    plant_journal(
        &home,
        "create",
        "prepared",
        "t-9",
        "git",
        &repo,
        &dest,
        "locus/t-9",
        &base,
        "",
    );
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("rolled back"), "{out}");
    assert!(!dest.exists(), "worktree parsial tidak dibersihkan");
    assert!(
        !branch_exists(&repo, "locus/t-9"),
        "branch create tidak dihapus"
    );
    assert!(!journal_file(&home).exists());
    // Create ulang untuk task yang sama sekarang bisa.
    create_ok(&home, "t-9", &repo);
    assert!(
        !journal_file(&home).exists(),
        "operasi normal meninggalkan journal"
    );
}

#[test]
fn journal_create_snapshot_prepared_rolls_back() {
    // Crash di tengah copy snapshot: dest parsial + manifest, tanpa record.
    let h = TempHome::new("journal-create-snap");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    let dest = home.join("snapshots/t-9");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("a.txt"), "par").unwrap();
    std::fs::write(home.join("snapshots/t-9.orig.toml"), "version = 2\n").unwrap();
    plant_journal(
        &home, "create", "prepared", "t-9", "snapshot", &src, &dest, "", "", "",
    );
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("rolled back"), "{out}");
    assert!(!dest.exists());
    assert!(!home.join("snapshots/t-9.orig.toml").exists());
    assert!(!journal_file(&home).exists());
}

#[test]
fn journal_create_recorded_rolls_forward() {
    // Crash setelah record tersimpan, sebelum journal dihapus:
    // isolasi utuh, journal saja yang dibersihkan.
    let h = TempHome::new("journal-create-recorded");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    let dest = home.join("worktrees/t-1");
    plant_journal(
        &home,
        "create",
        "prepared",
        "t-1",
        "git",
        &repo,
        &dest,
        "locus/t-1",
        &base,
        "",
    );
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("already recorded"), "{out}");
    assert!(dest.is_dir(), "isolasi tercatat ikut terhapus");
    assert!(branch_exists(&repo, "locus/t-1"));
    assert!(!journal_file(&home).exists());
}

#[test]
fn journal_merge_git_applied_updates_record_base() {
    // Crash setelah merge commit, sebelum worktrees.toml diperbarui.
    let h = TempHome::new("journal-merge-git");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    let wt = home.join("worktrees/t-1");
    std::fs::write(wt.join("f.txt"), "kerja worker\n").unwrap();
    commit_all(&wt, "worker");
    git(
        &repo,
        &["merge", "--no-ff", "-m", "merge locus/t-1", "locus/t-1"],
    );
    let merged_head = git(&repo, &["rev-parse", "HEAD"]);
    // Journal prepared dengan source_head = sebelum merge.
    let extra = "";
    plant_journal(
        &home,
        "merge",
        "prepared",
        "t-1",
        "git",
        &repo,
        &wt,
        "locus/t-1",
        &base,
        extra,
    );
    let text = std::fs::read_to_string(journal_file(&home))
        .unwrap()
        .replace("source_head = \"\"", &format!("source_head = \"{base}\""));
    std::fs::write(journal_file(&home), text).unwrap();
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("already applied"), "{out}");
    let meta = std::fs::read_to_string(home.join("worktrees.toml")).unwrap();
    assert!(
        meta.contains(&merged_head),
        "base record tidak diperbarui: {meta}"
    );
    assert!(!journal_file(&home).exists());
}

#[test]
fn journal_merge_git_not_applied_clears_and_retry_works() {
    let h = TempHome::new("journal-merge-git-pending");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    let wt = home.join("worktrees/t-1");
    std::fs::write(wt.join("f.txt"), "kerja worker\n").unwrap();
    commit_all(&wt, "worker");
    plant_journal(
        &home,
        "merge",
        "prepared",
        "t-1",
        "git",
        &repo,
        &wt,
        "locus/t-1",
        &base,
        "",
    );
    let text = std::fs::read_to_string(journal_file(&home))
        .unwrap()
        .replace("source_head = \"\"", &format!("source_head = \"{base}\""));
    std::fs::write(journal_file(&home), text).unwrap();
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("had not been applied"), "{out}");
    assert_eq!(
        git(&repo, &["rev-parse", "HEAD"]),
        base,
        "source berubah padahal merge belum jalan"
    );
    assert!(!journal_file(&home).exists());
    ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert_eq!(
        std::fs::read_to_string(repo.join("f.txt")).unwrap(),
        "kerja worker\n"
    );
    assert!(!journal_file(&home).exists());
}

#[test]
fn journal_merge_snapshot_partial_rolls_forward() {
    // Crash di tengah apply: a.txt sudah ter-copy, b.txt belum
    // terhapus, manifest belum diperbarui.
    let h = TempHome::new("journal-merge-snap");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    std::fs::write(src.join("b.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::write(snap.join("a.txt"), "baru\n").unwrap();
    std::fs::remove_file(snap.join("b.txt")).unwrap();
    // Apply parsial manual: copy a.txt saja.
    std::fs::write(src.join("a.txt"), "baru\n").unwrap();
    // sha256("baru\n") + mode nyata file snapshot.
    let extra = format!(
        "files = [\"copy cf5ce0e45161993c3a9b172ba04b4f633d86f3daa134f5e7ab59f07fed625e36 {} a.txt\", \"delete b.txt\"]\n",
        file_mode_of(&snap.join("a.txt"))
    );
    plant_journal(
        &home, "merge", "prepared", "t-1", "snapshot", &src, &snap, "", "", &extra,
    );
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("snapshot finished"), "{out}");
    assert!(
        !src.join("b.txt").exists(),
        "delete journal tidak diterapkan"
    );
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "baru\n"
    );
    assert!(!journal_file(&home).exists());
    // Manifest tertambal: merge berikutnya tidak ada kerja tersisa.
    let out = ok(&home, &["worktree", "merge", "--task", "t-1", "--approve"]);
    assert!(out.contains("nothing to do"), "{out}");
}

#[test]
fn journal_merge_snapshot_conflict_refuses_until_reconciled() {
    // Source berubah setelah crash: recovery menolak presisi,
    // journal dipertahankan, operasi lain ikut ditolak.
    let h = TempHome::new("journal-merge-snap-conflict");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::write(snap.join("a.txt"), "baru\n").unwrap();
    std::fs::write(src.join("a.txt"), "edit orang lain\n").unwrap();
    let extra = format!(
        "files = [\"copy cf5ce0e45161993c3a9b172ba04b4f633d86f3daa134f5e7ab59f07fed625e36 {} a.txt\"]\n",
        file_mode_of(&snap.join("a.txt"))
    );
    plant_journal(
        &home, "merge", "prepared", "t-1", "snapshot", &src, &snap, "", "", &extra,
    );
    let out = run(&home, &["worktree", "list"]);
    assert!(
        !out.status.success(),
        "recovery konflik diterima: {}",
        err_text(&out)
    );
    assert!(err_text(&out).contains("a.txt"), "{}", err_text(&out));
    assert!(
        journal_file(&home).exists(),
        "journal hilang padahal belum pulih"
    );
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "edit orang lain\n",
        "source tertimpa recovery yang ditolak"
    );
    // Operasi lain ditolak selama journal belum beres.
    let out = run(
        &home,
        &[
            "worktree",
            "create",
            "--task",
            "t-2",
            "--cwd",
            src.to_str().unwrap(),
        ],
    );
    assert!(
        !out.status.success(),
        "create jalan di atas journal belum pulih"
    );
    // Bereskan manual (source kembali ke asli), recovery berhasil.
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    ok(&home, &["worktree", "list"]);
    assert_eq!(
        std::fs::read_to_string(src.join("a.txt")).unwrap(),
        "baru\n"
    );
    assert!(!journal_file(&home).exists());
}

#[test]
fn journal_remove_git_partial_rolls_forward() {
    // Crash setelah worktree terhapus, sebelum branch+record.
    let h = TempHome::new("journal-remove-git");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    create_ok(&home, "t-1", &repo);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    let wt = home.join("worktrees/t-1");
    git(&repo, &["worktree", "remove", wt.to_str().unwrap()]);
    plant_journal(
        &home,
        "remove",
        "prepared",
        "t-1",
        "git",
        &repo,
        &wt,
        "locus/t-1",
        &base,
        "",
    );
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("remove task t-1 finished"), "{out}");
    assert!(
        !branch_exists(&repo, "locus/t-1"),
        "branch tidak dihapus recovery"
    );
    assert!(!journal_file(&home).exists());
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("no worktree isolation"), "{out}");
}

#[test]
fn journal_remove_snapshot_partial_rolls_forward() {
    // Crash di tengah remove_dir_all snapshot.
    let h = TempHome::new("journal-remove-snap");
    let home = h.home();
    ok(&home, &["init"]);
    let src = make_plain(&h.0);
    std::fs::write(src.join("a.txt"), "asli\n").unwrap();
    std::fs::write(src.join("b.txt"), "asli\n").unwrap();
    create_ok(&home, "t-1", &src);
    let snap = home.join("snapshots/t-1");
    std::fs::remove_file(snap.join("a.txt")).unwrap();
    plant_journal(
        &home, "remove", "prepared", "t-1", "snapshot", &src, &snap, "", "", "",
    );
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("remove task t-1 finished"), "{out}");
    assert!(!snap.exists());
    assert!(!home.join("snapshots/t-1.orig.toml").exists());
    assert!(!journal_file(&home).exists());
    let out = ok(&home, &["worktree", "list"]);
    assert!(out.contains("no worktree isolation"), "{out}");
}

#[test]
fn journal_corrupt_refuses_all_worktree_ops() {
    let h = TempHome::new("journal-corrupt");
    let home = h.home();
    ok(&home, &["init"]);
    let repo = make_repo(&h.0);
    std::fs::write(journal_file(&home), "version = 1\nop = \"ledakkan\"\n").unwrap();
    let out = run(&home, &["worktree", "list"]);
    assert!(!out.status.success());
    assert!(err_text(&out).contains("journal"), "{}", err_text(&out));
    assert!(
        journal_file(&home).exists(),
        "journal korup dibuang diam-diam"
    );
    let out = run(
        &home,
        &[
            "worktree",
            "create",
            "--task",
            "t-1",
            "--cwd",
            repo.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success(), "create jalan di atas journal korup");
    assert!(!home.join("worktrees/t-1").exists());
}
