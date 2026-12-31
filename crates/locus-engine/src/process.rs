//! Process management: spawn in its own session/process group (unix),
//! bounded output capture, timeout that kills the whole group and reaps
//! the child. Zero dormant processes: every path through
//! [`run_command_spec`] `wait()`s the child.
//!
//! Parent-death cleanup (QA-REL-02/AG-09): if locus itself dies
//! (SIGTERM/SIGKILL/crash) while a worker is active, the worker must not
//! be orphaned. On unix the spawned child gets two guards in `pre_exec`:
//! 1. Linux only: `prctl(PR_SET_PDEATHSIG, SIGKILL)` so the kernel kills
//!    the direct child when the spawning thread dies, plus a `getppid`
//!    re-check closing the race where the parent died before `prctl`.
//! 2. All unix (incl. macOS, which has no PDEATHSIG): a tiny watchdog
//!    process forked into the child's session/group. It polls every
//!    100 ms; if locus or the group leader dies, it SIGKILLs the whole
//!    group (engine + grandchildren) and exits. It closes inherited fds
//!    so it never holds the output pipes open. The watchdog lives only
//!    as long as the worker — it is not a dormant process.
//!
//! Windows has neither mechanism here: parent death can orphan the
//! child there (best-effort, documented; a Job Object would be needed).
//! Note PDEATHSIG fires on death of the *spawning thread*, so spawn
//! from a long-lived thread.
//!
//! No external crates: libc functions are declared directly (linked by
//! default on unix targets) instead of depending on the `libc` crate.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use crate::{CommandSpec, PROMPT_FILE_PLACEHOLDER};

#[cfg(unix)]
mod sys {
    extern "C" {
        pub fn setsid() -> i32;
        pub fn kill(pid: i32, sig: i32) -> i32;
        pub fn getpid() -> i32;
        pub fn getppid() -> i32;
        pub fn fork() -> i32;
        pub fn close(fd: i32) -> i32;
        pub fn _exit(status: i32) -> !;
        pub fn signal(sig: i32, handler: usize) -> usize;
        pub fn nanosleep(req: *const Timespec, rem: *mut Timespec) -> i32;
        pub fn sysconf(name: i32) -> i64;
        #[cfg(target_os = "linux")]
        pub fn prctl(option: i32, arg2: u64, arg3: u64, arg4: u64, arg5: u64) -> i32;
        #[cfg(target_os = "linux")]
        pub fn __errno_location() -> *mut i32;
        #[cfg(target_os = "macos")]
        pub fn __error() -> *mut i32;
    }
    #[repr(C)]
    pub struct Timespec {
        pub tv_sec: i64,
        pub tv_nsec: i64,
    }
    pub const SIGTERM: i32 = 15;
    pub const SIGKILL: i32 = 9;
    pub const ESRCH: i32 = 3;
    #[cfg(target_os = "linux")]
    pub const PR_SET_PDEATHSIG: i32 = 1;
    // _SC_OPEN_MAX: 4 on Linux/glibc, 5 on macOS/BSD.
    #[cfg(target_os = "linux")]
    pub const SC_OPEN_MAX: i32 = 4;
    #[cfg(not(target_os = "linux"))]
    pub const SC_OPEN_MAX: i32 = 5;

    pub fn errno() -> i32 {
        #[cfg(target_os = "linux")]
        // SAFETY: thread-local errno pointer from libc.
        unsafe {
            *__errno_location()
        }
        #[cfg(target_os = "macos")]
        // SAFETY: thread-local errno pointer from libc.
        unsafe {
            *__error()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            ESRCH // other unix: treat any kill failure as "gone"
        }
    }
}

/// Captured result of a finished (or timed-out-and-killed) process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub pid: u32,
    /// Exit code; `None` if terminated by signal / timed out.
    pub status_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub timed_out: bool,
    /// True if a [`CancelToken`] cancelled the run (group terminated
    /// the same way as on timeout). `pid == 0` means the token was
    /// already cancelled before spawn and nothing was started.
    pub cancelled: bool,
    /// True if a pipe stayed open past the post-exit grace period (e.g. a
    /// grandchild inherited stdout); captured bytes may be incomplete.
    pub output_incomplete: bool,
    /// True if writing `stdin_data` (the prompt) failed — the engine
    /// may never have received it, so exit 0 is not success.
    pub stdin_failed: bool,
}

impl ProcessOutput {
    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
    pub fn success(&self) -> bool {
        !self.timed_out && !self.cancelled && !self.stdin_failed && self.status_code == Some(0)
    }
}

/// Upper bound for a single run's timeout (QA-REV-06). A caller
/// passing `Duration::from_secs(u64::MAX)` used to panic on
/// `Instant::now() + timeout` *after* spawn, orphaning the child.
/// Timeouts above this are clamped, never overflow.
pub const MAX_RUN_TIMEOUT: Duration = Duration::from_secs(86_400);

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub timeout: Duration,
    /// Per-stream capture cap in bytes; excess is drained and discarded
    /// (so the child never blocks on a full pipe) and flagged truncated.
    pub max_output_bytes: usize,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            max_output_bytes: 1024 * 1024,
        }
    }
}

/// Cooperative cancellation for [`run_command_spec_with_cancel`]:
/// clone it, hand one clone to another thread, call [`CancelToken::cancel`]
/// there; the run terminates the whole process group (SIGTERM, grace,
/// SIGKILL) exactly like a timeout and returns `cancelled: true`.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

// ---------------------------------------------------------- program lookup
//
// One resolution rule for every binary locus locates or spawns by
// bare name (engine probe, engine run, CLI doctor/`gh`): the old
// copies hardcoded `["", ".exe", ".bat", ".cmd"]` on Windows,
// ignoring PATHEXT order, missing `.com`, and trying the bare
// extensionless name first (not executable on Windows). Bare-name
// spawn relied on CreateProcess, which appends only `.exe`, so an
// npm-style `codex.cmd` shim that probe found could not be run.

/// Default PATHEXT when the variable is unset/empty/all-invalid:
/// the Windows default order.
pub const DEFAULT_PATHEXT: &[&str] = &[".com", ".exe", ".bat", ".cmd"];

/// Parse a PATHEXT value (`;`-separated): trim, ensure a leading
/// dot, lowercase, drop empties and case-insensitive duplicates,
/// keep the given order. Unset/empty/no valid entry falls back
/// to [`DEFAULT_PATHEXT`].
pub fn parse_pathext(raw: Option<&str>) -> Vec<String> {
    let mut exts: Vec<String> = Vec::new();
    if let Some(raw) = raw {
        for part in raw.split(';') {
            let part = part.trim().trim_start_matches('.');
            if part.is_empty() || part.contains(['/', '\\', ';']) {
                continue;
            }
            let ext = format!(".{}", part.to_ascii_lowercase());
            if !exts.contains(&ext) {
                exts.push(ext);
            }
        }
    }
    if exts.is_empty() {
        exts = DEFAULT_PATHEXT.iter().map(|e| e.to_string()).collect();
    }
    exts
}

/// File names to try for `name`, in order. Windows: a name that
/// already carries an extension is tried as-is first, then with
/// each PATHEXT extension appended; a bare name only with PATHEXT
/// extensions appended (an extensionless file is not executable
/// on Windows). Non-Windows: the name as-is.
pub fn candidate_names(name: &str, pathext: &[String], windows: bool) -> Vec<String> {
    if !windows {
        return vec![name.to_string()];
    }
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let has_ext = base.rfind('.').is_some_and(|i| i > 0 && i + 1 < base.len());
    let mut names = Vec::new();
    if has_ext {
        names.push(name.to_string());
    }
    names.extend(pathext.iter().map(|ext| format!("{name}{ext}")));
    names
}

/// Find `name` in a PATH value. Directory order is primary,
/// PATHEXT order secondary (Windows/cmd search order). Empty
/// PATH entries are skipped, NOT treated as the current
/// directory: cmd/CreateProcess search cwd implicitly, which is
/// a classic planted-binary risk, and `which`/probe results
/// should mean "on PATH". An explicit `.` entry in PATH is still
/// honored (the user configured it). Pure apart from the
/// `is_executable` probe, so Windows semantics are unit-testable
/// on any host.
pub fn find_in_path(
    name: &str,
    path_var: &OsStr,
    pathext: Option<&str>,
    windows: bool,
    is_executable: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let names = candidate_names(name, &parse_pathext(pathext), windows);
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue; // empty entry != cwd, see above
        }
        for cand_name in &names {
            let cand = dir.join(cand_name);
            if is_executable(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// Is `p` a file we could execute? Unix: regular file with any
/// execute bit. Elsewhere: regular file (extension decides).
pub fn is_executable_file(p: &Path) -> bool {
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

/// Resolve a program name against this process's PATH/PATHEXT.
/// A name containing a path separator is checked as-is; a bare
/// name is searched with [`find_in_path`].
pub fn resolve_program(name: &str) -> Option<PathBuf> {
    let windows = cfg!(windows);
    if name.contains('/') || (windows && name.contains('\\')) {
        let p = PathBuf::from(name);
        return is_executable_file(&p).then_some(p);
    }
    let path_var = std::env::var_os("PATH")?;
    let pathext = std::env::var("PATHEXT").ok();
    find_in_path(name, &path_var, pathext.as_deref(), windows, is_executable_file)
}

/// Program to actually hand to `Command::new` for a spec. On
/// Windows a bare name is PATHEXT-resolved first (CreateProcess
/// alone would miss `.bat`/`.cmd`/`.com` shims); a resolved
/// `.bat`/`.cmd` path needs no manual `cmd /C` — std (>= 1.77.2,
/// CVE-2024-24576 fix) wraps batch files itself with correct
/// quoting, and hand-wrapping would break argument escaping.
/// Spec-env PATH/PATHEXT overrides win over this process's, so
/// resolution matches the child's environment. If resolution
/// finds nothing, the original name is kept: the OS error (and
/// CreateProcess's cwd `.exe` search) stays exactly as before.
fn program_for_spawn(spec: &CommandSpec) -> String {
    if !cfg!(windows)
        || spec.program.contains('/')
        || spec.program.contains('\\')
    {
        return spec.program.clone();
    }
    let env_get = |key: &str| {
        spec.env
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
    };
    let path_var = env_get("PATH")
        .map(Into::into)
        .or_else(|| std::env::var_os("PATH"));
    let Some(path_var) = path_var else {
        return spec.program.clone();
    };
    let pathext = env_get("PATHEXT").or_else(|| std::env::var("PATHEXT").ok());
    find_in_path(
        &spec.program,
        &path_var,
        pathext.as_deref(),
        true,
        is_executable_file,
    )
    .map(|p| p.to_string_lossy().into_owned())
    .unwrap_or_else(|| spec.program.clone())
}

/// File prompt sementara hasil materialisasi
/// [`CommandSpec::prompt_file`]: dihapus saat guard drop (run
/// selesai, gagal spawn, timeout, cancel — semua jalur
/// [`run_command_spec`] / [`run_command_spec_interactive`]).
/// Locus yang mati SIGKILL tidak menjalankan Drop: file 0600 bisa
/// tertinggal di temp dir (sisa risiko tercatat di CommandSpec).
struct PromptFileGuard {
    path: PathBuf,
}

impl Drop for PromptFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Tulis `prompt_file` ke tempfile 0600 (unix; create_new supaya
/// file yang ditanam pihak lain di temp dir bersama tidak pernah
/// dipakai/ditimpa) dan ganti [`PROMPT_FILE_PLACEHOLDER`] di args
/// dengan path-nya. Tanpa prompt_file, spec dipinjam apa adanya —
/// tapi placeholder yatim di args ditolak, sama seperti
/// prompt_file tanpa placeholder (isi prompt tidak akan sampai
/// ke engine; gagal keras lebih baik daripada diam-diam hilang).
fn materialize_prompt_file<'a>(
    spec: &'a CommandSpec,
) -> io::Result<(Cow<'a, CommandSpec>, Option<PromptFileGuard>)> {
    let has_placeholder = spec
        .args
        .iter()
        .any(|a| a.contains(PROMPT_FILE_PLACEHOLDER));
    let Some(contents) = &spec.prompt_file else {
        if has_placeholder {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "args contain {locus_prompt_file} but prompt_file is None",
            ));
        }
        return Ok((Cow::Borrowed(spec), None));
    };
    if !has_placeholder {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "prompt_file set but no {locus_prompt_file} placeholder in args",
        ));
    }
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let base = std::env::temp_dir();
    let mut file = None;
    let mut path = PathBuf::new();
    for _ in 0..16 {
        let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        path = base.join(format!(
            "locus-prompt-{}-{seq}-{nanos}.md",
            std::process::id()
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(f) => {
                file = Some(f);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let mut file = file.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create a unique prompt temp file",
        )
    })?;
    // Guard sejak file ada: kegagalan tulis di bawah tetap menghapus.
    let guard = PromptFileGuard { path: path.clone() };
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    drop(file);
    let path_str = path.to_string_lossy().into_owned();
    let mut owned = spec.clone();
    owned.prompt_file = None; // sudah termaterialisasi; spawn tidak mengulang
    for arg in &mut owned.args {
        if arg.contains(PROMPT_FILE_PLACEHOLDER) {
            *arg = arg.replace(PROMPT_FILE_PLACEHOLDER, &path_str);
        }
    }
    Ok((Cow::Owned(owned), Some(guard)))
}

/// Spawn a spec directly (no wrapping shell, so a native TUI keeps its
/// terminal when the caller inherits stdio itself). This helper pipes
/// stdout/stderr; stdin is piped and fed from `spec.stdin_data` on a
/// writer thread when set, otherwise nulled — it is for
/// headless/probe runs, NOT for interactive sessions. A spec with
/// `prompt_file` is refused here (cleanup needs a run-to-completion
/// owner): use [`run_command_spec`]. On unix the child calls `setsid`, becoming a
/// session/group leader so the whole tree can be killed by group, and
/// parent-death cleanup is armed (see module docs): if locus dies, the
/// group is killed; if the leader exits, leftover group members are
/// killed by the watchdog (zero-dormant policy — a helper that must
/// outlive the engine has to `setsid` itself away).
pub fn spawn_command_spec(spec: &CommandSpec) -> io::Result<Child> {
    Ok(spawn_inner(spec, false, spec.env_clear)?.0)
}

/// Like [`spawn_command_spec`] but stdin/stdout/stderr are inherited
/// (the terminal), for interactive engine sessions (QA-REV-01). The
/// parent-death guards are identical: own session/group via `setsid`,
/// Linux `PR_SET_PDEATHSIG`, and the watchdog that SIGKILLs the whole
/// group if locus dies — an interactive engine can no longer outlive
/// a `kill -9`'d locus as an orphan holding no worker slot.
///
/// Trade-off of `setsid`: the child keeps the inherited stdio *fds*
/// (a TUI reads/writes the terminal through them) but has no
/// controlling terminal, so terminal-generated signals (Ctrl-C,
/// resize, Ctrl-Z) are delivered to locus's foreground group, not the
/// engine's. [`run_command_spec_interactive`] forwards those signals
/// to the engine group while it waits.
pub fn spawn_command_spec_inherited(spec: &CommandSpec) -> io::Result<Child> {
    Ok(spawn_inner(spec, true, spec.env_clear)?.0)
}

fn spawn_inner(
    spec: &CommandSpec,
    inherit_stdio: bool,
    env_clear: bool,
) -> io::Result<(Child, Option<thread::JoinHandle<io::Result<()>>>)> {
    // Config-supplied env must not silently become a malformed
    // environment ("BAD=KEY=v") or fail deep inside spawn.
    for (key, value) in &spec.env {
        if key.is_empty() || key.contains('=') || key.contains('\0') || value.contains('\0') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid env entry for key {key:?}"),
            ));
        }
    }
    if spec.program.is_empty() || spec.program.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty or NUL-containing program",
        ));
    }
    if spec.prompt_file.is_some() {
        // File prompt harus hidup selama run dan dihapus sesudahnya;
        // spawn lepas tidak punya pemilik cleanup itu.
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "prompt_file spec must run via run_command_spec (temp file cleanup)",
        ));
    }
    if inherit_stdio && spec.stdin_data.is_some() {
        // Stdin terminal vs pipe data tidak bisa dua-duanya; menolak
        // lebih jujur daripada membuang prompt diam-diam.
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "stdin_data cannot be combined with inherited (interactive) stdio",
        ));
    }
    let mut cmd = Command::new(program_for_spawn(spec));
    if env_clear {
        // Probe terisolasi: hanya env di spec yang diteruskan,
        // sisanya (API key, config project, dll.) tidak bocor ke
        // subprocess --version/--help.
        cmd.env_clear();
    }
    cmd.args(&spec.args).envs(spec.env.iter().cloned());
    if inherit_stdio {
        cmd.stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
    } else if spec.stdin_data.is_some() {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    }
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: getpid is a plain libc call.
        let parent_pid = unsafe { sys::getpid() };
        // SAFETY: everything in the closure is async-signal-safe libc
        // calls on captured integers; no allocation, no Rust state.
        // Runs in the forked child before exec.
        unsafe {
            cmd.pre_exec(move || {
                if sys::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                let engine_pid = sys::getpid();
                #[cfg(target_os = "linux")]
                {
                    // Die with the spawning thread (SIGTERM/SIGKILL/
                    // crash of locus all count). Fail the spawn if the
                    // guarantee cannot be armed.
                    if sys::prctl(sys::PR_SET_PDEATHSIG, sys::SIGKILL as u64, 0, 0, 0) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    // Classic race: parent died between fork and prctl,
                    // so PDEATHSIG will never fire — we are already an
                    // orphan; exit instead of running unsupervised.
                    if sys::getppid() != parent_pid {
                        sys::_exit(127);
                    }
                }
                // Watchdog: covers grandchildren (PDEATHSIG only reaches
                // the direct child and is cleared by fork) and unix
                // without PDEATHSIG (macOS). Forked into the new
                // session/group, so group kills reach it too.
                match sys::fork() {
                    -1 => Err(io::Error::last_os_error()),
                    0 => {
                        // Watchdog. Restore default SIGTERM (locus may
                        // ignore it; the group TERM must reach us).
                        sys::signal(sys::SIGTERM, 0); // SIG_DFL
                        // Close inherited fds (output pipes, DB, ...) so
                        // readers see EOF when the engine exits.
                        let mut max_fd = sys::sysconf(sys::SC_OPEN_MAX);
                        if !(3..=1_048_576).contains(&max_fd) {
                            max_fd = 8192;
                        }
                        let mut fd = 3;
                        while fd < max_fd as i32 {
                            sys::close(fd);
                            fd += 1;
                        }
                        let tick = sys::Timespec {
                            tv_sec: 0,
                            tv_nsec: 100_000_000,
                        };
                        loop {
                            let leader_gone = sys::getppid() != engine_pid;
                            let locus_gone = sys::kill(parent_pid, 0) == -1
                                && sys::errno() == sys::ESRCH;
                            if leader_gone || locus_gone {
                                // Whole group: engine + grandchildren
                                // (+ ourselves). A grandchild that
                                // setsid'd away is out of reach.
                                sys::kill(-engine_pid, sys::SIGKILL);
                                sys::_exit(0);
                            }
                            sys::nanosleep(&tick, std::ptr::null_mut());
                        }
                    }
                    _ => Ok(()), // engine: proceed to exec
                }
            });
        }
    }
    let mut child = cmd.spawn()?;
    let mut stdin_writer = None;
    if let Some(data) = &spec.stdin_data {
        // Tulis di thread terpisah: prompt besar (> buffer pipe)
        // plus output besar bersamaan akan deadlock bila ditulis
        // sinkron sebelum reader stdout/stderr jalan. Thread
        // menutup stdin setelah selesai (EOF = akhir turn untuk
        // agy stream-json / codex exec -). Anak yang keluar lebih
        // dulu memberi BrokenPipe — bukan error run.
        if let Some(mut stdin) = child.stdin.take() {
            let data = data.clone();
            stdin_writer = Some(thread::spawn(move || {
                let result = stdin
                    .write_all(data.as_bytes())
                    .and_then(|()| stdin.flush());
                // drop(stdin): EOF.
                result
            }));
        }
    }
    Ok((child, stdin_writer))
}

/// Signal the process group led by `pid` (unix). Returns true if the
/// group existed. The leader may already be reaped; leftover members
/// keep the group alive under the same id.
fn signal_group(pid: u32, hard: bool) -> bool {
    if pid == 0 {
        return false; // kill(0, ..) would target our own group
    }
    #[cfg(unix)]
    {
        let sig = if hard { sys::SIGKILL } else { sys::SIGTERM };
        // SAFETY: plain libc call; negative pid targets the group whose
        // leader is/was the setsid'd child.
        unsafe { sys::kill(-(pid as i32), sig) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, hard);
        false
    }
}

fn group_exists(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 performs existence/permission check only.
        unsafe { sys::kill(-(pid as i32), 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Kill the child's whole process group (unix: negative pid). Falls back
/// to killing just the child elsewhere / if the group is already gone.
pub fn kill_process_group(child: &mut Child, hard: bool) {
    if !signal_group(child.id(), hard) {
        let _ = child.kill();
    }
}

/// Is a process with this pid still alive? (unix: `kill(pid, 0)` plus a
/// `/proc` cross-check on Linux; elsewhere always `false` = unknown→gone
/// is NOT claimed, see note). Used by tests to prove reaping.
pub fn process_exists(pid: u32) -> bool {
    if pid == 0 {
        return false; // kill(0, 0) checks our own group, not a process
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 performs existence/permission check only.
        if unsafe { sys::kill(pid as i32, 0) } == 0 {
            return true;
        }
        // EPERM would also be -1; /proc disambiguates on Linux.
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn spawn_reader<R: Read + Send + 'static>(
    mut reader: R,
    cap: usize,
    is_stdout: bool,
    tx: mpsc::Sender<(bool, Vec<u8>, bool)>,
) {
    thread::spawn(move || {
        let mut kept: Vec<u8> = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if kept.len() < cap {
                        let take = (cap - kept.len()).min(n);
                        kept.extend_from_slice(&buf[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true; // drain & discard beyond cap
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send((is_stdout, kept, truncated));
    });
}

/// Run a spec to completion or timeout. On timeout: SIGTERM to the group,
/// short grace, SIGKILL to the group, then `wait()` (reap). The child is
/// reaped on every path — no zombies, no dormant group members that obey
/// SIGKILL.
pub fn run_command_spec(spec: &CommandSpec, opts: &RunOptions) -> io::Result<ProcessOutput> {
    run_inner(spec, opts, None, false)
}

/// Like [`run_command_spec`], but another thread can cancel the run via
/// `token` (checked every poll tick, ~5 ms): the group gets SIGTERM,
/// a short grace, then SIGKILL, and the output has `cancelled: true`.
/// A token cancelled before spawn starts nothing (`pid == 0`).
pub fn run_command_spec_with_cancel(
    spec: &CommandSpec,
    opts: &RunOptions,
    token: &CancelToken,
) -> io::Result<ProcessOutput> {
    run_inner(spec, opts, Some(token), false)
}

/// Like [`run_command_spec`], but the child environment is cleared
/// first: only `spec.env` is passed, nothing is inherited. For
/// engine probing (`--version`/`--help`), where inheriting the
/// invoker's full environment would hand API keys and project
/// config to a mere capability check; the caller sets `spec.cwd`
/// to a neutral directory and `spec.env` to an allowlist. Actual
/// engine runs keep using [`run_command_spec`] (cwd/env intact).
pub fn run_command_spec_isolated(
    spec: &CommandSpec,
    opts: &RunOptions,
) -> io::Result<ProcessOutput> {
    run_inner(spec, opts, None, true)
}

fn run_inner(
    spec: &CommandSpec,
    opts: &RunOptions,
    cancel: Option<&CancelToken>,
    env_clear: bool,
) -> io::Result<ProcessOutput> {
    if cancel.is_some_and(|t| t.is_cancelled()) {
        return Ok(ProcessOutput {
            pid: 0,
            status_code: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            timed_out: false,
            cancelled: true,
            output_incomplete: false,
            stdin_failed: false,
        });
    }
    // Materialisasi prompt_file (tempfile 0600 + substitusi
    // placeholder); guard hidup sampai fungsi kembali di jalur
    // mana pun, jadi file terhapus setelah sukses/gagal/timeout.
    let (spec, _prompt_file_guard) = materialize_prompt_file(spec)?;
    let spec = &*spec;
    let (mut child, stdin_writer) = spawn_inner(spec, false, env_clear || spec.env_clear)?;
    let pid = child.id();
    let (tx, rx) = mpsc::channel::<(bool, Vec<u8>, bool)>();
    let mut readers = 0usize;
    if let Some(out) = child.stdout.take() {
        spawn_reader(out, opts.max_output_bytes, true, tx.clone());
        readers += 1;
    }
    if let Some(err) = child.stderr.take() {
        spawn_reader(err, opts.max_output_bytes, false, tx.clone());
        readers += 1;
    }
    drop(tx);

    // Clamp + checked_add (QA-REV-06): no timeout value, however
    // absurd, may panic after the child has spawned.
    let deadline = Instant::now()
        .checked_add(opts.timeout.min(MAX_RUN_TIMEOUT))
        .unwrap_or_else(|| Instant::now() + MAX_RUN_TIMEOUT);
    let mut timed_out = false;
    let mut cancelled = false;
    let status = 'outer: loop {
        match child.try_wait()? {
            Some(s) => break s,
            None => {
                if cancel.is_some_and(|t| t.is_cancelled()) {
                    cancelled = true;
                }
                if cancelled || Instant::now() >= deadline {
                    timed_out = !cancelled;
                    kill_process_group(&mut child, false);
                    let grace_end = Instant::now() + Duration::from_millis(300);
                    loop {
                        match child.try_wait()? {
                            Some(s) => break 'outer s,
                            None if Instant::now() >= grace_end => {
                                kill_process_group(&mut child, true);
                                break 'outer child.wait()?; // reap
                            }
                            None => thread::sleep(Duration::from_millis(5)),
                        }
                    }
                } else {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
    };
    // Ensure reaped even on the normal path (try_wait already reaps, this
    // is a no-op then) — explicit for the zero-dormant guarantee.
    let _ = child.wait();

    if timed_out || cancelled {
        // The leader may have died on SIGTERM during the grace period
        // while a grandchild ignored it; SIGKILL the leftover group
        // unconditionally so a timeout never leaves orphans.
        signal_group(pid, true);
    }

    #[derive(Default)]
    struct Collected {
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        stdout_truncated: bool,
        stderr_truncated: bool,
        received: usize,
    }
    fn collect(
        rx: &mpsc::Receiver<(bool, Vec<u8>, bool)>,
        readers: usize,
        wait: Duration,
        into: &mut Collected,
    ) {
        let deadline = Instant::now() + wait;
        while into.received < readers {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left) {
                Ok((true, data, trunc)) => {
                    into.stdout = data;
                    into.stdout_truncated = trunc;
                    into.received += 1;
                }
                Ok((false, data, trunc)) => {
                    into.stderr = data;
                    into.stderr_truncated = trunc;
                    into.received += 1;
                }
                Err(_) => break,
            }
        }
    }

    let mut got = Collected::default();
    collect(&rx, readers, Duration::from_millis(500), &mut got);
    // Zero dormant processes also after a NORMAL exit: a grandchild
    // left in the group (holding a pipe open, or with output detached)
    // is terminated, then killed if it ignores SIGTERM. A grandchild
    // that called setsid itself has left the group and is out of reach.
    if got.received < readers || group_exists(pid) {
        signal_group(pid, false);
        collect(&rx, readers, Duration::from_millis(300), &mut got);
        if got.received < readers || group_exists(pid) {
            signal_group(pid, true);
            collect(&rx, readers, Duration::from_millis(300), &mut got);
        }
    }

    let stdin_failed = match stdin_writer {
        Some(handle) => !matches!(handle.join(), Ok(Ok(()))),
        None => false,
    };
    if stdin_failed {
        got.stderr.extend_from_slice(
            b"\n[locus: stdin prompt delivery failed; engine may not have received the full prompt]\n",
        );
    }
    Ok(ProcessOutput {
        pid,
        stdin_failed,
        status_code: status.code(),
        stdout: got.stdout,
        stderr: got.stderr,
        stdout_truncated: got.stdout_truncated,
        stderr_truncated: got.stderr_truncated,
        timed_out,
        cancelled,
        output_incomplete: got.received < readers,
    })
}

/// Spawn interactive (inherited stdio, same parent-death guards as
/// headless — QA-REV-01) and wait for exit. Leftover group members
/// after a normal exit are terminated/killed (zero-dormant policy,
/// same as [`run_command_spec`]); the watchdog does the same if the
/// leader dies first. Terminal signals locus receives while waiting
/// (SIGINT/SIGQUIT/SIGTERM/SIGWINCH/SIGTSTP/SIGCONT) are forwarded to
/// the engine group, since `setsid` moved the engine out of the
/// terminal's foreground group; a second SIGTERM hard-kills the group.
/// Spawn from a long-lived thread (PDEATHSIG is per-thread).
pub fn run_command_spec_interactive(spec: &CommandSpec) -> io::Result<ExitStatus> {
    // prompt_file tetap didukung (file hidup selama sesi, dihapus
    // setelah exit); stdin_data ditolak spawn_inner karena stdin
    // interaktif milik terminal.
    let (spec, _prompt_file_guard) = materialize_prompt_file(spec)?;
    let mut child = spawn_command_spec_inherited(&spec)?;
    let pid = child.id();
    #[cfg(unix)]
    let _forwarding = signal_forward::install(pid);
    let status = child.wait();
    #[cfg(unix)]
    drop(_forwarding);
    let status = status?;
    if group_exists(pid) {
        signal_group(pid, false);
        thread::sleep(Duration::from_millis(300));
        if group_exists(pid) {
            signal_group(pid, true);
        }
    }
    Ok(status)
}

/// Forward terminal signals to the interactive child's group.
/// One interactive run per process at a time gets forwarding (the
/// handler needs the pgid in a static); a concurrent second run
/// simply doesn't forward — its parent-death guards still apply.
#[cfg(unix)]
mod signal_forward {
    use super::sys;
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

    static PGID: AtomicI32 = AtomicI32::new(0);
    static TERM_COUNT: AtomicUsize = AtomicUsize::new(0);

    const SIGINT: i32 = 2;
    const SIGQUIT: i32 = 3;
    #[cfg(target_os = "macos")]
    const SIGTSTP: i32 = 18;
    #[cfg(not(target_os = "macos"))]
    const SIGTSTP: i32 = 20;
    // Nomor sinyal beda Linux vs macOS (SIGTSTP di atas juga):
    // Linux SIGCONT=18/SIGSTOP=19, macOS SIGCONT=19/SIGSTOP=17.
    #[cfg(target_os = "macos")]
    const SIGCONT: i32 = 19;
    #[cfg(not(target_os = "macos"))]
    const SIGCONT: i32 = 18;
    #[cfg(target_os = "macos")]
    const SIGSTOP: i32 = 17;
    #[cfg(not(target_os = "macos"))]
    const SIGSTOP: i32 = 19;
    const SIGWINCH: i32 = 28;
    const SIG_IGN: usize = 1;

    extern "C" fn handler(sig: i32) {
        let pgid = PGID.load(Ordering::SeqCst);
        if pgid <= 0 {
            return;
        }
        // Async-signal-safe only: kill() on captured integers.
        unsafe {
            if sig == sys::SIGTERM && TERM_COUNT.fetch_add(1, Ordering::SeqCst) >= 1 {
                sys::kill(-pgid, sys::SIGKILL);
            } else if sig == SIGTSTP {
                sys::kill(-pgid, SIGTSTP);
                sys::kill(sys::getpid(), SIGSTOP);
            } else {
                sys::kill(-pgid, sig);
            }
        }
    }

    pub struct Guard {
        installed: Vec<(i32, usize)>,
        active: bool,
    }

    pub fn install(pid: u32) -> Guard {
        if PGID
            .compare_exchange(0, pid as i32, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Guard {
                installed: Vec::new(),
                active: false,
            };
        }
        TERM_COUNT.store(0, Ordering::SeqCst);
        let mut installed = Vec::new();
        for sig in [SIGINT, SIGQUIT, sys::SIGTERM, SIGWINCH, SIGTSTP, SIGCONT] {
            // SAFETY: plain libc call; handler is async-signal-safe.
            let old = unsafe { sys::signal(sig, handler as *const () as usize) };
            if old == SIG_IGN {
                // Caller deliberately ignores this signal; keep it so.
                unsafe { sys::signal(sig, SIG_IGN) };
            } else {
                installed.push((sig, old));
            }
        }
        Guard {
            installed,
            active: true,
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            if !self.active {
                return;
            }
            for (sig, old) in self.installed.drain(..) {
                // SAFETY: restoring the disposition we replaced.
                unsafe { sys::signal(sig, old) };
            }
            PGID.store(0, Ordering::SeqCst);
        }
    }
}

/// Convenience: run `program args...` with the same guarantees.
/// Inherits the invoker's cwd and full environment — for tools
/// that need the project context (e.g. `gh`), NOT for engine
/// probing (see [`run_command_spec_isolated`]).
pub fn run_program(
    program: &str,
    args: &[&str],
    opts: &RunOptions,
) -> io::Result<ProcessOutput> {
    let spec = CommandSpec {
        program: program.to_string(),
        args: args.iter().map(|s| s.to_string()).collect(),
        env: Vec::new(),
        cwd: None,
        notes: Vec::new(),
        env_clear: false,
        stdin_data: None,
        prompt_file: None,
    };
    run_command_spec(&spec, opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "locus-engine-pathext-{}-{tag}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &Path, name: &str) {
        std::fs::write(dir.join(name), b"").unwrap();
    }

    /// Windows semantics simulated on any host: a plain file
    /// counts as executable (extension decides on Windows).
    fn find_win(name: &str, dirs: &[PathBuf], pathext: Option<&str>) -> Option<PathBuf> {
        let path_var = std::env::join_paths(dirs).unwrap();
        find_in_path(name, &path_var, pathext, true, |p| p.is_file())
    }

    #[test]
    fn pathext_parse_order_dedup_case_and_default() {
        assert_eq!(parse_pathext(None), [".com", ".exe", ".bat", ".cmd"]);
        assert_eq!(parse_pathext(Some("")), [".com", ".exe", ".bat", ".cmd"]);
        assert_eq!(parse_pathext(Some(" ; . ; ")), [".com", ".exe", ".bat", ".cmd"]);
        // Urutan dipertahankan, titik ditambah, dedup case-insensitive.
        assert_eq!(
            parse_pathext(Some(".EXE;bat;.exe; .Cmd ;COM")),
            [".exe", ".bat", ".cmd", ".com"]
        );
        assert_eq!(parse_pathext(Some("ps1")), [".ps1"]);
    }

    #[test]
    fn pathext_order_honored_and_com_found() {
        let dir = temp_dir("order");
        touch(&dir, "tool.exe");
        touch(&dir, "tool.bat");
        touch(&dir, "tool.com");
        // Default .COM;.EXE;.BAT;.CMD: .com menang.
        assert_eq!(
            find_win("tool", std::slice::from_ref(&dir), None),
            Some(dir.join("tool.com"))
        );
        // PATHEXT eksplisit membalik pemenang.
        assert_eq!(
            find_win("tool", std::slice::from_ref(&dir), Some(".BAT;.EXE")),
            Some(dir.join("tool.bat"))
        );
        assert_eq!(
            find_win("tool", std::slice::from_ref(&dir), Some(".EXE;.BAT")),
            Some(dir.join("tool.exe"))
        );
        // Ekstensi di luar PATHEXT tidak dicoba.
        assert_eq!(find_win("tool", &[dir], Some(".PS1")), None);
    }

    #[test]
    fn pathext_dir_order_is_primary() {
        let first = temp_dir("dir-first");
        let second = temp_dir("dir-second");
        touch(&first, "tool.bat");
        touch(&second, "tool.exe");
        // .exe lebih dulu di PATHEXT, tapi direktori pertama menang.
        assert_eq!(
            find_win("tool", &[first.clone(), second], Some(".EXE;.BAT")),
            Some(first.join("tool.bat"))
        );
    }

    #[test]
    fn pathext_explicit_extension_and_bare_name() {
        let dir = temp_dir("explicit");
        touch(&dir, "tool.exe");
        touch(&dir, "tool.exe.bat");
        touch(&dir, "bare");
        // Nama ber-ekstensi: apa adanya dulu, bukan tool.exe.bat.
        assert_eq!(
            find_win("tool.exe", std::slice::from_ref(&dir), None),
            Some(dir.join("tool.exe"))
        );
        // Tanpa file apa-adanya, ekstensi PATHEXT tetap ditambahkan.
        std::fs::remove_file(dir.join("tool.exe")).unwrap();
        assert_eq!(
            find_win("tool.exe", std::slice::from_ref(&dir), None),
            Some(dir.join("tool.exe.bat"))
        );
        // File tanpa ekstensi tidak executable di Windows.
        assert_eq!(find_win("bare", &[dir], None), None);
    }

    #[test]
    fn pathext_empty_path_entry_is_not_cwd() {
        let dir = temp_dir("empty-entry");
        touch(&dir, "tool.exe");
        let sep = if cfg!(windows) { ";" } else { ":" };
        // Entri kosong di depan dilewati; hasil tetap dari dir nyata.
        let path_var = std::ffi::OsString::from(format!("{sep}{}", dir.display()));
        assert_eq!(
            find_in_path("tool", &path_var, None, true, |p| p.is_file()),
            Some(dir.join("tool.exe"))
        );
        // PATH hanya entri kosong: tidak mencari cwd.
        assert_eq!(
            find_in_path("tool", OsStr::new(sep), None, true, |p| p.is_file()),
            None
        );
    }

    #[test]
    fn find_in_path_unix_bare_name_only() {
        let dir = temp_dir("unix");
        touch(&dir, "tool.exe");
        let path_var = std::env::join_paths([&dir]).unwrap();
        assert_eq!(
            find_in_path("tool", &path_var, None, false, |p| p.is_file()),
            None
        );
        touch(&dir, "tool");
        assert_eq!(
            find_in_path("tool", &path_var, None, false, |p| p.is_file()),
            Some(dir.join("tool"))
        );
    }
}
