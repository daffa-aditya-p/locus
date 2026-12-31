//! Isolasi same-repo per task (CORE-X1): dua worker paralel pada repo
//! yang sama tidak boleh berbagi cwd.
//!
//! - Repo git: `git worktree add` di `<home>/worktrees/<task-id>` pada
//!   branch `locus/<task-id>`, dari base ref (default HEAD). Source
//!   yang dirty DITOLAK saat create: worktree hanya berisi commit base,
//!   perubahan belum-commit di source tidak akan terlihat worker dan
//!   merge-back jadi rawan — commit/stash dulu. Ini keputusan sadar,
//!   bukan keterbatasan git.
//! - Direktori non-git: snapshot copy terbatas ke
//!   `<home>/snapshots/<task-id>`. Dikecualikan di semua kedalaman:
//!   `.git`, `target`, `node_modules`. Symlink tidak diikuti dan tidak
//!   disalin (dihitung, dilaporkan). Cap: 5000 file / 256 MiB total;
//!   di atas cap create ditolak sebelum menyalin apa pun. Manifest
//!   hash SHA-256 file asli disimpan di
//!   `<home>/snapshots/<task-id>.orig.toml` untuk deteksi konflik
//!   merge-back.
//! - Metadata semua isolasi di `<home>/worktrees.toml` (atomic write,
//!   pola sama seperti tasks.toml; file korup = error, tidak ditimpa).
//! - Merge-back git: wajib `--approve`; tanpa itu hanya mencetak plan
//!   lalu menolak. Konflik dideteksi SEBELUM merge dengan
//!   `git merge-tree --write-tree` (menulis tree object ke object DB,
//!   tapi tidak menyentuh working tree/ref mana pun); konflik = tolak,
//!   kedua tree utuh, file konflik dicetak. Sukses = merge commit
//!   `--no-ff` ke HEAD source saat ini (tanpa force/rebase). Worktree
//!   atau source dirty = tolak (commit dulu), supaya tidak ada
//!   perubahan yang tertinggal senyap.
//! - Merge-back snapshot: file yang berubah di snapshot disalin balik
//!   hanya bila source tidak berubah dari aslinya; berubah di kedua
//!   sisi (atau symlink menghalangi, termasuk symlink di komponen
//!   parent mana pun) = konflik, tolak sebelum menulis apa pun.
//!   Copy-back lewat file temp + rename agar hardlink di tujuan
//!   tidak ikut berubah. Penghapusan di snapshot diteruskan bila
//!   source utuh. Direktori terkecuali tidak pernah disentuh merge.
//! - Kerja yang tidak dibawa merge tidak hilang senyap (QA3 P2-7):
//!   file ignored di worktree git, isi direktori terkecuali dan
//!   direktori kosong baru di snapshot, serta perubahan mode saja
//!   dihitung di status, diperingatkan saat merge, dan menghalangi
//!   remove tanpa --force. Residual: manifest snapshot format lama
//!   (tanpa mode/dirs) tidak bisa mendeteksi perubahan mode saja
//!   atau direktori kosong baru; direktori terkecuali yang kosong
//!   dan penghapusan direktori kosong asli juga tidak terdeteksi.
//! - Semua panggilan git argv-spawn, tanpa shell.
//! - Crash di tengah create/merge/remove: journal write-ahead di
//!   `<home>/worktrees.journal.toml` mencatat op+phase+path sebelum
//!   langkah destruktif; perintah worktree berikutnya memulihkan
//!   (create roll-back bila record belum tersimpan, merge/remove
//!   roll-forward idempoten) atau menolak presisi dengan journal
//!   dipertahankan. Detail keputusan per op di section journal.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::{
    acquire_home_lock, atomic_write, clean, ensure_home, io_err, iso8601_utc, now_unix, parse_args,
    root_tables, table_str, toml_quote, Args, CliError, CliResult, TomlValue,
};

const SNAPSHOT_MAX_FILES: usize = 5_000;
const SNAPSHOT_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Cap jalan-jalan direktori saat status/merge snapshot (worker bisa
/// menambah file; jauh di atas cap create tapi tetap terbatas).
const SNAPSHOT_WALK_MAX_FILES: usize = 50_000;
const SNAPSHOT_EXCLUDED: [&str; 3] = [".git", "target", "node_modules"];

#[derive(Debug, Clone, PartialEq)]
struct Record {
    task: String,
    source: PathBuf,
    path: PathBuf,
    branch: String,
    kind: String,   // "git" | "snapshot"
    base: String,   // commit sha (git) / "" (snapshot)
    subdir: String, // rel path cwd di dalam repo (git), "" bila root
    created_at: String,
}

// ------------------------------------------------------------ task id

/// Task id jadi nama direktori + suffix branch, jadi charset-nya
/// ketat: tolak, jangan petakan diam-diam (pemetaan `a/b`->`a_b`
/// bisa tabrakan dengan task `a_b` beneran). Ini sekaligus menutup
/// path traversal (`../evil`, `/abs`, `a/b`).
fn validate_task_id(id: &str) -> CliResult<String> {
    // Nama reserved Windows: stem sebelum '.' pertama, tanpa peduli
    // huruf besar/kecil (CON, con.txt, COM1, ... tidak bisa jadi
    // nama direktori di Windows).
    let stem = id.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    let ok = !reserved
        && !id.is_empty()
        && id.len() <= 64
        && id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !id.contains("..")
        && !id.ends_with('.')
        && !id.ends_with(".lock");
    if ok {
        Ok(id.to_string())
    } else {
        Err(CliError::usage(format!(
            "invalid --task {id:?}: use 1-64 chars [A-Za-z0-9._-], starting alphanumeric, no \"..\", not a Windows reserved name (CON/PRN/AUX/NUL/COM1-9/LPT1-9)"
        )))
    }
}

// ------------------------------------------------------------ git spawn

fn git(dir: &Path, args: &[&str]) -> CliResult<Output> {
    Command::new("git")
        .args(["-c", "core.quotepath=false", "-C"])
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| io_err("spawn git", e))
}

fn git_ok(dir: &Path, args: &[&str], ctx: &str) -> CliResult<String> {
    let out = git(dir, args)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(CliError::runtime(format!(
            "{ctx}: git {} failed: {}",
            args.join(" "),
            clean(String::from_utf8_lossy(&out.stderr).trim())
        )))
    }
}

/// (repo root, subdir relatif) bila `cwd` di dalam work tree git.
/// `Ok(None)` = bukan repo (atau git tidak ada dan tidak ada `.git`);
/// `.git` ada tapi git gagal spawn = error jujur, bukan snapshot yang
/// diam-diam membuang history.
fn git_repo_of(cwd: &Path) -> CliResult<Option<(PathBuf, String)>> {
    let out = match git(cwd, &["rev-parse", "--show-toplevel"]) {
        Ok(o) => o,
        Err(e) => {
            if cwd.join(".git").exists() {
                return Err(e);
            }
            return Ok(None);
        }
    };
    if !out.status.success() {
        return Ok(None);
    }
    let root_raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let root = PathBuf::from(&root_raw)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(root_raw));
    let subdir = cwd
        .strip_prefix(&root)
        .map(|rel| {
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default();
    Ok(Some((root, subdir)))
}

fn git_dirty_files(dir: &Path) -> CliResult<Vec<String>> {
    let out = git_ok(dir, &["status", "--porcelain"], "git status")?;
    Ok(out.lines().map(|l| l.to_string()).collect())
}

/// Jumlah entri ignored di worktree (file/dir yang cocok .gitignore).
/// Kerja ignored tidak dibawa merge dan hilang saat remove, jadi
/// wajib terlihat dan menghalangi remove tanpa --force (QA3 P2-7).
fn git_ignored_count(dir: &Path) -> CliResult<usize> {
    let out = git_ok(
        dir,
        &["status", "--porcelain", "--ignored=matching"],
        "git status --ignored",
    )?;
    Ok(out.lines().filter(|l| l.starts_with("!!")).count())
}

fn git_ahead(dir: &Path, base: &str) -> Option<usize> {
    if base.is_empty() {
        return None;
    }
    git_ok(
        dir,
        &["rev-list", "--count", &format!("{base}..HEAD")],
        "git rev-list",
    )
    .ok()
    .and_then(|s| s.parse().ok())
}

// ------------------------------------------------------------ metadata

fn metadata_path(home: &Path) -> PathBuf {
    home.join("worktrees.toml")
}

fn load_records(home: &Path) -> CliResult<Vec<Record>> {
    let path = metadata_path(home);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root = crate::parse_toml(&text)
        .map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let mut records = Vec::new();
    if let Some(tables) = root_tables(&root, "worktrees", &path)? {
        for t in tables {
            let field = |key: &str| -> CliResult<String> {
                table_str(t, key, &path, "worktree")?.ok_or_else(|| {
                    CliError::runtime(format!(
                        "{}: corrupt: worktree record missing {key:?} — file left untouched",
                        path.display()
                    ))
                })
            };
            let kind = field("kind")?;
            if kind != "git" && kind != "snapshot" {
                return Err(CliError::runtime(format!(
                    "{}: corrupt: worktree kind {kind:?} (git|snapshot) — file left untouched",
                    path.display()
                )));
            }
            let task = validate_task_id(&field("task")?).map_err(|_| {
                CliError::runtime(format!(
                    "{}: corrupt: invalid task id in worktree record — file left untouched",
                    path.display()
                ))
            })?;
            if records.iter().any(|r: &Record| r.task == task) {
                return Err(CliError::runtime(format!(
                    "{}: corrupt: duplicate worktree record for task {task} — file left untouched",
                    path.display()
                )));
            }
            let record = Record {
                task,
                source: PathBuf::from(field("source")?),
                path: PathBuf::from(field("path")?),
                branch: field("branch")?,
                kind,
                base: field("base")?,
                subdir: field("subdir")?,
                created_at: field("created_at")?,
            };
            validate_record(home, &record).map_err(|why| {
                CliError::runtime(format!(
                    "{}: corrupt: {why} — refusing to act on this record; file left untouched (fix it or move it aside)",
                    path.display()
                ))
            })?;
            records.push(record);
        }
    }
    Ok(records)
}

/// Record di worktrees.toml adalah data, bukan otoritas: record hasil
/// edit tangan tidak boleh mengarahkan remove/merge ke direktori
/// atau branch sembarang (QA3 P2-3). Path wajib persis lokasi yang
/// dibuat `create`, branch wajib `locus/<task>`, dan field lain
/// wajib berbentuk seperti yang ditulis create.
fn validate_record(home: &Path, record: &Record) -> Result<(), String> {
    let home_base = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let expected = home_base
        .join(if record.kind == "git" {
            "worktrees"
        } else {
            "snapshots"
        })
        .join(&record.task);
    if record.path != expected {
        return Err(format!(
            "worktree path {} for task {} does not match expected {}",
            record.path.display(),
            record.task,
            expected.display()
        ));
    }
    if !record.source.is_absolute() {
        return Err(format!(
            "worktree source {} for task {} is not an absolute path",
            record.source.display(),
            record.task
        ));
    }
    if record.kind == "git" {
        let expected_branch = format!("locus/{}", record.task);
        if record.branch != expected_branch {
            return Err(format!(
                "worktree branch {:?} for task {} does not match expected {expected_branch:?}",
                record.branch, record.task
            ));
        }
        let base_ok = matches!(record.base.len(), 40 | 64)
            && record.base.chars().all(|c| c.is_ascii_hexdigit());
        if !base_ok {
            return Err(format!(
                "worktree base {:?} for task {} is not a commit sha",
                record.base, record.task
            ));
        }
        let subdir_ok = record.subdir.is_empty()
            || (!record.subdir.starts_with('/')
                && !record.subdir.contains('\\')
                && record
                    .subdir
                    .split('/')
                    .all(|c| !c.is_empty() && c != "." && c != ".."));
        if !subdir_ok {
            return Err(format!(
                "worktree subdir {:?} for task {} is not a safe relative path",
                record.subdir, record.task
            ));
        }
    } else if !record.branch.is_empty() || !record.base.is_empty() || !record.subdir.is_empty() {
        return Err(format!(
            "snapshot record for task {} has non-empty branch/base/subdir",
            record.task
        ));
    }
    Ok(())
}

/// Source git wajib repo yang benar-benar memiliki worktree ini:
/// git-common-dir keduanya harus sama. Menolak source hasil edit
/// tangan yang menunjuk repo lain.
fn validate_git_source(record: &Record) -> CliResult<()> {
    let commondir = |dir: &Path| -> CliResult<PathBuf> {
        let raw = git_ok(dir, &["rev-parse", "--git-common-dir"], "git common dir")?;
        let joined = if Path::new(&raw).is_absolute() {
            PathBuf::from(&raw)
        } else {
            dir.join(&raw)
        };
        joined
            .canonicalize()
            .map_err(|e| io_err(&format!("resolve {}", joined.display()), e))
    };
    if commondir(&record.path)? != commondir(&record.source)? {
        return Err(CliError::runtime(format!(
            "worktree {} does not belong to source repo {}; refusing (record in worktrees.toml may have been edited)",
            record.path.display(),
            record.source.display()
        )));
    }
    Ok(())
}

/// Source snapshot dipilih user saat create sehingga tidak bisa
/// divalidasi penuh, tapi wajib direktori asli yang bukan root
/// filesystem, bukan LOCUS_HOME, dan tidak tumpang tindih snapshot.
fn validate_snapshot_source(home: &Path, record: &Record) -> CliResult<PathBuf> {
    if is_symlink(&record.source) || !record.source.is_dir() {
        return Err(CliError::runtime(format!(
            "snapshot source {} is missing or a symlink; refusing to merge",
            record.source.display()
        )));
    }
    let canon = record
        .source
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve {}", record.source.display()), e))?;
    if canon.parent().is_none() {
        return Err(CliError::runtime(
            "snapshot source is the filesystem root; refusing to merge into it (record in worktrees.toml may have been edited)",
        ));
    }
    if let Ok(home_canon) = home.canonicalize() {
        if canon == home_canon {
            return Err(CliError::runtime(
                "snapshot source is LOCUS_HOME itself; refusing to merge into it (record in worktrees.toml may have been edited)",
            ));
        }
    }
    refuse_nested(&canon, &record.path)?;
    Ok(canon)
}

fn save_records(home: &Path, records: &[Record]) -> CliResult<()> {
    let mut out = String::from("# LOCUS worktree/snapshot isolation metadata (CORE-X1)\n");
    for r in records {
        out.push_str("\n[[worktrees]]\n");
        for (key, value) in [
            ("task", r.task.as_str()),
            ("source", &r.source.to_string_lossy()),
            ("path", &r.path.to_string_lossy()),
            ("branch", r.branch.as_str()),
            ("kind", r.kind.as_str()),
            ("base", r.base.as_str()),
            ("subdir", r.subdir.as_str()),
            ("created_at", r.created_at.as_str()),
        ] {
            out.push_str(&format!("{key} = {}\n", toml_quote(value)));
        }
    }
    atomic_write(&metadata_path(home), &out)
}

fn find_record<'a>(records: &'a [Record], task: &str) -> CliResult<&'a Record> {
    records.iter().find(|r| r.task == task).ok_or_else(|| {
        CliError::runtime(format!(
            "no isolation for task {task} (see `locus worktree list`; create with `locus worktree create --task {task} --cwd DIR`)"
        ))
    })
}

// ------------------------------------------------------------ crash journal
//
// Operasi multi-langkah (create/merge/remove) yang crash di tengah
// meninggalkan metadata/file tidak konsisten: worktree tanpa
// record, merge selesai tapi base basi, snapshot terhapus separuh
// tapi record masih ada. Journal write-ahead di
// `<home>/worktrees.journal.toml` mencatat op+phase+path SEBELUM
// langkah destruktif pertama, diperbarui di phase berikutnya, dan
// dihapus saat operasi selesai. Perintah worktree berikutnya
// (termasuk list/status, dan ensure_isolation dari launch)
// memulihkan dulu di bawah home lock; plan_isolation yang
// read-only menolak selama journal ada.
//
// Keputusan per op (idempoten, aman diulang):
// - create: roll BACK bila record belum tersimpan (hapus
//   worktree/snapshot+manifest+branch yang dibuat create ini;
//   branch yang sudah bergerak dari base ditolak, bukan dihapus),
//   roll FORWARD (cukup hapus journal) bila record sudah ada dan
//   cocok dengan journal.
// - merge git: MERGE_HEAD sisa di-abort; merge belum terjadi =
//   journal dibuang; merge sudah terjadi tapi record basi =
//   roll forward base=result/HEAD.
// - merge snapshot: roll FORWARD hanya file di journal (copy
//   dengan hash+mode yang disetujui, delete), masing-masing
//   dicek ulang terhadap manifest asli; berubah di kedua sisi
//   atau snapshot berubah sejak crash = tolak presisi, journal
//   dipertahankan. Manifest ditambal hanya untuk file journal,
//   bukan dibangun ulang dari snapshot sekarang (kerja baru
//   setelah crash tidak boleh terserap sebagai "sudah merge").
// - remove: roll FORWARD menyelesaikan penghapusan yang sudah
//   disetujui (termasuk --force yang tercatat); pemeriksaan
//   dirty/unmerged tidak diulang karena penghancuran mungkin
//   sudah separuh jalan, tapi branch tetap hanya dihapus -d
//   kecuali force+owner terverifikasi, dan symlink ditolak.
// Journal korup/tidak dikenal atau state yang tidak bisa
// diverifikasi: tolak presisi, journal dipertahankan, semua
// operasi worktree ditolak sampai user membereskan state dan
// menjalankan perintah worktree lagi (recovery dicoba ulang).
// Satu journal = satu op; home lock menserialkan penulisnya.

#[derive(Debug, Clone, PartialEq)]
struct Journal {
    op: String,    // "create" | "merge" | "remove"
    phase: String, // per op, lihat validasi load_journal
    task: String,
    kind: String, // "git" | "snapshot"
    source: PathBuf,
    path: PathBuf,
    branch: String,
    base: String,
    subdir: String,
    created_at: String,
    /// remove: --force yang disetujui user saat operasi dimulai.
    force: bool,
    /// merge git: HEAD source sebelum merge.
    source_head: String,
    /// merge git phase "merged": commit hasil merge.
    result: String,
    /// merge snapshot: "copy <sha256> <mode|-1> <rel>" /
    /// "delete <rel>" yang disetujui untuk diterapkan.
    files: Vec<String>,
}

impl Journal {
    fn from_record(op: &str, phase: &str, record: &Record) -> Journal {
        Journal {
            op: op.to_string(),
            phase: phase.to_string(),
            task: record.task.clone(),
            kind: record.kind.clone(),
            source: record.source.clone(),
            path: record.path.clone(),
            branch: record.branch.clone(),
            base: record.base.clone(),
            subdir: record.subdir.clone(),
            created_at: record.created_at.clone(),
            force: false,
            source_head: String::new(),
            result: String::new(),
            files: Vec::new(),
        }
    }
    fn record(&self) -> Record {
        Record {
            task: self.task.clone(),
            source: self.source.clone(),
            path: self.path.clone(),
            branch: self.branch.clone(),
            kind: self.kind.clone(),
            base: self.base.clone(),
            subdir: self.subdir.clone(),
            created_at: self.created_at.clone(),
        }
    }
    /// Record yang ada wajib persis yang dicatat journal; kalau
    /// tidak, state sudah diubah pihak lain dan recovery menolak.
    fn matches(&self, record: &Record) -> bool {
        record.task == self.task
            && record.kind == self.kind
            && record.source == self.source
            && record.path == self.path
            && record.branch == self.branch
            && record.subdir == self.subdir
    }
}

fn journal_path(home: &Path) -> PathBuf {
    home.join("worktrees.journal.toml")
}

fn write_journal(home: &Path, journal: &Journal) -> CliResult<()> {
    let mut out = String::from(
        "# LOCUS worktree crash journal — operasi belum selesai; perintah\n\
         # worktree berikutnya memulihkannya. Jangan edit tangan.\nversion = 1\n",
    );
    for (key, value) in [
        ("op", journal.op.as_str()),
        ("phase", journal.phase.as_str()),
        ("task", journal.task.as_str()),
        ("kind", journal.kind.as_str()),
        ("source", &journal.source.to_string_lossy()),
        ("path", &journal.path.to_string_lossy()),
        ("branch", journal.branch.as_str()),
        ("base", journal.base.as_str()),
        ("subdir", journal.subdir.as_str()),
        ("created_at", journal.created_at.as_str()),
        ("source_head", journal.source_head.as_str()),
        ("result", journal.result.as_str()),
    ] {
        out.push_str(&format!("{key} = {}\n", toml_quote(value)));
    }
    out.push_str(&format!("force = {}\n", journal.force));
    if !journal.files.is_empty() {
        let items: Vec<String> = journal.files.iter().map(|f| toml_quote(f)).collect();
        out.push_str(&format!("files = [{}]\n", items.join(", ")));
    }
    atomic_write(&journal_path(home), &out)?;
    sync_dir(home);
    Ok(())
}

/// Fsync direktori (unix, best-effort): atomic_write menyinkronkan
/// file journal, tapi rename-nya sendiri baru tahan power-loss
/// setelah direktori home disinkronkan.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(f) = std::fs::File::open(dir) {
            let _ = f.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}

/// Mulai journal sebelum langkah destruktif. Journal yang sudah
/// ada berarti operasi lain belum pulih: tolak, jangan timpa.
fn begin_journal(home: &Path, journal: &Journal) -> CliResult<()> {
    if journal_path(home).exists() {
        return Err(CliError::runtime(format!(
            "worktree journal {} already exists (an earlier operation did not finish); run `locus worktree list` to recover it before starting another operation",
            journal_path(home).display()
        )));
    }
    write_journal(home, journal)
}

/// Perbarui phase (best-effort: recovery menangani phase lama
/// maupun baru, jadi kegagalan tulis di sini tidak membatalkan
/// operasi yang sudah terlanjur jalan).
fn update_journal(home: &Path, journal: &mut Journal, phase: &str) {
    journal.phase = phase.to_string();
    if let Err(e) = write_journal(home, journal) {
        eprintln!(
            "locus: warning: could not update worktree journal phase: {}",
            e.message
        );
    }
}

/// Hapus journal setelah operasi selesai. Gagal hapus bukan gagal
/// operasi: recovery berikutnya akan roll-forward dan menghapusnya.
fn clear_journal(home: &Path) {
    match std::fs::remove_file(journal_path(home)) {
        Ok(()) => sync_dir(home),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                "locus: warning: could not remove worktree journal {}: {e}; the next worktree command will recover and clear it",
                journal_path(home).display()
            );
            }
        }
    }
}

fn load_journal(home: &Path) -> CliResult<Option<Journal>> {
    let path = journal_path(home);
    if !path.exists() {
        return Ok(None);
    }
    let corrupt = |why: String| {
        CliError::runtime(format!(
            "{}: corrupt: {why} — journal left untouched; worktree operations are refused until it is reconciled (fix the state, then re-run a worktree command, or remove the journal manually only if you have reconciled the state yourself)",
            path.display()
        ))
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let root = crate::parse_toml(&text).map_err(|e| corrupt(e.to_string()))?;
    match root.get("version") {
        Some(TomlValue::Integer(1)) => {}
        _ => return Err(corrupt("unknown journal version".to_string())),
    }
    let req = |key: &str| -> CliResult<String> {
        table_str(&root, key, &path, "journal")?
            .ok_or_else(|| corrupt(format!("journal missing {key:?}")))
    };
    let opt = |key: &str| -> CliResult<String> {
        Ok(table_str(&root, key, &path, "journal")?.unwrap_or_default())
    };
    let op = req("op")?;
    let phase = req("phase")?;
    let phase_ok = match op.as_str() {
        "create" => matches!(phase.as_str(), "prepared" | "recorded"),
        "merge" => matches!(phase.as_str(), "prepared" | "merged" | "applied"),
        "remove" => matches!(phase.as_str(), "prepared" | "artifacts-removed"),
        _ => return Err(corrupt(format!("unknown journal op {op:?}"))),
    };
    if !phase_ok {
        return Err(corrupt(format!(
            "unknown journal phase {phase:?} for op {op:?}"
        )));
    }
    let kind = req("kind")?;
    if kind != "git" && kind != "snapshot" {
        return Err(corrupt(format!("journal kind {kind:?} (git|snapshot)")));
    }
    let task = validate_task_id(&req("task")?)
        .map_err(|_| corrupt("invalid task id in journal".to_string()))?;
    let force = match root.get("force") {
        None => false,
        Some(TomlValue::Bool(b)) => *b,
        Some(_) => return Err(corrupt("journal force must be a boolean".to_string())),
    };
    let files = match root.get("files") {
        None => Vec::new(),
        Some(TomlValue::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    TomlValue::String(s) => out.push(s.clone()),
                    _ => return Err(corrupt("journal files must be strings".to_string())),
                }
            }
            out
        }
        Some(_) => return Err(corrupt("journal files must be an array".to_string())),
    };
    let journal = Journal {
        op,
        phase,
        task,
        kind,
        source: PathBuf::from(req("source")?),
        path: PathBuf::from(req("path")?),
        branch: req("branch")?,
        base: req("base")?,
        subdir: req("subdir")?,
        created_at: req("created_at")?,
        force,
        source_head: opt("source_head")?,
        result: opt("result")?,
        files,
    };
    // Journal adalah data, bukan otoritas (sama seperti record):
    // path/branch wajib persis yang dibuat create, supaya journal
    // hasil edit tangan tidak mengarahkan penghapusan ke mana-mana.
    validate_record(home, &journal.record()).map_err(corrupt)?;
    Ok(Some(journal))
}

/// Pulihkan journal bila ada. Pemanggil memegang home lock.
/// Sukses: journal dihapus dan pemulihan dilaporkan. Gagal:
/// journal dipertahankan dan error menjelaskan penolakannya.
fn recover_journal(home: &Path) -> CliResult<()> {
    let Some(journal) = load_journal(home)? else {
        return Ok(());
    };
    let outcome = match journal.op.as_str() {
        "create" => recover_create(home, &journal),
        "merge" => recover_merge(home, &journal),
        "remove" => recover_remove(home, &journal),
        _ => unreachable!("load_journal validates op"),
    };
    match outcome {
        Ok(msg) => {
            clear_journal(home);
            println!("worktree journal recovered: {msg}");
            Ok(())
        }
        Err(e) => Err(CliError::runtime(format!(
            "worktree journal recovery failed for {} task {} (phase {}): {}; journal kept at {} and worktree operations are refused until this is resolved — fix the state above, then re-run any `locus worktree` command to retry recovery",
            journal.op,
            journal.task,
            journal.phase,
            e.message,
            journal_path(home).display()
        ))),
    }
}

/// Recovery sebelum perintah worktree: hanya mengambil lock bila
/// journal benar-benar ada, supaya list/status biasa tetap
/// read-only tanpa lock.
fn recover_before_command(home: &Path) -> CliResult<()> {
    if journal_path(home).exists() {
        let _lock = acquire_home_lock(home)?;
        recover_journal(home)?;
    }
    Ok(())
}

fn recover_create(home: &Path, journal: &Journal) -> CliResult<String> {
    let records = load_records(home)?;
    if let Some(record) = records.iter().find(|r| r.task == journal.task) {
        // Crash setelah record tersimpan: roll forward.
        if journal.matches(record) && record.base == journal.base {
            return Ok(format!(
                "create task {} was already recorded at {}; journal cleared",
                journal.task,
                record.path.display()
            ));
        }
        return Err(CliError::runtime(format!(
            "record for task {} at {} does not match the create journal; refusing to guess which is right",
            journal.task,
            record.path.display()
        )));
    }
    // Record belum tersimpan: roll back artefak create ini.
    if is_symlink(&journal.path) {
        return Err(CliError::runtime(format!(
            "isolation path {} is a symlink; refusing to remove through it (remove the symlink manually, then retry)",
            journal.path.display()
        )));
    }
    if journal.kind == "git" {
        if journal.path.exists() {
            if !journal.source.is_dir() {
                return Err(CliError::runtime(format!(
                    "source repo {} is gone but worktree {} remains; refusing to delete it without verifying ownership",
                    journal.source.display(),
                    journal.path.display()
                )));
            }
            validate_git_source(&journal.record())?;
            let dirty = git(&journal.path, &["status", "--porcelain"])?;
            if dirty.status.success()
                && !String::from_utf8_lossy(&dirty.stdout).trim().is_empty()
            {
                return Err(CliError::runtime(format!(
                    "orphan worktree {} has uncommitted changes added after the crashed create; refusing to roll back over them — commit/stash or remove manually, then retry",
                    journal.path.display()
                )));
            }
            let out = git(
                &journal.source,
                &[
                    "worktree",
                    "remove",
                    "--force",
                    &journal.path.to_string_lossy(),
                ],
            )?;
            if !out.status.success() {
                return Err(CliError::runtime(format!(
                    "git worktree remove {} failed: {}",
                    journal.path.display(),
                    clean(String::from_utf8_lossy(&out.stderr).trim())
                )));
            }
        }
        if journal.source.is_dir() {
            let _ = git(&journal.source, &["worktree", "prune"]);
            let branch_exists = git(
                &journal.source,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{}", journal.branch),
                ],
            )?
            .status
            .success();
            if branch_exists {
                let tip = git_ok(
                    &journal.source,
                    &["rev-parse", &journal.branch],
                    "journal branch tip",
                )?;
                if tip != journal.base {
                    return Err(CliError::runtime(format!(
                        "branch {} has moved from the create base {} to {}; refusing to delete work that may not be from the crashed create (merge or delete it manually, then retry)",
                        journal.branch,
                        &journal.base[..journal.base.len().min(12)],
                        &tip[..tip.len().min(12)]
                    )));
                }
                let out = git(&journal.source, &["branch", "-D", &journal.branch])?;
                if !out.status.success() {
                    return Err(CliError::runtime(format!(
                        "deleting branch {} failed: {}",
                        journal.branch,
                        clean(String::from_utf8_lossy(&out.stderr).trim())
                    )));
                }
            }
        }
    } else {
        if journal.path.exists() {
            std::fs::remove_dir_all(&journal.path)
                .map_err(|e| io_err(&format!("remove {}", journal.path.display()), e))?;
        }
        let _ = std::fs::remove_file(manifest_path(home, &journal.task));
    }
    Ok(format!(
        "create task {} rolled back ({} removed, no record was saved); re-run create to retry",
        journal.task,
        journal.path.display()
    ))
}

fn recover_merge(home: &Path, journal: &Journal) -> CliResult<String> {
    let records = load_records(home)?;
    let record = records
        .iter()
        .find(|r| r.task == journal.task)
        .ok_or_else(|| {
            CliError::runtime(format!(
                "no record for task {} but a merge journal exists; refusing to guess",
                journal.task
            ))
        })?;
    if !journal.matches(record) {
        return Err(CliError::runtime(format!(
            "record for task {} does not match the merge journal; refusing to guess which is right",
            journal.task
        )));
    }
    if journal.kind == "snapshot" {
        return recover_merge_snapshot(home, journal, record);
    }
    // Merge git.
    if journal.phase == "merged" && !journal.result.is_empty() {
        if journal.result.len() < 7
            || journal.result.len() > 64
            || !journal.result.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(CliError::runtime(format!(
                "merge journal result {:?} is not a commit hash; refusing to write it into record base",
                journal.result
            )));
        }
        let mut records = records;
        if let Some(r) = records.iter_mut().find(|r| r.task == journal.task) {
            r.base = journal.result.clone();
        }
        save_records(home, &records)?;
        return Ok(format!(
            "merge task {} was already applied ({}); record base updated",
            journal.task,
            &journal.result[..journal.result.len().min(12)]
        ));
    }
    if !journal.source.is_dir() {
        return Err(CliError::runtime(format!(
            "source repo {} is gone; cannot tell whether the merge happened",
            journal.source.display()
        )));
    }
    let merge_head = git(
        &journal.source,
        &["rev-parse", "-q", "--verify", "MERGE_HEAD"],
    )?;
    if merge_head.status.success() {
        let merge_head = String::from_utf8_lossy(&merge_head.stdout).trim().to_string();
        let branch_tip = git_ok(
            &journal.source,
            &["rev-parse", &journal.branch],
            "journal branch tip",
        )
        .unwrap_or_default();
        if merge_head != branch_tip {
            return Err(CliError::runtime(format!(
                "source {} has an in-progress merge of {} that is not journal branch {} ({}); refusing to abort someone else's merge — resolve it manually, then retry",
                journal.source.display(),
                &merge_head[..merge_head.len().min(12)],
                journal.branch,
                &branch_tip[..branch_tip.len().min(12)]
            )));
        }
        let out = git(&journal.source, &["merge", "--abort"])?;
        if !out.status.success() {
            return Err(CliError::runtime(format!(
                "git merge --abort in {} failed: {} (resolve the in-progress merge manually, then retry)",
                journal.source.display(),
                clean(String::from_utf8_lossy(&out.stderr).trim())
            )));
        }
        return Ok(format!(
            "merge task {} was interrupted mid-merge and aborted; source restored, re-run merge to retry",
            journal.task
        ));
    }
    let head = git_ok(&journal.source, &["rev-parse", "HEAD"], "source HEAD")?;
    let already = git(
        &journal.source,
        &["merge-base", "--is-ancestor", &journal.branch, "HEAD"],
    )?
    .status
    .success();
    if already && head != journal.source_head {
        // Merge commit sudah ada, record basi: roll forward.
        let mut records = records;
        if let Some(r) = records.iter_mut().find(|r| r.task == journal.task) {
            r.base = head.clone();
        }
        save_records(home, &records)?;
        return Ok(format!(
            "merge task {} was already applied ({}); record base updated",
            journal.task,
            &head[..head.len().min(12)]
        ));
    }
    Ok(format!(
        "merge task {} had not been applied; journal cleared, re-run merge to retry",
        journal.task
    ))
}

fn recover_merge_snapshot(home: &Path, journal: &Journal, record: &Record) -> CliResult<String> {
    if !record.path.is_dir() || !record.source.is_dir() {
        return Err(CliError::runtime(format!(
            "snapshot {} or source {} is gone; cannot finish the interrupted merge",
            record.path.display(),
            record.source.display()
        )));
    }
    if is_symlink(&record.path) || is_symlink(&record.source) {
        return Err(CliError::runtime(
            "snapshot or source is a symlink; refusing to merge through it",
        ));
    }
    validate_snapshot_source(home, record)?;
    let orig = load_manifest(home, &record.task)?;
    // Klasifikasi ulang hanya file journal SEBELUM menulis apa pun.
    let mut copies: Vec<(String, String, Option<u32>)> = Vec::new(); // rel, hash, mode
    let mut deletes: Vec<String> = Vec::new();
    for entry in &journal.files {
        if let Some(rest) = entry.strip_prefix("copy ") {
            let mut parts = rest.splitn(3, ' ');
            let (hash, mode_raw, rel) = match (parts.next(), parts.next(), parts.next()) {
                (Some(h), Some(m), Some(r)) => (h.to_string(), m.to_string(), r.to_string()),
                _ => {
                    return Err(CliError::runtime(format!(
                        "malformed journal copy entry {entry:?}"
                    )))
                }
            };
            if !manifest_rel_ok(&rel)
                || hash.len() != 64
                || !hash.chars().all(|c| c.is_ascii_hexdigit())
            {
                return Err(CliError::runtime(format!(
                    "malformed journal copy entry {entry:?}"
                )));
            }
            let mode: Option<u32> = match mode_raw.parse::<i64>() {
                Ok(-1) => None,
                Ok(m) if (0..=0o7777).contains(&m) => Some(m as u32),
                _ => {
                    return Err(CliError::runtime(format!(
                        "malformed journal copy entry {entry:?}"
                    )))
                }
            };
            if symlinked_parent(&record.source, &rel).is_some()
                || symlinked_parent(&record.path, &rel).is_some()
                || is_symlink(&record.path.join(&rel))
            {
                return Err(CliError::runtime(format!(
                    "{rel}: symlink in the way; refusing to finish the interrupted merge through it"
                )));
            }
            let snap_path = record.path.join(&rel);
            if !snap_path.is_file() || hash_file(&snap_path)? != hash {
                return Err(CliError::runtime(format!(
                    "{rel}: snapshot content changed since the interrupted merge was approved; refusing to copy unapproved content (reconcile manually, then retry)"
                )));
            }
            let source_path = record.source.join(&rel);
            let source_hash = match std::fs::symlink_metadata(&source_path) {
                Err(_) => None,
                Ok(m) if m.file_type().is_symlink() || !m.is_file() => {
                    return Err(CliError::runtime(format!(
                        "{rel}: source path is a symlink/non-file; refusing"
                    )))
                }
                Ok(_) => Some(hash_file(&source_path)?),
            };
            let orig_file = orig.files.get(&rel);
            if source_hash.as_deref() == Some(hash.as_str()) {
                // Isi sudah ter-copy; mode saja mungkin tertinggal.
                let source_mode = file_mode(&source_path);
                if mode.is_some() && source_mode != mode {
                    if orig_file.and_then(|o| o.mode) == source_mode {
                        copies.push((rel, hash, mode));
                    } else {
                        return Err(CliError::runtime(format!(
                            "{rel}: mode changed on both sides since the interrupted merge; refusing"
                        )));
                    }
                }
            } else if source_hash.as_deref() == orig_file.map(|o| o.hash.as_str()) {
                copies.push((rel, hash, mode));
            } else {
                return Err(CliError::runtime(format!(
                    "{rel}: changed in both source and snapshot since the interrupted merge; refusing to overwrite (reconcile manually, then retry)"
                )));
            }
        } else if let Some(rel) = entry.strip_prefix("delete ") {
            let rel = rel.to_string();
            if !manifest_rel_ok(&rel) {
                return Err(CliError::runtime(format!(
                    "malformed journal delete entry {entry:?}"
                )));
            }
            if symlinked_parent(&record.source, &rel).is_some() {
                return Err(CliError::runtime(format!(
                    "{rel}: source parent is a symlink; refusing to delete through it"
                )));
            }
            if record.path.join(&rel).exists() || is_symlink(&record.path.join(&rel)) {
                return Err(CliError::runtime(format!(
                    "{rel}: reappeared in the snapshot since the interrupted merge was approved; refusing to delete (reconcile manually, then retry)"
                )));
            }
            let source_path = record.source.join(&rel);
            match std::fs::symlink_metadata(&source_path) {
                Err(_) => {} // sudah terhapus
                Ok(m) if m.file_type().is_symlink() || !m.is_file() => {
                    return Err(CliError::runtime(format!(
                        "{rel}: source path is a symlink/non-file; refusing to delete it"
                    )))
                }
                Ok(_) => {
                    let orig_hash = orig.files.get(&rel).map(|o| o.hash.as_str());
                    if Some(hash_file(&source_path)?.as_str()) == orig_hash {
                        deletes.push(rel);
                    } else {
                        return Err(CliError::runtime(format!(
                            "{rel}: source changed since the interrupted merge; refusing to delete (reconcile manually, then retry)"
                        )));
                    }
                }
            }
        } else {
            return Err(CliError::runtime(format!(
                "malformed journal file entry {entry:?}"
            )));
        }
    }
    // Terapkan sisa yang belum jalan (idempoten).
    let source_canon = record
        .source
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve {}", record.source.display()), e))?;
    let snapshot_canon = record
        .path
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve {}", record.path.display()), e))?;
    for (rel, _, _) in &copies {
        let (parent_rel, file_name) = match rel.rsplit_once('/') {
            Some((p, f)) => (p, f),
            None => ("", rel.as_str()),
        };
        ensure_real_parent(&record.path, &snapshot_canon, parent_rel)?;
        let dest_dir = ensure_real_parent(&record.source, &source_canon, parent_rel)?;
        if is_symlink(&dest_dir.join(file_name)) {
            return Err(CliError::runtime(format!(
                "{rel}: source path became a symlink; refusing"
            )));
        }
        copy_via_temp_rename(&record.path.join(rel), &dest_dir, file_name)?;
    }
    for rel in &deletes {
        let (parent_rel, file_name) = match rel.rsplit_once('/') {
            Some((p, f)) => (p, f),
            None => ("", rel.as_str()),
        };
        let dest_dir = ensure_real_parent(&record.source, &source_canon, parent_rel)?;
        let to = dest_dir.join(file_name);
        if is_symlink(&to) {
            return Err(CliError::runtime(format!(
                "{rel}: source path became a symlink; refusing to delete it"
            )));
        }
        std::fs::remove_file(&to).map_err(|e| io_err(&format!("delete {}", to.display()), e))?;
    }
    // Tambal manifest hanya untuk file journal; entri lain tetap
    // asli, supaya kerja snapshot setelah crash tetap terlihat
    // sebagai belum ter-merge.
    let mut entries: BTreeMap<String, ManifestEntry> = orig
        .files
        .iter()
        .map(|(rel, o)| (rel.clone(), (rel.clone(), o.hash.clone(), o.size, o.mode)))
        .collect();
    for entry in &journal.files {
        if let Some(rest) = entry.strip_prefix("copy ") {
            let mut parts = rest.splitn(3, ' ');
            if let (Some(hash), Some(mode_raw), Some(rel)) =
                (parts.next(), parts.next(), parts.next())
            {
                let size = std::fs::metadata(record.path.join(rel))
                    .map(|m| m.len())
                    .unwrap_or(0);
                let mode = mode_raw.parse::<i64>().ok().and_then(|m| {
                    if m < 0 {
                        None
                    } else {
                        Some(m as u32)
                    }
                });
                entries.insert(
                    rel.to_string(),
                    (rel.to_string(), hash.to_string(), size, mode),
                );
            }
        } else if let Some(rel) = entry.strip_prefix("delete ") {
            entries.remove(rel);
        }
    }
    let walk = walk_snapshot(&record.path, SNAPSHOT_WALK_MAX_FILES)?;
    let manifest: Vec<ManifestEntry> = entries.into_values().collect();
    save_manifest(home, &record.task, &manifest, &walk.dirs)?;
    Ok(format!(
        "merge task {} snapshot finished ({} file(s) in journal applied/verified, manifest updated)",
        journal.task,
        journal.files.len()
    ))
}

fn recover_remove(home: &Path, journal: &Journal) -> CliResult<String> {
    let records = load_records(home)?;
    if let Some(record) = records.iter().find(|r| r.task == journal.task) {
        if !journal.matches(record) {
            return Err(CliError::runtime(format!(
                "record for task {} does not match the remove journal; refusing to guess which is right",
                journal.task
            )));
        }
    }
    if is_symlink(&journal.path) {
        return Err(CliError::runtime(format!(
            "isolation path {} is a symlink; refusing to remove through it (remove the symlink manually, then retry)",
            journal.path.display()
        )));
    }
    // Selesaikan penghapusan yang sudah disetujui; pemeriksaan
    // dirty/unmerged tidak diulang (penghancuran mungkin separuh).
    if journal.kind == "git" {
        let path_missing = !journal.path.is_dir();
        let source_ok = journal.source.is_dir()
            && git(&journal.source, &["rev-parse", "--git-dir"])
                .map(|o| o.status.success())
                .unwrap_or(false);
        if source_ok {
            let verified_owner = if path_missing {
                git_ok(
                    &journal.source,
                    &["worktree", "list", "--porcelain"],
                    "git worktree list",
                )
                .map(|out| {
                    out.lines().any(|l| {
                        l.strip_prefix("worktree ") == Some(journal.path.to_string_lossy().as_ref())
                    })
                })
                .unwrap_or(false)
            } else {
                validate_git_source(&journal.record())?;
                true
            };
            if path_missing {
                let _ = git(&journal.source, &["worktree", "prune"]);
            } else {
                let mut args = vec!["worktree", "remove"];
                if journal.force {
                    args.push("--force");
                }
                let path_s = journal.path.to_string_lossy().into_owned();
                args.push(&path_s);
                let out = git(&journal.source, &args)?;
                if !out.status.success() {
                    return Err(CliError::runtime(format!(
                        "git worktree remove {} failed: {} (if it became dirty after the interrupted remove, commit/move that work or remove it manually, then retry)",
                        journal.path.display(),
                        clean(String::from_utf8_lossy(&out.stderr).trim())
                    )));
                }
            }
            let branch_exists = git(
                &journal.source,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{}", journal.branch),
                ],
            )?
            .status
            .success();
            if branch_exists {
                let flag = if journal.force && verified_owner {
                    "-D"
                } else {
                    "-d"
                };
                let out = git(&journal.source, &["branch", flag, &journal.branch])?;
                if !out.status.success() {
                    return Err(CliError::runtime(format!(
                        "deleting branch {} failed: {} (branch may have become unmerged since the interrupted remove; merge it or delete it manually, then retry)",
                        journal.branch,
                        clean(String::from_utf8_lossy(&out.stderr).trim())
                    )));
                }
            }
        } else if journal.force {
            if !path_missing {
                std::fs::remove_dir_all(&journal.path)
                    .map_err(|e| io_err(&format!("remove {}", journal.path.display()), e))?;
            }
        } else {
            return Err(CliError::runtime(format!(
                "source repo {} is unavailable; cannot finish the interrupted remove without it (restore it, then retry)",
                journal.source.display()
            )));
        }
    } else {
        if journal.path.is_dir() {
            std::fs::remove_dir_all(&journal.path)
                .map_err(|e| io_err(&format!("remove {}", journal.path.display()), e))?;
        }
        let _ = std::fs::remove_file(manifest_path(home, &journal.task));
    }
    let mut records = load_records(home)?;
    records.retain(|r| r.task != journal.task);
    save_records(home, &records)?;
    Ok(format!(
        "remove task {} finished ({} and its record are gone)",
        journal.task,
        journal.path.display()
    ))
}

// ------------------------------------------------------------ snapshot

/// SHA-256 kecil mandiri (zero dependency) untuk manifest snapshot,
/// incremental supaya file besar di-hash streaming per chunk, bukan
/// dibaca utuh ke RAM (QA3 P3).
struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Sha256 {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(h: &mut [u32; 8], chunk: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.h, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let (block, rest) = data.split_at(64);
            Self::compress(&mut self.h, block.try_into().expect("64-byte block"));
            data = rest;
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        // Panjang ditulis manual agar tidak ikut terhitung total_len.
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.h, &block);
        self.h.iter().map(|v| format!("{v:08x}")).collect()
    }
}

#[cfg(test)]
fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize_hex()
}

fn hash_file(path: &Path) -> CliResult<String> {
    use std::io::Read;
    let mut file =
        std::fs::File::open(path).map_err(|e| io_err(&format!("read {}", path.display()), e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| io_err(&format!("read {}", path.display()), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

struct Walk {
    /// (rel path dengan '/', ukuran) file reguler, terurut.
    files: Vec<(String, u64)>,
    dirs: Vec<String>,
    skipped_symlinks: usize,
    skipped_other: usize,
    /// File di dalam direktori terkecuali (.git/target/node_modules):
    /// tidak disalin/di-merge, tapi kerja worker di sana tidak boleh
    /// hilang senyap saat remove (QA3 P2-7). Penghitungan dibatasi
    /// EXCLUDED_COUNT_MAX entri kunjungan; `excluded_capped` berarti
    /// angka sebenarnya bisa lebih besar.
    excluded_files: usize,
    excluded_capped: bool,
}

const EXCLUDED_COUNT_MAX: usize = 10_000;

/// Hitung file di bawah direktori terkecuali tanpa mengikuti symlink,
/// berhenti setelah EXCLUDED_COUNT_MAX entri dikunjungi.
fn count_excluded(root: &Path, walk: &mut Walk) {
    let mut stack = vec![root.to_path_buf()];
    let mut visited = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > EXCLUDED_COUNT_MAX {
                walk.excluded_capped = true;
                return;
            }
            match entry.file_type() {
                Ok(ft) if ft.is_dir() => stack.push(entry.path()),
                Ok(_) => walk.excluded_files += 1,
                Err(_) => {}
            }
        }
    }
}

fn walk_snapshot(root: &Path, max_files: usize) -> CliResult<Walk> {
    let mut walk = Walk {
        files: Vec::new(),
        dirs: Vec::new(),
        skipped_symlinks: 0,
        skipped_other: 0,
        excluded_files: 0,
        excluded_capped: false,
    };
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .map_err(|e| io_err(&format!("read dir {}", dir.display()), e))?
            .collect::<Result<_, _>>()
            .map_err(|e| io_err(&format!("read dir {}", dir.display()), e))?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_name().to_str().is_none() {
                return Err(CliError::runtime(format!(
                    "snapshot: non-UTF8 filename under {} — refusing (rename it first)",
                    dir.display()
                )));
            }
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let ft = entry
                .file_type()
                .map_err(|e| io_err(&format!("stat {}", entry.path().display()), e))?;
            if ft.is_symlink() {
                walk.skipped_symlinks += 1;
            } else if ft.is_dir() {
                if SNAPSHOT_EXCLUDED.contains(&name.as_str()) {
                    count_excluded(&entry.path(), &mut walk);
                    continue;
                }
                walk.dirs.push(child_rel.clone());
                stack.push((entry.path(), child_rel));
            } else if ft.is_file() {
                let size = entry
                    .metadata()
                    .map_err(|e| io_err(&format!("stat {}", entry.path().display()), e))?
                    .len();
                walk.files.push((child_rel, size));
                if walk.files.len() > max_files {
                    return Err(CliError::runtime(format!(
                        "snapshot: more than {max_files} files under {} (excluding {}) — refusing",
                        root.display(),
                        SNAPSHOT_EXCLUDED.join(", ")
                    )));
                }
            } else {
                walk.skipped_other += 1;
            }
        }
    }
    walk.files.sort();
    walk.dirs.sort();
    Ok(walk)
}

fn manifest_path(home: &Path, task: &str) -> PathBuf {
    home.join("snapshots").join(format!("{task}.orig.toml"))
}

/// Mode permission file (unix, 0o7777); None di platform lain.
fn file_mode(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

struct OrigFile {
    hash: String,
    /// Ukuran asli (0 pada manifest lama tanpa field size); hanya
    /// untuk menulis ulang manifest saat recovery merge snapshot.
    size: u64,
    /// None pada manifest format lama (sebelum QA3 P2-7): perubahan
    /// mode saja tidak terdeteksi untuk snapshot lama — residual
    /// terdokumentasi, manifest baru selalu menulis mode.
    mode: Option<u32>,
}

struct Manifest {
    files: BTreeMap<String, OrigFile>,
    /// Direktori asli; None pada manifest lama (direktori kosong baru
    /// tidak terdeteksi untuk snapshot lama).
    dirs: Option<Vec<String>>,
}

/// (rel path, sha256, ukuran, mode) satu entri manifest.
type ManifestEntry = (String, String, u64, Option<u32>);

fn save_manifest(
    home: &Path,
    task: &str,
    files: &[ManifestEntry],
    dirs: &[String],
) -> CliResult<()> {
    let mut out = String::from(
        "# LOCUS snapshot originals (path + sha256 + size + mode + dirs)\nversion = 2\n",
    );
    for (rel, hash, size, mode) in files {
        out.push_str("\n[[files]]\n");
        out.push_str(&format!("path = {}\n", toml_quote(rel)));
        out.push_str(&format!("sha256 = {}\n", toml_quote(hash)));
        out.push_str(&format!("size = {size}\n"));
        if let Some(mode) = mode {
            out.push_str(&format!("mode = {mode}\n"));
        }
    }
    for dir in dirs {
        out.push_str("\n[[dirs]]\n");
        out.push_str(&format!("path = {}\n", toml_quote(dir)));
    }
    atomic_write(&manifest_path(home, task), &out)
}

fn manifest_rel_ok(rel: &str) -> bool {
    !rel.starts_with('/')
        && !rel.split('/').any(|c| c == ".." || c.is_empty())
        && !rel.contains('\\')
}

fn load_manifest(home: &Path, task: &str) -> CliResult<Manifest> {
    let path = manifest_path(home, task);
    let text = std::fs::read_to_string(&path).map_err(|e| {
        io_err(
            &format!(
                "read snapshot manifest {} (snapshot merge/status needs it)",
                path.display()
            ),
            e,
        )
    })?;
    let root = crate::parse_toml(&text)
        .map_err(|e| CliError::runtime(format!("{}: {e}", path.display())))?;
    let corrupt = |why: String| CliError::runtime(format!("{}: corrupt: {why}", path.display()));
    let mut files = BTreeMap::new();
    if let Some(tables) = root_tables(&root, "files", &path)? {
        for t in tables {
            let rel = table_str(t, "path", &path, "file")?
                .ok_or_else(|| corrupt("file entry missing path".to_string()))?;
            let hash = table_str(t, "sha256", &path, "file")?
                .ok_or_else(|| corrupt("file entry missing sha256".to_string()))?;
            // Manifest adalah data: path traversal di dalamnya tidak
            // boleh mengarahkan merge keluar source/snapshot.
            if !manifest_rel_ok(&rel) {
                return Err(corrupt(format!(
                    "unsafe path {rel:?} in manifest — refusing"
                )));
            }
            let mode = match t.get("mode") {
                None => None,
                Some(TomlValue::Integer(i)) if (0..=0o7777).contains(i) => Some(*i as u32),
                Some(_) => {
                    return Err(corrupt(format!(
                        "file entry {rel:?} has invalid mode — refusing"
                    )))
                }
            };
            let size = match t.get("size") {
                Some(TomlValue::Integer(i)) if *i >= 0 => *i as u64,
                _ => 0,
            };
            if files
                .insert(rel.clone(), OrigFile { hash, size, mode })
                .is_some()
            {
                return Err(corrupt(format!("duplicate file entry {rel:?}")));
            }
        }
    }
    // version=2 menandai manifest yang mencatat mode+dirs; tanpa
    // version dan tanpa [[dirs]] berarti manifest lama (dirs tidak
    // diketahui), bukan "tidak ada direktori".
    let versioned = match root.get("version") {
        None => false,
        Some(TomlValue::Integer(2)) => true,
        Some(_) => return Err(corrupt("unknown manifest version — refusing".to_string())),
    };
    let dirs = match root_tables(&root, "dirs", &path)? {
        None if !versioned => None,
        None => Some(Vec::new()),
        Some(tables) => {
            let mut dirs = Vec::new();
            for t in tables {
                let rel = table_str(t, "path", &path, "dir")?
                    .ok_or_else(|| corrupt("dir entry missing path".to_string()))?;
                if !manifest_rel_ok(&rel) {
                    return Err(corrupt(format!(
                        "unsafe dir path {rel:?} in manifest — refusing"
                    )));
                }
                dirs.push(rel);
            }
            Some(dirs)
        }
    };
    Ok(Manifest { files, dirs })
}

struct SnapFile {
    hash: String,
    mode: Option<u32>,
}

struct SnapshotState {
    files: BTreeMap<String, SnapFile>,
    walk: Walk,
}

/// Keadaan snapshot saat ini: hash + mode per file, plus walk
/// (direktori, isi terkecuali) untuk hitungan kerja tak-termerge.
fn snapshot_state(root: &Path) -> CliResult<SnapshotState> {
    let walk = walk_snapshot(root, SNAPSHOT_WALK_MAX_FILES)?;
    let mut files = BTreeMap::new();
    for (rel, _) in &walk.files {
        let path = root.join(rel);
        files.insert(
            rel.clone(),
            SnapFile {
                hash: hash_file(&path)?,
                mode: file_mode(&path),
            },
        );
    }
    Ok(SnapshotState { files, walk })
}

/// rel yang berubah vs manifest: diubah (isi atau mode), baru, dihapus.
fn snapshot_changed(orig: &Manifest, current: &BTreeMap<String, SnapFile>) -> Vec<String> {
    let mut changed: Vec<String> = Vec::new();
    for (rel, cur) in current {
        match orig.files.get(rel) {
            None => changed.push(rel.clone()),
            Some(o) => {
                let mode_changed = matches!((o.mode, cur.mode), (Some(a), Some(b)) if a != b);
                if o.hash != cur.hash || mode_changed {
                    changed.push(rel.clone());
                }
            }
        }
    }
    for rel in orig.files.keys() {
        if !current.contains_key(rel) {
            changed.push(rel.clone());
        }
    }
    changed.sort();
    changed
}

/// Direktori kosong yang dibuat worker (tidak ada di manifest asli,
/// tidak berisi file/direktori): tidak disalin merge, hilang saat
/// remove — wajib dihitung. Manifest lama: tidak diketahui, kosong.
fn new_empty_dirs(orig: &Manifest, state: &SnapshotState) -> Vec<String> {
    let Some(orig_dirs) = &orig.dirs else {
        return Vec::new();
    };
    state
        .walk
        .dirs
        .iter()
        .filter(|dir| !orig_dirs.contains(dir))
        .filter(|dir| {
            let prefix = format!("{dir}/");
            !state.files.keys().any(|f| f.starts_with(&prefix))
                && !state.walk.dirs.iter().any(|d| d.starts_with(&prefix))
        })
        .cloned()
        .collect()
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Prefix parent pertama dari `rel` di bawah `root` yang berupa
/// symlink, bila ada. Merge tidak boleh mengikuti symlink parent di
/// sisi mana pun: `create_dir_all` + `fs::copy` yang mengikutinya
/// menulis/menghapus di luar source (QA3 P1-1). Komponen yang belum
/// ada menghentikan pemeriksaan (sisanya pasti belum ada juga).
fn symlinked_parent(root: &Path, rel: &str) -> Option<String> {
    let mut prefix = String::new();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            break; // komponen terakhir bukan parent
        }
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        match std::fs::symlink_metadata(root.join(&prefix)) {
            Ok(m) if m.file_type().is_symlink() => return Some(prefix),
            Ok(m) if m.is_dir() => {}
            // Bukan direktori / tidak ada: berhenti, klasifikasi file
            // atau apply yang akan menolaknya dengan konteks penuh.
            _ => return None,
        }
    }
    None
}

/// Pastikan direktori parent `rel_parent` (boleh kosong) di bawah
/// `root` ada sebagai direktori asli — dibuat satu per satu, symlink
/// atau non-direktori ditolak — lalu kembalikan path canonical-nya
/// yang wajib berada di dalam `root_canon`.
fn ensure_real_parent(root: &Path, root_canon: &Path, rel_parent: &str) -> CliResult<PathBuf> {
    let mut cur = root.to_path_buf();
    if !rel_parent.is_empty() {
        for part in rel_parent.split('/') {
            cur.push(part);
            match std::fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(CliError::runtime(format!(
                        "refusing to write through symlinked directory {}",
                        cur.display()
                    )));
                }
                Ok(m) if m.is_dir() => {}
                Ok(_) => {
                    return Err(CliError::runtime(format!(
                        "{} exists but is not a directory; refusing",
                        cur.display()
                    )));
                }
                Err(_) => {
                    std::fs::create_dir(&cur)
                        .map_err(|e| io_err(&format!("create {}", cur.display()), e))?;
                    if is_symlink(&cur) {
                        return Err(CliError::runtime(format!(
                            "refusing to write through symlinked directory {}",
                            cur.display()
                        )));
                    }
                }
            }
        }
    }
    let canon = cur
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve {}", cur.display()), e))?;
    if !canon.starts_with(root_canon) {
        return Err(CliError::runtime(format!(
            "destination {} resolves outside {}; refusing",
            canon.display(),
            root_canon.display()
        )));
    }
    Ok(canon)
}

/// Salin `from` ke `dest_dir/file_name` lewat file temp di direktori
/// yang sama + rename. Rename mengganti entri direktori, jadi
/// hardlink di tujuan tidak ikut berubah (victim di luar source
/// utuh) dan symlink tujuan tidak diikuti. Mode file asal dibawa
/// (tanpa bit setuid/setgid/sticky).
fn copy_via_temp_rename(from: &Path, dest_dir: &Path, file_name: &str) -> CliResult<()> {
    use std::io::{Read, Write};
    static TMP_COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp = dest_dir.join(format!(
        ".locus-merge-tmp-{}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let result = (|| -> CliResult<()> {
        let mut src = std::fs::File::open(from)
            .map_err(|e| io_err(&format!("read {}", from.display()), e))?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| io_err(&format!("create {}", tmp.display()), e))?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = src
                .read(&mut buf)
                .map_err(|e| io_err(&format!("read {}", from.display()), e))?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])
                .map_err(|e| io_err(&format!("write {}", tmp.display()), e))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = src
                .metadata()
                .map_err(|e| io_err(&format!("stat {}", from.display()), e))?
                .permissions()
                .mode()
                & 0o777;
            dst.set_permissions(std::fs::Permissions::from_mode(mode))
                .map_err(|e| io_err(&format!("chmod {}", tmp.display()), e))?;
        }
        dst.sync_all()
            .map_err(|e| io_err(&format!("sync {}", tmp.display()), e))?;
        drop(dst);
        let dest = dest_dir.join(file_name);
        std::fs::rename(&tmp, &dest).map_err(|e| {
            io_err(
                &format!("rename {} -> {}", tmp.display(), dest.display()),
                e,
            )
        })
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

// ------------------------------------------------------------ create

fn home_canonical(home: &Path) -> CliResult<PathBuf> {
    ensure_home(home)?;
    home.canonicalize()
        .map_err(|e| io_err(&format!("resolve home {}", home.display()), e))
}

fn refuse_nested(source: &Path, dest: &Path) -> CliResult<()> {
    if dest.starts_with(source) || source.starts_with(dest) {
        return Err(CliError::runtime(format!(
            "isolation path {} is inside source {} (or vice versa); set LOCUS_HOME outside the repo so the worktree does not dirty the source",
            dest.display(),
            source.display()
        )));
    }
    Ok(())
}

/// Buat isolasi baru. Pemanggil memegang home lock dan sudah memastikan
/// belum ada record untuk task ini.
fn create_inner(home: &Path, task: &str, cwd: &Path, base_ref: Option<&str>) -> CliResult<Record> {
    if !cwd.is_dir() {
        return Err(CliError::runtime(format!(
            "--cwd {} does not exist or is not a directory",
            cwd.display()
        )));
    }
    let cwd = cwd
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve --cwd {}", cwd.display()), e))?;
    let home_canon = home_canonical(home)?;
    let created_at = iso8601_utc(now_unix());
    match git_repo_of(&cwd)? {
        Some((root, subdir)) => {
            let dest = home_canon.join("worktrees").join(task);
            refuse_nested(&root, &dest)?;
            if dest.exists() {
                return Err(CliError::runtime(format!(
                    "{} already exists but has no metadata record; refusing to adopt it (move it aside or `git worktree remove` it)",
                    dest.display()
                )));
            }
            let branch = format!("locus/{task}");
            let branch_exists = git(
                &root,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            )?
            .status
            .success();
            if branch_exists {
                return Err(CliError::runtime(format!(
                    "branch {branch} already exists in {}; refusing to reuse it (delete it or pick another task id)",
                    root.display()
                )));
            }
            let dirty = git_dirty_files(&root)?;
            if !dirty.is_empty() {
                return Err(CliError::runtime(format!(
                    "source repo {} is dirty ({} file(s), first: {}); a worktree only contains the base commit, so uncommitted work would be invisible to the worker — commit or stash first",
                    root.display(),
                    dirty.len(),
                    clean(dirty[0].trim())
                )));
            }
            let base = match base_ref {
                Some(r) => {
                    if r.is_empty()
                        || r.starts_with('-')
                        || !r.chars().all(|c| {
                            c.is_ascii_alphanumeric()
                                || matches!(c, '.' | '_' | '/' | '-' | '~' | '^')
                        })
                    {
                        return Err(CliError::usage(format!("invalid --base {r:?}")));
                    }
                    r.to_string()
                }
                None => "HEAD".to_string(),
            };
            let base_commit = git_ok(
                &root,
                &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
                "resolve --base (repo with no commits yet? commit first)",
            )?;
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| io_err(&format!("create {}", parent.display()), e))?;
            }
            let record = Record {
                task: task.to_string(),
                source: root,
                path: dest,
                branch,
                kind: "git".to_string(),
                base: base_commit,
                subdir,
                created_at,
            };
            // Journal sebelum langkah destruktif pertama: crash
            // setelah ini dipulihkan perintah berikutnya (roll
            // back bila record belum tersimpan).
            let mut journal = Journal::from_record("create", "prepared", &record);
            begin_journal(home, &journal)?;
            let dest_s = record.path.to_string_lossy().into_owned();
            let add = git(
                &record.source,
                &[
                    "worktree",
                    "add",
                    "-b",
                    &record.branch,
                    &dest_s,
                    &record.base,
                ],
            );
            let add_failed = match &add {
                Ok(out) if out.status.success() => None,
                Ok(out) => Some(format!(
                    "git worktree add failed: {}",
                    clean(String::from_utf8_lossy(&out.stderr).trim())
                )),
                Err(e) => Some(e.message.clone()),
            };
            if let Some(msg) = add_failed {
                // Roll back artefak parsial sekarang; bila rollback
                // gagal journal dipertahankan untuk recovery.
                return Err(match recover_create(home, &journal) {
                    Ok(_) => {
                        clear_journal(home);
                        CliError::runtime(msg)
                    }
                    Err(re) => CliError::runtime(format!(
                        "{msg}; rollback incomplete ({}) — journal kept at {}, the next worktree command will retry recovery",
                        re.message,
                        journal_path(home).display()
                    )),
                });
            }
            let mut records = load_records(home)?;
            records.push(record.clone());
            if let Err(e) = save_records(home, &records) {
                // Rollback: jangan tinggalkan worktree tanpa metadata.
                return Err(match recover_create(home, &journal) {
                    Ok(_) => {
                        clear_journal(home);
                        e
                    }
                    Err(re) => CliError::runtime(format!(
                        "{}; rollback incomplete ({}) — journal kept at {}, the next worktree command will retry recovery",
                        e.message,
                        re.message,
                        journal_path(home).display()
                    )),
                });
            }
            update_journal(home, &mut journal, "recorded");
            clear_journal(home);
            println!(
                "worktree created: task={} kind=git path={} branch={} base={} source={}",
                record.task,
                record.path.display(),
                record.branch,
                &record.base[..record.base.len().min(12)],
                record.source.display()
            );
            Ok(record)
        }
        None => {
            if base_ref.is_some() {
                return Err(CliError::runtime(
                    "--base only applies to a git repo; this --cwd is not one (snapshot has no base commit)",
                ));
            }
            let dest = home_canon.join("snapshots").join(task);
            refuse_nested(&cwd, &dest)?;
            if dest.exists() {
                return Err(CliError::runtime(format!(
                    "{} already exists but has no metadata record; refusing to adopt it (move it aside first)",
                    dest.display()
                )));
            }
            let walk = walk_snapshot(&cwd, SNAPSHOT_MAX_FILES)?;
            let total: u64 = walk.files.iter().map(|(_, s)| *s).sum();
            if total > SNAPSHOT_MAX_BYTES {
                return Err(CliError::runtime(format!(
                    "snapshot: {} bytes in {} file(s) exceeds cap {} bytes (excluding {}); refusing before copying anything",
                    total,
                    walk.files.len(),
                    SNAPSHOT_MAX_BYTES,
                    SNAPSHOT_EXCLUDED.join(", ")
                )));
            }
            let record = Record {
                task: task.to_string(),
                source: cwd.clone(),
                path: dest.clone(),
                branch: String::new(),
                kind: "snapshot".to_string(),
                base: String::new(),
                subdir: String::new(),
                created_at: created_at.clone(),
            };
            // Journal sebelum copy pertama (lihat create git).
            let mut journal = Journal::from_record("create", "prepared", &record);
            begin_journal(home, &journal)?;
            let copy = (|| -> CliResult<Vec<ManifestEntry>> {
                std::fs::create_dir_all(&dest)
                    .map_err(|e| io_err(&format!("create {}", dest.display()), e))?;
                for dir in &walk.dirs {
                    std::fs::create_dir_all(dest.join(dir))
                        .map_err(|e| io_err(&format!("create {}", dest.join(dir).display()), e))?;
                }
                let mut manifest = Vec::new();
                for (rel, size) in &walk.files {
                    let from = cwd.join(rel);
                    let to = dest.join(rel);
                    std::fs::copy(&from, &to).map_err(|e| {
                        io_err(&format!("copy {} -> {}", from.display(), to.display()), e)
                    })?;
                    manifest.push((rel.clone(), hash_file(&to)?, *size, file_mode(&to)));
                }
                Ok(manifest)
            })();
            let manifest = match copy {
                Ok(m) => m,
                Err(e) => {
                    return Err(match recover_create(home, &journal) {
                        Ok(_) => {
                            clear_journal(home);
                            e
                        }
                        Err(re) => CliError::runtime(format!(
                            "{}; rollback incomplete ({}) — journal kept at {}, the next worktree command will retry recovery",
                            e.message,
                            re.message,
                            journal_path(home).display()
                        )),
                    });
                }
            };
            let persist = (|| -> CliResult<()> {
                save_manifest(home, task, &manifest, &walk.dirs)?;
                let mut records = load_records(home)?;
                records.push(record.clone());
                save_records(home, &records)
            })();
            if let Err(e) = persist {
                return Err(match recover_create(home, &journal) {
                    Ok(_) => {
                        clear_journal(home);
                        e
                    }
                    Err(re) => CliError::runtime(format!(
                        "{}; rollback incomplete ({}) — journal kept at {}, the next worktree command will retry recovery",
                        e.message,
                        re.message,
                        journal_path(home).display()
                    )),
                });
            }
            update_journal(home, &mut journal, "recorded");
            clear_journal(home);
            println!(
                "snapshot created: task={} kind=snapshot path={} source={} files={} bytes={} skipped_symlinks={} skipped_other={} excluded={} excluded_files={}{}",
                record.task,
                record.path.display(),
                record.source.display(),
                walk.files.len(),
                total,
                walk.skipped_symlinks,
                walk.skipped_other,
                SNAPSHOT_EXCLUDED.join(","),
                walk.excluded_files,
                if walk.excluded_capped { "+" } else { "" }
            );
            Ok(record)
        }
    }
}

// ------------------------------------------------------------ plan / ensure (launch)

pub(crate) struct IsolationPlan {
    pub effective_cwd: PathBuf,
    pub label: String,
}

fn effective_path(record: &Record) -> PathBuf {
    if record.subdir.is_empty() {
        record.path.clone()
    } else {
        record.path.join(&record.subdir)
    }
}

fn check_existing_matches(home: &Path, record: &Record, cwd: &Path) -> CliResult<()> {
    let cwd_canon = cwd
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve --cwd {}", cwd.display()), e))?;
    let matches = match git_repo_of(&cwd_canon)? {
        Some((root, subdir)) => {
            record.kind == "git" && record.source == root && record.subdir == subdir
        }
        None => record.kind == "snapshot" && record.source == cwd_canon,
    };
    if !matches {
        return Err(CliError::runtime(format!(
            "task {} already has isolation at {} from source {}; --cwd {} does not match it — merge/remove that isolation first (`locus worktree remove --task {}`)",
            record.task,
            record.path.display(),
            record.source.display(),
            cwd.display(),
            record.task
        )));
    }
    if is_symlink(&record.path) {
        return Err(CliError::runtime(format!(
            "isolation for task {} at {} is a symlink; refusing to reuse it (restore the real directory or remove the record)",
            record.task,
            record.path.display()
        )));
    }
    if !record.path.is_dir() {
        return Err(CliError::runtime(format!(
            "isolation for task {} is recorded at {} but that directory is gone; `locus worktree remove --task {}` to clear the record, then retry",
            record.task,
            record.path.display(),
            record.task
        )));
    }
    if record.kind == "git" {
        validate_git_source(record)?;
    } else {
        validate_snapshot_source(home, record)?;
    }
    Ok(())
}

/// Rencana isolasi tanpa efek samping (untuk approval summary launch:
/// path yang ditampilkan harus path yang benar-benar dipakai).
pub(crate) fn plan_isolation(home: &Path, task: &str, cwd: &Path) -> CliResult<IsolationPlan> {
    let task = validate_task_id(task)?;
    // Plan read-only tidak memulihkan journal; state isolasi bisa
    // berubah oleh recovery, jadi tolak sampai dipulihkan.
    if journal_path(home).exists() {
        return Err(CliError::runtime(format!(
            "worktree journal {} exists (an earlier operation did not finish); run `locus worktree list` to recover it before launching with isolation",
            journal_path(home).display()
        )));
    }
    let records = load_records(home)?;
    if let Some(record) = records.iter().find(|r| r.task == task) {
        check_existing_matches(home, record, cwd)?;
        return Ok(IsolationPlan {
            effective_cwd: effective_path(record),
            label: format!(
                "{} {} (existing, task {})",
                record.kind,
                record.path.display(),
                record.task
            ),
        });
    }
    let cwd_canon = cwd
        .canonicalize()
        .map_err(|e| io_err(&format!("resolve --cwd {}", cwd.display()), e))?;
    // Home mungkin belum ada; path rencana tetap deterministik.
    let home_abs = if home.is_absolute() {
        home.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| io_err("determine current directory", e))?
            .join(home)
    };
    match git_repo_of(&cwd_canon)? {
        Some((root, subdir)) => {
            let dest = home_abs.join("worktrees").join(&task);
            refuse_nested(&root, &dest)?;
            let effective = if subdir.is_empty() {
                dest.clone()
            } else {
                dest.join(&subdir)
            };
            Ok(IsolationPlan {
                effective_cwd: effective,
                label: format!(
                    "git worktree {} branch locus/{task} (created after approval)",
                    dest.display()
                ),
            })
        }
        None => {
            let dest = home_abs.join("snapshots").join(&task);
            refuse_nested(&cwd_canon, &dest)?;
            Ok(IsolationPlan {
                effective_cwd: dest.clone(),
                label: format!(
                    "snapshot {} (created after approval; non-git source)",
                    dest.display()
                ),
            })
        }
    }
}

/// Buat-atau-pakai-ulang isolasi task. Dipanggil launch SETELAH
/// approval lolos, sebelum spawn.
pub(crate) fn ensure_isolation(home: &Path, task: &str, cwd: &Path) -> CliResult<PathBuf> {
    let task = validate_task_id(task)?;
    let _lock = acquire_home_lock(home)?;
    recover_journal(home)?;
    let records = load_records(home)?;
    if let Some(record) = records.iter().find(|r| r.task == task) {
        check_existing_matches(home, record, cwd)?;
        println!(
            "isolation reused: task={} kind={} path={}",
            record.task,
            record.kind,
            record.path.display()
        );
        return Ok(effective_path(record));
    }
    let record = create_inner(home, &task, cwd, None)?;
    Ok(effective_path(&record))
}

// ------------------------------------------------------------ status / list

fn status_line(home: &Path, record: &Record) -> String {
    if is_symlink(&record.path) {
        return format!(
            "{} {} path={} SYMLINK (refusing to use it; restore the real directory) source={}",
            record.task,
            record.kind,
            record.path.display(),
            record.source.display()
        );
    }
    if !record.path.is_dir() {
        return format!(
            "{} {} path={} branch={} MISSING (recorded path is gone) source={}",
            record.task,
            record.kind,
            record.path.display(),
            if record.branch.is_empty() {
                "-"
            } else {
                &record.branch
            },
            record.source.display()
        );
    }
    let (dirty, ahead, extra) = if record.kind == "git" {
        let dirty = git_dirty_files(&record.path)
            .map(|f| f.len().to_string())
            .unwrap_or_else(|_| "unavailable".to_string());
        let ahead = git_ahead(&record.path, &record.base)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "unavailable".to_string());
        let ignored = git_ignored_count(&record.path)
            .map(|n| n.to_string())
            .unwrap_or_else(|_| "unavailable".to_string());
        (dirty, ahead, format!(" ignored={ignored}"))
    } else {
        let counted = (|| -> CliResult<(usize, String)> {
            let orig = load_manifest(home, &record.task)?;
            let state = snapshot_state(&record.path)?;
            let changed = snapshot_changed(&orig, &state.files).len();
            let extra = format!(
                " excluded={}{} new_empty_dirs={}",
                state.walk.excluded_files,
                if state.walk.excluded_capped { "+" } else { "" },
                new_empty_dirs(&orig, &state).len()
            );
            Ok((changed, extra))
        })();
        match counted {
            Ok((changed, extra)) => (changed.to_string(), "n/a".to_string(), extra),
            Err(_) => (
                "unavailable".to_string(),
                "n/a".to_string(),
                " excluded=unavailable new_empty_dirs=unavailable".to_string(),
            ),
        }
    };
    format!(
        "{} {} path={} branch={} dirty={} ahead={}{} base={} source={}",
        record.task,
        record.kind,
        record.path.display(),
        if record.branch.is_empty() {
            "-"
        } else {
            &record.branch
        },
        dirty,
        ahead,
        extra,
        if record.base.is_empty() {
            "-".to_string()
        } else {
            record.base[..record.base.len().min(12)].to_string()
        },
        record.source.display()
    )
}

// ------------------------------------------------------------ merge

fn merge_git(home: &Path, record: &Record, approve: bool) -> CliResult<()> {
    if !record.path.is_dir() || !record.source.is_dir() {
        return Err(CliError::runtime(format!(
            "worktree {} or source {} is gone; cannot merge",
            record.path.display(),
            record.source.display()
        )));
    }
    validate_git_source(record)?;
    let wt_branch = git_ok(
        &record.path,
        &["branch", "--show-current"],
        "worktree branch",
    )?;
    let source_branch = git_ok(
        &record.source,
        &["branch", "--show-current"],
        "source branch",
    )?;
    let ahead = git_ahead(&record.path, &record.base).unwrap_or(0);
    let wt_dirty = git_dirty_files(&record.path)?;
    let source_dirty = git_dirty_files(&record.source)?;
    let source_head = git_ok(&record.source, &["rev-parse", "HEAD"], "source HEAD")?;
    let already = git(
        &record.source,
        &["merge-base", "--is-ancestor", &record.branch, "HEAD"],
    )?
    .status
    .success();
    println!("merge plan: task={} kind=git", record.task);
    println!(
        "  from: {} branch {} ({} commit(s) ahead of base {})",
        record.path.display(),
        record.branch,
        ahead,
        &record.base[..record.base.len().min(12)]
    );
    println!(
        "  into: {} branch {} at {}",
        record.source.display(),
        if source_branch.is_empty() {
            "(detached)"
        } else {
            &source_branch
        },
        &source_head[..source_head.len().min(12)]
    );
    println!(
        "  dirty: worktree={} source={}",
        wt_dirty.len(),
        source_dirty.len()
    );
    let ignored = git_ignored_count(&record.path).unwrap_or(0);
    println!(
        "  ignored in worktree: {ignored} (not carried by merge; remove will refuse without --force while they exist)"
    );
    if !approve && !(already && wt_dirty.is_empty()) {
        return Err(CliError::runtime(
            "merge not approved: nothing was merged. Re-run with --approve to merge exactly the plan above",
        ));
    }
    if wt_branch != record.branch {
        return Err(CliError::runtime(format!(
            "worktree is on branch {wt_branch:?}, expected {}; refusing to merge the wrong branch",
            record.branch
        )));
    }
    if source_branch.is_empty() {
        return Err(CliError::runtime(
            "source repo is on a detached HEAD; check out a branch there first",
        ));
    }
    if !wt_dirty.is_empty() {
        return Err(CliError::runtime(format!(
            "worktree has {} uncommitted file(s) (first: {}); commit them in the worktree first — merge only carries commits",
            wt_dirty.len(),
            clean(wt_dirty[0].trim())
        )));
    }
    if !source_dirty.is_empty() {
        return Err(CliError::runtime(format!(
            "source repo has {} uncommitted file(s) (first: {}); commit or stash there first",
            source_dirty.len(),
            clean(source_dirty[0].trim())
        )));
    }
    if already {
        println!("  result: branch already merged into source HEAD; nothing to do");
        return Ok(());
    }
    // Deteksi konflik tanpa menyentuh working tree source.
    let trial = git(
        &record.source,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "HEAD",
            &record.branch,
        ],
    )?;
    match trial.status.code() {
        Some(0) => {}
        Some(1) => {
            let stdout = String::from_utf8_lossy(&trial.stdout);
            let mut lines = stdout.lines();
            let _tree_oid = lines.next();
            let conflicts: Vec<&str> = lines.take_while(|l| !l.is_empty()).collect();
            return Err(CliError::runtime(format!(
                "merge conflict detected before merging; both trees left untouched. Conflicting file(s): {} — resolve by merging {} into the worktree (or editing there), commit, then retry",
                if conflicts.is_empty() {
                    "(see git merge-tree output)".to_string()
                } else {
                    conflicts.join(", ")
                },
                source_branch
            )));
        }
        _ => {
            return Err(CliError::runtime(format!(
                "git merge-tree failed (exit {:?}); refusing to merge without a conflict check: {}",
                trial.status.code(),
                clean(String::from_utf8_lossy(&trial.stderr).trim())
            )));
        }
    }
    // Journal setelah semua pemeriksaan (approve, dirty, konflik)
    // dan sebelum merge menyentuh source.
    let mut journal = Journal::from_record("merge", "prepared", record);
    journal.source_head = source_head.clone();
    begin_journal(home, &journal)?;
    let msg = format!("merge {} (locus task {})", record.branch, record.task);
    let out = git(
        &record.source,
        &["merge", "--no-ff", "-m", &msg, &record.branch],
    )?;
    if !out.status.success() {
        // merge-tree bilang bersih tapi merge gagal (mis. identitas
        // git belum diset): batalkan sisa merge bila ada. Journal
        // hanya dibuang bila source terbukti kembali utuh.
        let _ = git(&record.source, &["merge", "--abort"]);
        let restored = git_ok(&record.source, &["rev-parse", "HEAD"], "source HEAD")
            .map(|head| head == source_head)
            .unwrap_or(false)
            && !git(
                &record.source,
                &["rev-parse", "-q", "--verify", "MERGE_HEAD"],
            )
            .map(|o| o.status.success())
            .unwrap_or(true);
        if restored {
            clear_journal(home);
        }
        return Err(CliError::runtime(format!(
            "git merge failed: {}{}",
            clean(
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                )
                .trim()
            ),
            if restored {
                String::new()
            } else {
                format!(
                    "; journal kept at {}, the next worktree command will recover",
                    journal_path(home).display()
                )
            }
        )));
    }
    let result = git_ok(&record.source, &["rev-parse", "HEAD"], "resulting commit")?;
    journal.result = result.clone();
    update_journal(home, &mut journal, "merged");
    let mut records = load_records(home)?;
    if let Some(r) = records.iter_mut().find(|r| r.task == record.task) {
        r.base = result.clone();
    }
    save_records(home, &records).map_err(|e| {
        CliError::runtime(format!(
            "merge succeeded ({result}) but updating worktrees.toml failed: {}; journal kept at {}, the next worktree command will finish updating the record",
            e.message,
            journal_path(home).display()
        ))
    })?;
    clear_journal(home);
    println!(
        "merged: task={} branch={} into {} ({}) resulting commit {}",
        record.task,
        record.branch,
        record.source.display(),
        source_branch,
        result
    );
    Ok(())
}

fn merge_snapshot(home: &Path, record: &Record, approve: bool) -> CliResult<()> {
    if !record.path.is_dir() || !record.source.is_dir() {
        return Err(CliError::runtime(format!(
            "snapshot {} or source {} is gone; cannot merge",
            record.path.display(),
            record.source.display()
        )));
    }
    if is_symlink(&record.path) {
        return Err(CliError::runtime(format!(
            "snapshot {} is a symlink; refusing to merge through it (restore the real directory first)",
            record.path.display()
        )));
    }
    validate_snapshot_source(home, record)?;
    let orig = load_manifest(home, &record.task)?;
    let state = snapshot_state(&record.path)?;
    let current = &state.files;
    let changed = snapshot_changed(&orig, current);
    let empty_dirs = new_empty_dirs(&orig, &state);
    // Klasifikasi per file berubah SEBELUM menulis apa pun.
    let mut copies: Vec<String> = Vec::new();
    let mut deletes: Vec<String> = Vec::new();
    let mut conflicts: Vec<String> = Vec::new();
    for rel in &changed {
        let in_snapshot = current.get(rel);
        // Symlink di parent mana pun (source maupun snapshot) =
        // konflik: mengikuti-nya bisa menulis/menghapus di luar
        // source. File snapshot yang diganti symlink juga konflik,
        // bukan penghapusan.
        if let Some(parent) = symlinked_parent(&record.source, rel) {
            conflicts.push(format!("{rel} (source parent {parent} is a symlink)"));
            continue;
        }
        if let Some(parent) = symlinked_parent(&record.path, rel) {
            conflicts.push(format!("{rel} (snapshot parent {parent} is a symlink)"));
            continue;
        }
        if in_snapshot.is_none() && is_symlink(&record.path.join(rel)) {
            conflicts.push(format!("{rel} (snapshot path is a symlink)"));
            continue;
        }
        let source_path = record.source.join(rel);
        let source_meta = std::fs::symlink_metadata(&source_path).ok();
        let source_hash = match &source_meta {
            None => None,
            Some(m) if m.file_type().is_symlink() || !m.is_file() => {
                conflicts.push(format!("{rel} (source path is a symlink/non-file)"));
                continue;
            }
            Some(_) => Some(hash_file(&source_path)?),
        };
        let source_mode = if source_hash.is_some() {
            file_mode(&source_path)
        } else {
            None
        };
        match (in_snapshot, orig.files.get(rel), &source_hash) {
            // Diubah/dibuat di snapshot (isi dan/atau mode).
            (Some(snap), orig_file, src) => {
                if src.as_ref() == Some(&snap.hash) {
                    // Isi source sudah sama; mode saja yang mungkin
                    // perlu diteruskan.
                    let orig_mode = orig_file.and_then(|o| o.mode);
                    if snap.mode.is_none() || source_mode == snap.mode {
                        // Sudah sama persis: tidak ada yang perlu.
                    } else if orig_mode.is_some() && source_mode == orig_mode {
                        copies.push(rel.clone());
                    } else {
                        conflicts.push(format!("{rel} (mode changed on both sides)"));
                    }
                } else if src.as_ref() == orig_file.map(|o| &o.hash) {
                    copies.push(rel.clone());
                } else {
                    conflicts.push(rel.clone());
                }
            }
            // Dihapus di snapshot.
            (None, Some(orig_file), src) => {
                if src.is_none() {
                    // Sudah hilang di source juga.
                } else if src.as_ref() == Some(&orig_file.hash)
                    && !matches!((orig_file.mode, source_mode), (Some(a), Some(b)) if a != b)
                {
                    deletes.push(rel.clone());
                } else {
                    conflicts.push(rel.clone());
                }
            }
            (None, None, _) => unreachable!("changed implies orig or current"),
        }
    }
    println!("merge plan: task={} kind=snapshot", record.task);
    println!("  from: {}", record.path.display());
    println!("  into: {}", record.source.display());
    println!(
        "  changed={} copy-back={} delete={} conflict={}",
        changed.len(),
        copies.len(),
        deletes.len(),
        conflicts.len()
    );
    for rel in &copies {
        println!("  copy: {rel}");
    }
    for rel in &deletes {
        println!("  delete: {rel}");
    }
    if state.walk.excluded_files > 0 || !empty_dirs.is_empty() {
        println!(
            "  warning: excluded={}{} new_empty_dirs={} in snapshot are not copied back (excluded dirs and empty dirs stay behind; remove will refuse without --force while they exist)",
            state.walk.excluded_files,
            if state.walk.excluded_capped { "+" } else { "" },
            empty_dirs.len()
        );
    }
    if !approve && !changed.is_empty() {
        return Err(CliError::runtime(
            "merge not approved: nothing was copied back. Re-run with --approve to apply exactly the plan above",
        ));
    }
    if !conflicts.is_empty() {
        return Err(CliError::runtime(format!(
            "snapshot merge conflict: changed in both source and snapshot (or blocked by symlink): {} — both trees left untouched; reconcile manually, then retry",
            conflicts.join(", ")
        )));
    }
    if changed.is_empty() {
        println!("  result: snapshot unchanged from originals; nothing to do");
        return Ok(());
    }
    // Journal setelah klasifikasi/approve/konflik dan sebelum copy
    // pertama: daftar file+hash yang disetujui, supaya recovery
    // hanya menerapkan persis itu.
    let mut journal = Journal::from_record("merge", "prepared", record);
    journal.files = copies
        .iter()
        .map(|rel| {
            let snap = current.get(rel);
            format!(
                "copy {} {} {}",
                snap.map(|s| s.hash.as_str()).unwrap_or_default(),
                snap.and_then(|s| s.mode).map(|m| m as i64).unwrap_or(-1),
                rel
            )
        })
        .chain(deletes.iter().map(|rel| format!("delete {rel}")))
        .collect();
    begin_journal(home, &journal)?;
    let mut applied: Vec<String> = Vec::new();
    let apply = (|| -> CliResult<()> {
        // Pemeriksaan ulang saat apply (bukan hanya klasifikasi):
        // tree bisa berubah di antara keduanya, dan canonical parent
        // tujuan wajib tetap di dalam source.
        if is_symlink(&record.path) || is_symlink(&record.source) {
            return Err(CliError::runtime(
                "snapshot or source became a symlink; refusing to merge through it",
            ));
        }
        let source_canon = record
            .source
            .canonicalize()
            .map_err(|e| io_err(&format!("resolve {}", record.source.display()), e))?;
        let snapshot_canon = record
            .path
            .canonicalize()
            .map_err(|e| io_err(&format!("resolve {}", record.path.display()), e))?;
        for rel in &copies {
            let (parent_rel, file_name) = match rel.rsplit_once('/') {
                Some((p, f)) => (p, f),
                None => ("", rel.as_str()),
            };
            if symlinked_parent(&record.path, rel).is_some() || is_symlink(&record.path.join(rel)) {
                return Err(CliError::runtime(format!(
                    "{rel}: snapshot path became a symlink; refusing"
                )));
            }
            // Parent asal wajib canonical di dalam snapshot.
            ensure_real_parent(&record.path, &snapshot_canon, parent_rel)?;
            let dest_dir = ensure_real_parent(&record.source, &source_canon, parent_rel)?;
            if is_symlink(&dest_dir.join(file_name)) {
                return Err(CliError::runtime(format!(
                    "{rel}: source path became a symlink; refusing"
                )));
            }
            copy_via_temp_rename(&record.path.join(rel), &dest_dir, file_name)?;
            applied.push(format!("copy {rel}"));
        }
        for rel in &deletes {
            let (parent_rel, file_name) = match rel.rsplit_once('/') {
                Some((p, f)) => (p, f),
                None => ("", rel.as_str()),
            };
            if symlinked_parent(&record.source, rel).is_some() {
                return Err(CliError::runtime(format!(
                    "{rel}: source parent became a symlink; refusing to delete through it"
                )));
            }
            let dest_dir = ensure_real_parent(&record.source, &source_canon, parent_rel)?;
            let to = dest_dir.join(file_name);
            if is_symlink(&to) {
                return Err(CliError::runtime(format!(
                    "{rel}: source path became a symlink; refusing to delete it"
                )));
            }
            std::fs::remove_file(&to)
                .map_err(|e| io_err(&format!("delete {}", to.display()), e))?;
            applied.push(format!("delete {rel}"));
            // Pangkas direktori induk yang jadi kosong, berhenti di
            // source dan tidak pernah mengikuti symlink.
            let mut prefix = parent_rel.to_string();
            while !prefix.is_empty() {
                let dir = record.source.join(&prefix);
                if is_symlink(&dir) || std::fs::remove_dir(&dir).is_err() {
                    break;
                }
                prefix = match prefix.rsplit_once('/') {
                    Some((p, _)) => p.to_string(),
                    None => String::new(),
                };
            }
        }
        Ok(())
    })();
    if let Err(e) = apply {
        // Journal dipertahankan: perintah berikutnya menerapkan
        // sisa file journal secara idempoten atau menolak presisi.
        return Err(CliError::runtime(format!(
            "snapshot merge failed partway (applied: {}); manifest not updated: {}; journal kept at {}, the next worktree command will finish or precisely refuse the remaining files",
            if applied.is_empty() {
                "none".to_string()
            } else {
                applied.join(", ")
            },
            e.message,
            journal_path(home).display()
        )));
    }
    update_journal(home, &mut journal, "applied");
    // Manifest baru = keadaan snapshot sekarang, supaya merge
    // berikutnya membandingkan dari titik ini.
    let walk = walk_snapshot(&record.path, SNAPSHOT_WALK_MAX_FILES)?;
    let manifest: Vec<ManifestEntry> = walk
        .files
        .iter()
        .map(|(rel, size)| {
            let cur = current.get(rel);
            (
                rel.clone(),
                cur.map(|c| c.hash.clone()).unwrap_or_default(),
                *size,
                cur.and_then(|c| c.mode),
            )
        })
        .collect();
    save_manifest(home, &record.task, &manifest, &walk.dirs).map_err(|e| {
        CliError::runtime(format!(
            "snapshot merge applied ({}) but updating manifest failed: {}; journal kept at {}, the next worktree command will finish updating the manifest",
            applied.join(", "),
            e.message,
            journal_path(home).display()
        ))
    })?;
    clear_journal(home);
    println!(
        "merged: task={} snapshot into {} ({} file(s) applied)",
        record.task,
        record.source.display(),
        applied.len()
    );
    Ok(())
}

// ------------------------------------------------------------ remove

fn remove_record(home: &Path, task: &str) -> CliResult<()> {
    let mut records = load_records(home)?;
    records.retain(|r| r.task != task);
    save_records(home, &records)
}

fn remove_isolation(home: &Path, record: &Record, force: bool) -> CliResult<()> {
    // Journal dimulai tepat sebelum langkah destruktif pertama
    // (setelah semua pemeriksaan penolakan), jadi penolakan biasa
    // tidak meninggalkan journal dan recovery tidak melewati
    // pemeriksaan yang belum pernah lolos.
    let mut journal: Option<Journal> = None;
    let begin_remove = |journal: &mut Option<Journal>| -> CliResult<()> {
        if journal.is_none() {
            let mut j = Journal::from_record("remove", "prepared", record);
            j.force = force;
            begin_journal(home, &j)?;
            *journal = Some(j);
        }
        Ok(())
    };
    if is_symlink(&record.path) {
        return Err(CliError::runtime(format!(
            "isolation path {} is a symlink; refusing to remove through it (remove the symlink manually, then re-run)",
            record.path.display()
        )));
    }
    if record.kind == "git" {
        let path_missing = !record.path.is_dir();
        if !path_missing && !force {
            let dirty = git_dirty_files(&record.path)?;
            if !dirty.is_empty() {
                return Err(CliError::runtime(format!(
                    "worktree {} has {} uncommitted file(s); refusing to remove (commit/merge first, or --force to discard)",
                    record.path.display(),
                    dirty.len()
                )));
            }
            let ignored = git_ignored_count(&record.path)?;
            if ignored > 0 {
                return Err(CliError::runtime(format!(
                    "worktree {} has {ignored} ignored file(s) that merge does not carry; refusing to remove (move them out first, or --force to discard)",
                    record.path.display()
                )));
            }
        }
        let source_ok = record.source.is_dir()
            && git(&record.source, &["rev-parse", "--git-dir"])
                .map(|o| o.status.success())
                .unwrap_or(false);
        if source_ok {
            // Kepemilikan repo wajib terbukti sebelum branch dihapus
            // paksa: worktree ada -> common-dir sama; worktree hilang
            // -> `git worktree list` repo ini masih menyebut path-nya.
            // Tanpa bukti (record mungkin hasil edit tangan) branch
            // hanya boleh dihapus aman (-d, sudah merged).
            let verified_owner = if path_missing {
                git_ok(
                    &record.source,
                    &["worktree", "list", "--porcelain"],
                    "git worktree list",
                )
                .map(|out| {
                    out.lines().any(|l| {
                        l.strip_prefix("worktree ") == Some(record.path.to_string_lossy().as_ref())
                    })
                })
                .unwrap_or(false)
            } else {
                validate_git_source(record)?;
                true
            };
            let merged = git(
                &record.source,
                &["merge-base", "--is-ancestor", &record.branch, "HEAD"],
            )
            .map(|o| o.status.success())
            .unwrap_or(false);
            if !merged && !force {
                return Err(CliError::runtime(format!(
                    "branch {} has commits not merged into source HEAD; refusing to remove (merge first, or --force to discard the branch)",
                    record.branch
                )));
            }
            begin_remove(&mut journal)?;
            if path_missing {
                let _ = git(&record.source, &["worktree", "prune"]);
            } else {
                let mut args = vec!["worktree", "remove"];
                if force {
                    args.push("--force");
                }
                let path_s = record.path.to_string_lossy().into_owned();
                args.push(&path_s);
                let out = git(&record.source, &args)?;
                if !out.status.success() {
                    return Err(CliError::runtime(format!(
                        "git worktree remove failed: {}",
                        clean(String::from_utf8_lossy(&out.stderr).trim())
                    )));
                }
            }
            let branch_exists = git(
                &record.source,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{}", record.branch),
                ],
            )?
            .status
            .success();
            if branch_exists {
                let flag = if force && verified_owner { "-D" } else { "-d" };
                let out = git(&record.source, &["branch", flag, &record.branch])?;
                if !out.status.success() {
                    return Err(CliError::runtime(format!(
                        "worktree removed but deleting branch {} failed: {} (record and journal kept; fix and re-run any worktree command to finish the remove)",
                        record.branch,
                        clean(String::from_utf8_lossy(&out.stderr).trim())
                    )));
                }
            }
        } else if force {
            begin_remove(&mut journal)?;
            if !path_missing {
                std::fs::remove_dir_all(&record.path)
                    .map_err(|e| io_err(&format!("remove {}", record.path.display()), e))?;
            }
            println!(
                "warning: source {} unavailable; removed worktree dir and record only (branch {} state unknown)",
                record.source.display(),
                record.branch
            );
        } else {
            return Err(CliError::runtime(format!(
                "source repo {} is unavailable; refusing to remove without it (use --force to delete the worktree dir and record only)",
                record.source.display()
            )));
        }
    } else {
        if record.path.is_dir() && !force {
            let orig = load_manifest(home, &record.task)?;
            let state = snapshot_state(&record.path)?;
            let changed = snapshot_changed(&orig, &state.files);
            let empty_dirs = new_empty_dirs(&orig, &state);
            if !changed.is_empty() || state.walk.excluded_files > 0 || !empty_dirs.is_empty() {
                return Err(CliError::runtime(format!(
                    "snapshot {} has work not merged back (changed={} excluded={}{} new_empty_dirs={}); refusing to remove (merge/move it out first, or --force to discard)",
                    record.path.display(),
                    changed.len(),
                    state.walk.excluded_files,
                    if state.walk.excluded_capped { "+" } else { "" },
                    empty_dirs.len()
                )));
            }
        }
        begin_remove(&mut journal)?;
        if record.path.is_dir() {
            std::fs::remove_dir_all(&record.path)
                .map_err(|e| io_err(&format!("remove {}", record.path.display()), e))?;
        }
        let _ = std::fs::remove_file(manifest_path(home, &record.task));
    }
    if let Some(journal) = &mut journal {
        update_journal(home, journal, "artifacts-removed");
    }
    remove_record(home, &record.task)?;
    clear_journal(home);
    println!(
        "removed: task={} kind={} path={}{}",
        record.task,
        record.kind,
        record.path.display(),
        if force { " (forced)" } else { "" }
    );
    Ok(())
}

// ------------------------------------------------------------ CLI

const WORKTREE_HELP: &str = "\
usage:
  locus worktree create --task ID --cwd DIR [--base REF]
  locus worktree list
  locus worktree status --task ID
  locus worktree merge --task ID --approve
  locus worktree remove --task ID [--force]

Per-task same-repo isolation (CORE-X1): parallel workers never share
a cwd. Git repo -> `git worktree add` at <home>/worktrees/<task> on
branch locus/<task> from --base (default HEAD); a dirty source repo
is refused (commit/stash first — the worktree only holds the base
commit). Non-git dir -> bounded snapshot copy at
<home>/snapshots/<task> (excludes .git, target, node_modules at any
depth; symlinks skipped, never followed; cap 5000 files / 256 MiB,
refused before copying). Metadata in <home>/worktrees.toml.
Task ids: [A-Za-z0-9._-], max 64, no \"..\" (they become paths).

merge requires --approve (without it: plan printed, refused).
Git: conflicts are detected with `git merge-tree` before merging —
on conflict both trees stay untouched and conflicting files are
listed; dirty worktree/source is refused; success is a --no-ff merge
commit into the source's current branch. Snapshot: changed files
copy back only where the source is unchanged from the original;
changed on both sides = conflict, refused before writing.
If a create/merge/remove is interrupted (crash/kill), a journal at
<home>/worktrees.journal.toml records the operation before its
first destructive step; the next worktree command recovers it
(create rolls back if no record was saved, merge/remove roll
forward idempotently) or refuses precisely with the journal kept
until the state is reconciled.
remove refuses dirty/unmerged isolation unless --force discards it;
ignored files (git), excluded-dir contents, new empty dirs and
mode-only changes (snapshot) also block remove and are counted in
status (old snapshot manifests cannot detect mode/empty-dir work).
Do not remove isolation while its worker is still running.";

fn required_task(args: &Args) -> CliResult<String> {
    match args.flag("task") {
        Some(id) => validate_task_id(id),
        None => Err(CliError::usage("--task ID is required")),
    }
}

pub(crate) fn cmd_worktree(home: &Path, rest: &[String]) -> CliResult<()> {
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
    let tail: Vec<String> = rest.iter().skip(1).cloned().collect();
    match sub {
        "" | "--help" | "-h" | "help" => {
            println!("{WORKTREE_HELP}");
            Ok(())
        }
        "create" => {
            let args = parse_args(&tail, &["task", "cwd", "base"], &[])?;
            if args.help() {
                println!("{WORKTREE_HELP}");
                return Ok(());
            }
            recover_before_command(home)?;
            if !args.positionals.is_empty() {
                return Err(CliError::usage(
                    "worktree create takes no positional arguments",
                ));
            }
            let task = required_task(&args)?;
            let cwd = args
                .flag("cwd")
                .ok_or_else(|| CliError::usage("worktree create requires --cwd DIR"))?;
            let _lock = acquire_home_lock(home)?;
            let records = load_records(home)?;
            if let Some(existing) = records.iter().find(|r| r.task == task) {
                return Err(CliError::runtime(format!(
                    "task {task} already has isolation at {} (kind {}); `locus launch --isolate` reuses it, `locus worktree remove --task {task}` clears it",
                    existing.path.display(),
                    existing.kind
                )));
            }
            create_inner(home, &task, Path::new(cwd), args.flag("base"))?;
            Ok(())
        }
        "list" => {
            let args = parse_args(&tail, &[], &[])?;
            if args.help() {
                println!("{WORKTREE_HELP}");
                return Ok(());
            }
            recover_before_command(home)?;
            if !args.positionals.is_empty() {
                return Err(CliError::usage("worktree list takes no arguments"));
            }
            let records = load_records(home)?;
            if records.is_empty() {
                println!("no worktree isolation recorded");
            }
            for record in &records {
                println!("{}", status_line(home, record));
            }
            Ok(())
        }
        "status" => {
            let args = parse_args(&tail, &["task"], &[])?;
            if args.help() {
                println!("{WORKTREE_HELP}");
                return Ok(());
            }
            recover_before_command(home)?;
            if !args.positionals.is_empty() {
                return Err(CliError::usage(
                    "worktree status takes no positional arguments",
                ));
            }
            let task = required_task(&args)?;
            let records = load_records(home)?;
            let record = find_record(&records, &task)?;
            println!("{}", status_line(home, record));
            println!("  created_at: {}", record.created_at);
            if !record.subdir.is_empty() {
                println!("  subdir: {}", record.subdir);
            }
            Ok(())
        }
        "merge" => {
            let args = parse_args(&tail, &["task"], &["approve"])?;
            if args.help() {
                println!("{WORKTREE_HELP}");
                return Ok(());
            }
            recover_before_command(home)?;
            if !args.positionals.is_empty() {
                return Err(CliError::usage(
                    "worktree merge takes no positional arguments",
                ));
            }
            let task = required_task(&args)?;
            let _lock = acquire_home_lock(home)?;
            let records = load_records(home)?;
            let record = find_record(&records, &task)?.clone();
            if record.kind == "git" {
                merge_git(home, &record, args.has("approve"))
            } else {
                merge_snapshot(home, &record, args.has("approve"))
            }
        }
        "remove" => {
            let args = parse_args(&tail, &["task"], &["force"])?;
            if args.help() {
                println!("{WORKTREE_HELP}");
                return Ok(());
            }
            recover_before_command(home)?;
            if !args.positionals.is_empty() {
                return Err(CliError::usage(
                    "worktree remove takes no positional arguments",
                ));
            }
            let task = required_task(&args)?;
            let _lock = acquire_home_lock(home)?;
            let records = load_records(home)?;
            let record = find_record(&records, &task)?.clone();
            remove_isolation(home, &record, args.has("force"))
        }
        other => Err(CliError::usage(format!(
            "unknown worktree subcommand {other:?}\n\n{WORKTREE_HELP}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_id_sanitization_rejects_traversal() {
        for good in [
            "t-1",
            "task_2",
            "a.b-c",
            "A9",
            "COM0",
            "COM10",
            "console",
            "auxiliary",
        ] {
            assert!(validate_task_id(good).is_ok(), "{good}");
        }
        for bad in [
            "../evil",
            "..",
            ".",
            "a/b",
            "a\\b",
            "/abs",
            "-x",
            ".hidden",
            "a..b",
            "a.",
            "a.lock",
            "",
            "sp ace",
            "semi;colon",
            // Nama reserved Windows (case-insensitive, stem sebelum '.').
            "CON",
            "con",
            "con.txt",
            "PRN",
            "AUX",
            "NUL",
            "COM1",
            "com9.txt",
            "LPT1",
            "lpt9",
        ] {
            assert!(validate_task_id(bad).is_err(), "{bad:?} accepted");
        }
        assert!(validate_task_id(&"x".repeat(65)).is_err());
    }

    #[test]
    fn hash_file_streams_across_chunks() {
        // Lebih besar dari buffer hash (64 KiB) dan bukan kelipatan
        // blok SHA-256 (64 byte): hasil streaming wajib sama dengan
        // hash sekali jalan.
        let data: Vec<u8> = (0..200_003u32).map(|i| (i % 251) as u8).collect();
        let path = std::env::temp_dir().join(format!("locus-hash-test-{}", std::process::id()));
        std::fs::write(&path, &data).unwrap();
        let streamed = hash_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(streamed, sha256_hex(&data));
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
