//! Process management: spawn in its own session/process group (unix),
//! bounded output capture, timeout that kills the whole group and reaps
//! the child. Zero dormant processes: every path through
//! [`run_command_spec`] `wait()`s the child.
//!
//! No external crates: `setsid`/`kill` are declared directly against libc
//! (linked by default on unix targets) instead of depending on `libc`.

use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::CommandSpec;

#[cfg(unix)]
mod sys {
    extern "C" {
        pub fn setsid() -> i32;
        pub fn kill(pid: i32, sig: i32) -> i32;
    }
    pub const SIGTERM: i32 = 15;
    pub const SIGKILL: i32 = 9;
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
    /// True if a pipe stayed open past the post-exit grace period (e.g. a
    /// grandchild inherited stdout); captured bytes may be incomplete.
    pub output_incomplete: bool,
}

impl ProcessOutput {
    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
    pub fn success(&self) -> bool {
        !self.timed_out && self.status_code == Some(0)
    }
}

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

/// Spawn a spec directly (no wrapping shell, so a native TUI keeps its
/// terminal when the caller inherits stdio itself). This helper pipes
/// stdout/stderr and nulls stdin — it is for headless/probe runs, NOT for
/// interactive sessions. On unix the child calls `setsid`, becoming a
/// session/group leader so the whole tree can be killed by group.
pub fn spawn_command_spec(spec: &CommandSpec) -> io::Result<Child> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .envs(spec.env.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                if sys::setsid() == -1 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    cmd.spawn()
}

/// Kill the child's whole process group (unix: negative pid). Falls back
/// to killing just the child elsewhere / if the group is already gone.
pub fn kill_process_group(child: &mut Child, hard: bool) {
    #[cfg(unix)]
    {
        let sig = if hard { sys::SIGKILL } else { sys::SIGTERM };
        let pid = child.id() as i32;
        // SAFETY: plain libc call; negative pid targets the group whose
        // leader is the setsid'd child.
        let rc = unsafe { sys::kill(-pid, sig) };
        if rc != 0 {
            let _ = child.kill();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = hard;
        let _ = child.kill();
    }
}

/// Is a process with this pid still alive? (unix: `kill(pid, 0)` plus a
/// `/proc` cross-check on Linux; elsewhere always `false` = unknown→gone
/// is NOT claimed, see note). Used by tests to prove reaping.
pub fn process_exists(pid: u32) -> bool {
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
    let mut child = spawn_command_spec(spec)?;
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

    let deadline = Instant::now() + opts.timeout;
    let mut timed_out = false;
    let status = 'outer: loop {
        match child.try_wait()? {
            Some(s) => break s,
            None => {
                if Instant::now() >= deadline {
                    timed_out = true;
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

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut stdout_truncated = false;
    let mut stderr_truncated = false;
    let mut received = 0usize;
    // Pipes EOF once the group is dead; bound the wait in case a detached
    // grandchild holds a pipe open.
    while received < readers {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok((true, data, trunc)) => {
                stdout = data;
                stdout_truncated = trunc;
                received += 1;
            }
            Ok((false, data, trunc)) => {
                stderr = data;
                stderr_truncated = trunc;
                received += 1;
            }
            Err(_) => break,
        }
    }

    Ok(ProcessOutput {
        pid,
        status_code: status.code(),
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
        timed_out,
        output_incomplete: received < readers,
    })
}

/// Convenience: run `program args...` with the same guarantees.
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
    };
    run_command_spec(&spec, opts)
}
