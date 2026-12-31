//! Hardening wave 2: crash recovery.
//!
//! `locus` persists `config.toml`, `tasks.toml`, `inbox.toml`, and
//! `state.json` via tmp-file + rename (`atomic_write`), so killing the
//! process at any instant — `Child::kill`, i.e. SIGKILL on Unix /
//! TerminateProcess on Windows — must leave each file either fully old
//! or fully new, never torn. This test hammers that: init a home, then
//! repeatedly spawn a mutating command (`task add`, which rewrites
//! tasks.toml then state.json, or `state`, which rewrites state.json),
//! kill it after a seeded pseudo-random delay, and after every kill
//! assert that every state file still parses and that the CLI recovers
//! (`status` and `state` succeed) without manual repair.
//!
//! Delays are seeded and bounded (0..=2ms) so the test is deterministic
//! in structure and fast; exactly where each kill lands still varies
//! with scheduling, which is the point — every landing spot must be
//! safe. A leftover `*.tmp.<pid>` file after a kill is acceptable (it
//! is never read back); a torn target file is not.
//!
//! Out of scope: OS/power crash durability. `atomic_write` does not
//! fsync the file or its directory, so rename atomicity is a
//! process-crash guarantee, not a power-loss one. See
//! docs/research/hardening-wave2.md.

use locus_core::{parse_toml, Config};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempHome(PathBuf);

impl TempHome {
    fn new() -> TempHome {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "locus-hardening-crash-{}-{n}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempHome(path)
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
    // Never inherit a developer's real LOCUS_HOME or engine config.
    cmd.env_remove("LOCUS_HOME");
    cmd
}

fn run_ok(home: &Path, args: &[&str]) -> String {
    let out = locus(home, args)
        .output()
        .unwrap_or_else(|e| panic!("spawn locus {args:?}: {e}"));
    assert!(
        out.status.success(),
        "locus {args:?} failed ({})\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Minimal JSON validator (recursive descent, depth-capped): enough to
/// prove state.json is never torn, without a JSON dependency.
fn assert_valid_json(text: &str, what: &str) {
    struct P<'a> {
        bytes: &'a [u8],
        pos: usize,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }
        fn peek(&mut self) -> Option<u8> {
            self.ws();
            self.bytes.get(self.pos).copied()
        }
        fn expect(&mut self, b: u8) -> Result<(), String> {
            self.ws();
            if self.bytes.get(self.pos) == Some(&b) {
                self.pos += 1;
                Ok(())
            } else {
                Err(format!("expected {:?} at byte {}", b as char, self.pos))
            }
        }
        fn value(&mut self, depth: usize) -> Result<(), String> {
            if depth > 64 {
                return Err("nesting too deep".into());
            }
            match self.peek().ok_or("unexpected end of input")? {
                b'{' => {
                    self.expect(b'{')?;
                    if self.peek() == Some(b'}') {
                        return self.expect(b'}');
                    }
                    loop {
                        self.string()?;
                        self.expect(b':')?;
                        self.value(depth + 1)?;
                        match self.peek().ok_or("unterminated object")? {
                            b',' => self.expect(b',')?,
                            b'}' => return self.expect(b'}'),
                            other => {
                                return Err(format!(
                                    "expected , or }} in object, got {:?}",
                                    other as char
                                ))
                            }
                        }
                    }
                }
                b'[' => {
                    self.expect(b'[')?;
                    if self.peek() == Some(b']') {
                        return self.expect(b']');
                    }
                    loop {
                        self.value(depth + 1)?;
                        match self.peek().ok_or("unterminated array")? {
                            b',' => self.expect(b',')?,
                            b']' => return self.expect(b']'),
                            other => {
                                return Err(format!(
                                    "expected , or ] in array, got {:?}",
                                    other as char
                                ))
                            }
                        }
                    }
                }
                b'"' => self.string(),
                b't' => self.literal("true"),
                b'f' => self.literal("false"),
                b'n' => self.literal("null"),
                b'-' | b'0'..=b'9' => self.number(),
                other => Err(format!(
                    "unexpected byte {:?} at {}",
                    other as char, self.pos
                )),
            }
        }
        fn literal(&mut self, lit: &str) -> Result<(), String> {
            self.ws();
            if self.bytes[self.pos..].starts_with(lit.as_bytes()) {
                self.pos += lit.len();
                Ok(())
            } else {
                Err(format!("bad literal at byte {}", self.pos))
            }
        }
        fn string(&mut self) -> Result<(), String> {
            self.expect(b'"')?;
            loop {
                let b = *self.bytes.get(self.pos).ok_or("unterminated string")?;
                self.pos += 1;
                match b {
                    b'"' => return Ok(()),
                    b'\\' => {
                        let esc = *self.bytes.get(self.pos).ok_or("unterminated escape")?;
                        self.pos += 1;
                        match esc {
                            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                            b'u' => {
                                for _ in 0..4 {
                                    let h =
                                        *self.bytes.get(self.pos).ok_or("truncated \\u escape")?;
                                    if !h.is_ascii_hexdigit() {
                                        return Err("bad \\u escape".into());
                                    }
                                    self.pos += 1;
                                }
                            }
                            _ => return Err("bad escape".into()),
                        }
                    }
                    0x00..=0x1f => return Err("raw control char in string".into()),
                    _ => {}
                }
            }
        }
        fn number(&mut self) -> Result<(), String> {
            self.ws();
            let start = self.pos;
            if self.bytes.get(self.pos) == Some(&b'-') {
                self.pos += 1;
            }
            while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
            if self.bytes.get(self.pos) == Some(&b'.') {
                self.pos += 1;
                while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
                self.pos += 1;
                if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                    self.pos += 1;
                }
                while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            if self.pos == start {
                Err(format!("bad number at byte {start}"))
            } else {
                Ok(())
            }
        }
    }

    let mut parser = P {
        bytes: text.as_bytes(),
        pos: 0,
    };
    if let Err(e) = parser.value(0) {
        panic!("{what} is not valid JSON: {e}\n---\n{text}\n---");
    }
    parser.ws();
    assert_eq!(
        parser.pos,
        text.len(),
        "{what} has trailing garbage after JSON value\n---\n{text}\n---"
    );
}

/// Every persisted file in the home must parse, right now.
fn assert_home_consistent(home: &Path, context: &str) {
    let state = std::fs::read_to_string(home.join("state.json"))
        .unwrap_or_else(|e| panic!("{context}: state.json unreadable: {e}"));
    assert_valid_json(&state, &format!("{context}: state.json"));
    assert!(
        state.contains("\"schema_version\": 1"),
        "{context}: state.json missing schema_version 1\n{state}"
    );

    let config_text = std::fs::read_to_string(home.join("config.toml"))
        .unwrap_or_else(|e| panic!("{context}: config.toml unreadable: {e}"));
    Config::from_toml_str(&config_text)
        .unwrap_or_else(|e| panic!("{context}: config.toml unparseable: {e}\n{config_text}"));

    for name in ["tasks.toml", "inbox.toml"] {
        let text = std::fs::read_to_string(home.join(name))
            .unwrap_or_else(|e| panic!("{context}: {name} unreadable: {e}"));
        parse_toml(&text).unwrap_or_else(|e| panic!("{context}: {name} unparseable: {e}\n{text}"));
    }
}

fn kill_and_reap(child: &mut Child) {
    // The child may already have exited; kill() then errors, which is
    // fine — what matters is that it does not run to completion
    // unobserved and that we reap it either way.
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn kill_mid_mutation_never_tears_state() {
    let home = TempHome::new();
    let home = &home.0;
    run_ok(home, &["init"]);
    run_ok(home, &["task", "add", "seed task"]);
    assert_home_consistent(home, "after init");

    // Seeded xorshift for kill delays: same sequence every run.
    let mut rng_state: u64 = 0x10C0_5EED_0007;
    let mut next_delay_ms = move || {
        let mut x = rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        rng_state = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 61) % 3 // 0..=2 ms
    };

    for i in 0..48 {
        // Alternate a two-file mutation with a state-only rewrite.
        let title = format!("crash task {i}");
        let args: Vec<&str> = if i % 2 == 0 {
            vec!["task", "add", &title]
        } else {
            vec!["state"]
        };
        let mut child = locus(home, &args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("spawn locus {args:?}: {e}"));
        let delay = next_delay_ms();
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        kill_and_reap(&mut child);

        // Whatever point the kill landed at, files parse...
        assert_home_consistent(home, &format!("after kill #{i} ({args:?})"));
        // ...and the CLI recovers on its own: status reads, state
        // rewrites, both must succeed with no manual repair.
        run_ok(home, &["status"]);
        run_ok(home, &["state"]);
        assert_home_consistent(home, &format!("after recovery #{i}"));
    }

    // The seed task survived every kill; crash tasks may or may not
    // have landed (old-or-new is the guarantee), but listing works.
    let list = run_ok(home, &["task", "list"]);
    assert!(
        list.contains("seed task"),
        "seed task lost across kills:\n{list}"
    );
}

#[test]
fn init_is_idempotent_and_state_recovers_from_missing_snapshot() {
    let home = TempHome::new();
    let home = &home.0;
    run_ok(home, &["init"]);
    run_ok(home, &["task", "add", "keep me"]);
    // Second init must not clobber config or tasks.
    run_ok(home, &["init"]);
    assert_home_consistent(home, "after second init");
    assert!(run_ok(home, &["task", "list"]).contains("keep me"));

    // A missing state.json (e.g. deleted, or crash before first write
    // in a fresh home) is regenerated, not fatal.
    std::fs::remove_file(home.join("state.json")).unwrap();
    run_ok(home, &["status"]);
    run_ok(home, &["state"]);
    assert_home_consistent(home, "after state regeneration");
}

/// Regression (macOS CI): a holder killed mid-mutation left
/// `.locus.lock` behind and the next command failed after the full
/// 10s wait — the dead-pid check only existed on Linux/Windows, and
/// the 30s stale window outlasted the 10s waiter timeout. Simulate
/// exactly that leftover: a lock file naming a pid that is provably
/// dead (spawned and reaped here). The next mutating command must
/// recover immediately, not after a wait, and keep working after.
#[test]
fn stale_lock_with_dead_pid_is_broken_immediately() {
    let home = TempHome::new();
    let home = &home.0;
    run_ok(home, &["init"]);

    let mut dead = locus(home, &["--version"])
        .stdout(Stdio::null())
        .spawn()
        .expect("spawn short-lived locus");
    let dead_pid = dead.id();
    dead.wait().expect("reap short-lived locus");

    std::fs::write(home.join(".locus.lock"), format!("{dead_pid}\n")).unwrap();

    let started = std::time::Instant::now();
    run_ok(home, &["state"]);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "stale lock recovery took {:?}; expected immediate break, \
         not the 10s waiter timeout / 30s stale window",
        started.elapsed()
    );
    // And the home is not wedged for the command after that either.
    run_ok(home, &["task", "add", "after stale lock"]);
    assert_home_consistent(home, "after stale lock recovery");
}

/// The flock must actually exclude, not just always succeed: while
/// this test process holds LOCK_EX on `.locus.lock`, a mutating
/// command must block; once released it must proceed and succeed.
/// (Unix-only: Windows uses the create_new spinlock, covered by the
/// stale-lock test above plus the parallel-adds contention check.)
#[cfg(unix)]
#[test]
fn live_lock_holder_blocks_until_released() {
    use std::os::unix::io::AsRawFd;

    extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    const LOCK_UN: i32 = 8;

    let home = TempHome::new();
    let home = &home.0;
    run_ok(home, &["init"]);

    let lock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(".locus.lock"))
        .unwrap();
    // SAFETY: plain libc flock on an fd this process owns.
    assert_eq!(
        unsafe { flock(lock_file.as_raw_fd(), LOCK_EX | LOCK_NB) },
        0,
        "test process could not take the lock"
    );

    let mut child = locus(home, &["state"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn locus state");
    std::thread::sleep(std::time::Duration::from_millis(400));
    match child.try_wait() {
        Ok(None) => {} // still blocked on the lock, as required
        Ok(Some(status)) => {
            panic!("locus state exited ({status}) while the lock was held")
        }
        Err(e) => {
            let _ = child.kill();
            panic!("try_wait on locus state: {e}");
        }
    }

    // SAFETY: same fd, releasing our own lock.
    assert_eq!(unsafe { flock(lock_file.as_raw_fd(), LOCK_UN) }, 0);
    drop(lock_file);

    let out = child.wait_with_output().expect("wait locus state");
    assert!(
        out.status.success(),
        "locus state failed after lock release ({})\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_home_consistent(home, "after blocked-then-released state");
}
