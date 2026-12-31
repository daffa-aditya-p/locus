//! locus-engine: adapters for external agent CLIs (`agy`, `codex`,
//! `opencode`) plus an ExternalApi chat-completions adapter (see `api`), a no-duplicate-execution
//! fallback chain, process-group management, and MCP config rendering.
//!
//! Flag surface is taken ONLY from `docs/research/engine-clis-audit.md`
//! (2026-12-31). Anything the audit marks UNKNOWN is either omitted (with
//! a note on the returned [`CommandSpec`]) or refused — never guessed.
//! Key traps encoded here:
//! - agy headless soft-denies approval-needing actions and still exits 0;
//!   callers must verify effects, not just exit code.
//! - codex `exec` defaults to a read-only sandbox; we pass `-s` explicitly.
//! - opencode has NO OS sandbox, permissive defaults, a v1/v2 split, and
//!   `run` can wait forever on background jobs — impose a timeout via
//!   [`process::run_command_spec`].
//! - All three may attach to a shared daemon/server; isolation flags exist
//!   (`agy --no-server`, `codex --no-daemon`, `opencode --standalone`) but
//!   exact placement/behaviour is version-scoped — see notes, probe first.
//!
//! `build_*` methods are pure (no IO, no probing): call [`EngineAdapter::probe`]
//! first and only invoke flags the probe confirmed. Interactive specs are
//! a direct argv for the engine binary — no wrapping shell — so the caller
//! can spawn with an inherited TTY and preserve the native terminal.

pub mod api;
pub mod codex_events;
pub mod fallback;
pub mod mcp;
pub mod process;

pub use api::{run_api_turn, ApiConfig, ApiError, ApiOutcome};
pub use codex_events::{
    codex_run_succeeded, parse_codex_jsonl, summarize_codex_output, CodexRunSummary, CodexUsage,
    MAX_ERROR_MESSAGES, MAX_ERROR_MESSAGE_BYTES,
};
pub use fallback::{AttemptOutcome, Checkpoint, FallbackChain, FallbackOutcome};
pub use mcp::{render_mcp_config, McpRenderError, McpServer, McpTransport};
pub use process::{
    find_in_path, is_executable_file, kill_process_group, parse_pathext, process_exists,
    resolve_program, run_command_spec, run_command_spec_interactive, run_command_spec_isolated,
    run_command_spec_with_cancel, run_program, spawn_command_spec, spawn_command_spec_inherited,
    CancelToken, ProcessOutput, RunOptions, DEFAULT_PATHEXT, MAX_RUN_TIMEOUT,
};

use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineKind {
    Agy,
    Codex,
    OpenCode,
    ExternalApi,
}

impl EngineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EngineKind::Agy => "agy",
            EngineKind::Codex => "codex",
            EngineKind::OpenCode => "opencode",
            EngineKind::ExternalApi => "external-api",
        }
    }
}

/// What a probe found. Booleans derive from `--help` token parsing, not
/// from documentation hopes; `notes` carries version traps/uncertainty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub installed: bool,
    /// `--help` benar-benar menjawab: capability boolean di bawah
    /// hasil probe, bukan tebakan. `installed` tanpa ini berarti
    /// binary ada tapi capability UNKNOWN (help gagal/timeout/
    /// kosong) — headline doctor tidak boleh bilang "installed"
    /// seolah sehat.
    pub capabilities_known: bool,
    pub version: Option<String>,
    pub headless: bool,
    pub json_output: bool,
    pub session_resume: bool,
    pub mcp: bool,
    pub sandbox: bool,
    pub notes: Vec<String>,
}

impl Capabilities {
    fn not_installed(note: String) -> Self {
        Self {
            installed: false,
            capabilities_known: false,
            version: None,
            headless: false,
            json_output: false,
            session_resume: false,
            mcp: false,
            sandbox: false,
            notes: vec![note],
        }
    }
}

/// Placeholder di `args` yang diganti runner
/// ([`process::run_command_spec`] dkk.) dengan path file prompt
/// sementara hasil materialisasi [`CommandSpec::prompt_file`].
/// Argv hasil spawn hanya memuat path itu, bukan isi prompt.
pub const PROMPT_FILE_PLACEHOLDER: &str = "{locus_prompt_file}";

/// A directly-spawnable command. `program` is the engine binary itself
/// (never `sh -c ...`) so interactive runs keep the native terminal.
/// `notes` records omitted UNKNOWN mappings / traps for the caller.
///
/// Prompt + konteks memory TIDAK boleh masuk `args`: argv terlihat
/// user lain lewat `ps`/`/proc/<pid>/cmdline`. Jalur yang sah:
/// [`CommandSpec::stdin_data`] (codex `exec -`, agy stream-json)
/// atau [`CommandSpec::prompt_file`] (opencode `--file`).
#[derive(Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    pub notes: Vec<String>,
    /// Spawn with only `env` (no inherited environment).
    pub env_clear: bool,
    /// Data yang ditulis runner ke stdin anak (pipe, thread
    /// terpisah, lalu ditutup). `None` = stdin null (headless)
    /// atau inherit (interaktif). Tidak kompatibel dengan spawn
    /// interaktif/inherit: runner menolak, bukan membuang diam-diam.
    pub stdin_data: Option<String>,
    /// Isi file prompt sementara. Runner menulisnya ke tempfile
    /// mode 0600 (unix), mengganti [`PROMPT_FILE_PLACEHOLDER`] di
    /// `args` dengan path-nya, dan menghapus file setelah run
    /// selesai/gagal/timeout. Sisa risiko: file ada di disk selama
    /// run (terbaca user yang sama + engine), dan locus yang mati
    /// SIGKILL tidak sempat menghapusnya. `prompt_file` tanpa
    /// placeholder di `args` (atau sebaliknya) ditolak runner.
    pub prompt_file: Option<String>,
}

/// Debug manual: `stdin_data`/`prompt_file` memuat prompt + memory,
/// jadi hanya panjangnya yang ditampilkan — spec yang ter-log tidak
/// boleh membocorkan isinya.
impl std::fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted = |v: &Option<String>| v.as_ref().map(|s| format!("<{} bytes>", s.len()));
        f.debug_struct("CommandSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            // Nilai env bisa API key: kunci saja.
            .field("env_keys", &self.env.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .field("notes", &self.notes)
            .field("env_clear", &self.env_clear)
            .field("stdin_data", &redacted(&self.stdin_data))
            .field("prompt_file", &redacted(&self.prompt_file))
            .finish()
    }
}

impl CommandSpec {
    /// Spec kosong untuk `program`; field lain default
    /// (`stdin_data`/`prompt_file` = `None`, `env_clear` = false).
    pub fn new(program: String) -> Self {
        Self {
            program,
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            notes: Vec::new(),
            env_clear: false,
            stdin_data: None,
            prompt_file: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeMode {
    None,
    ContinueLast,
    Session(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxPreference {
    /// Engine default (codex headless: made explicit read-only).
    Inherit,
    /// Sandbox on, engine's own notion (agy `--sandbox`).
    Enabled,
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionPreference {
    Inherit,
    Default,
    Plan,
    AcceptEdits,
    /// Auto-approve within the engine's documented mechanism. For
    /// agy/codex this maps to their `--dangerously-*` flags ONLY when
    /// `dangerously_skip_permissions` is also set; otherwise the milder
    /// documented mode is used and a note explains. opencode: `--auto`.
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchParams {
    pub cwd: Option<PathBuf>,
    pub model: Option<String>,
    pub initial_prompt: Option<String>,
    pub resume: ResumeMode,
    pub sandbox: SandboxPreference,
    pub permission: PermissionPreference,
    pub dangerously_skip_permissions: bool,
    pub env: Vec<(String, String)>,
}

impl Default for LaunchParams {
    fn default() -> Self {
        Self {
            cwd: None,
            model: None,
            initial_prompt: None,
            resume: ResumeMode::None,
            sandbox: SandboxPreference::Inherit,
            permission: PermissionPreference::Inherit,
            dangerously_skip_permissions: false,
            env: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessOpts {
    pub cwd: Option<PathBuf>,
    pub model: Option<String>,
    pub resume: ResumeMode,
    pub sandbox: SandboxPreference,
    pub permission: PermissionPreference,
    pub dangerously_skip_permissions: bool,
    /// Request structured JSON output where the audit documents it.
    pub json_output: bool,
    /// Engine-side print timeout in seconds (agy `--print-timeout` only;
    /// codex/opencode have no documented equivalent — use process timeout).
    pub print_timeout_secs: Option<u64>,
    pub env: Vec<(String, String)>,
}

impl Default for HeadlessOpts {
    fn default() -> Self {
        Self {
            cwd: None,
            model: None,
            resume: ResumeMode::None,
            sandbox: SandboxPreference::Inherit,
            permission: PermissionPreference::Inherit,
            dangerously_skip_permissions: false,
            json_output: true,
            print_timeout_secs: None,
            env: Vec::new(),
        }
    }
}

pub trait EngineAdapter {
    fn kind(&self) -> EngineKind;
    /// `None` for ExternalApi (no binary).
    fn binary_name(&self) -> Option<&str>;
    /// Locate binary + run ONLY `--version`/`--help` with a timeout.
    /// Never runs the agent itself, never touches auth.
    fn probe(&self) -> Capabilities;
    fn build_interactive_command(&self, params: &LaunchParams) -> CommandSpec;
    /// `None` if headless is unsupported/unknown for this engine.
    fn build_headless_command(&self, task_prompt: &str, opts: &HeadlessOpts) -> Option<CommandSpec>;
}

pub fn adapter_for(kind: EngineKind) -> Box<dyn EngineAdapter> {
    match kind {
        EngineKind::Agy => Box::new(AgyAdapter::new()),
        EngineKind::Codex => Box::new(CodexAdapter::new()),
        EngineKind::OpenCode => Box::new(OpenCodeAdapter::new()),
        EngineKind::ExternalApi => Box::new(ExternalApiAdapter::new()),
    }
}

// ---------------------------------------------------------------- probe

/// Default TOTAL probe budget per engine (QA-PERF-02): `--version`
/// and `--help` share this one deadline, they do not each get it.
/// Before this, a hanging binary cost 2x the timeout per engine and
/// doctor probing 3 engines sequentially cost 30s.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
struct ProbeConfig {
    binary_override: Option<PathBuf>,
    /// Total budget for the whole probe (both subcommands), not a
    /// per-subcommand timeout. Kill/collect slack in
    /// [`process::run_command_spec`] (SIGTERM grace etc.) can add a
    /// few hundred ms past the budget for a TERM-ignoring binary.
    timeout: Duration,
    /// Probe cwd override. `None` = fresh neutral temp dir per
    /// probe (deleted after); never the invoker's cwd, so a
    /// `--help` cannot load project config/MCP or write into the
    /// project. An explicit override is used as-is, not deleted.
    cwd: Option<PathBuf>,
    /// Probe env override (exact env, still cleared first).
    /// `None` = minimized allowlist, see [`probe_env`].
    env: Option<Vec<(String, String)>>,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            binary_override: None,
            timeout: DEFAULT_PROBE_TIMEOUT,
            cwd: None,
            env: None,
        }
    }
}

/// Locate a binary: explicit override, else PATH, else audit-documented
/// fallback install locations (`~/.local/bin/agy`, `~/.opencode/bin/opencode`).
fn locate_binary(kind: EngineKind, name: &str, cfg: &ProbeConfig) -> Option<PathBuf> {
    if let Some(p) = &cfg.binary_override {
        return if is_executable_file(p) {
            Some(p.clone())
        } else {
            None
        };
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        // Same PATHEXT-aware resolution as spawn/doctor (see
        // process::find_in_path): probe must find exactly what a
        // later run would execute, .cmd shims included.
        let pathext = std::env::var("PATHEXT").ok();
        if let Some(found) = find_in_path(
            name,
            &path_var,
            pathext.as_deref(),
            cfg!(windows),
            is_executable_file,
        ) {
            return Some(found);
        }
    }
    // HOME on unix/Git-Bash; USERPROFILE for a native Windows process.
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        let fallbacks: &[PathBuf] = match kind {
            EngineKind::Agy => &[home.join(".local/bin/agy")],
            EngineKind::OpenCode => &[home.join(".opencode/bin/opencode")],
            _ => &[],
        };
        // Fallback locations get the same candidate names (a
        // Windows install may be agy.exe, not bare agy).
        let pathext = parse_pathext(std::env::var("PATHEXT").ok().as_deref());
        for cand in fallbacks {
            let Some(file_name) = cand.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            for cand_name in process::candidate_names(file_name, &pathext, cfg!(windows)) {
                let cand = cand.with_file_name(cand_name);
                if is_executable_file(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    None
}

/// Env yang boleh diwarisi subprocess probe. `--version`/`--help`
/// tidak butuh API key, jadi tidak ada satu pun yang diteruskan;
/// yang diteruskan hanya yang dibutuhkan binary untuk jalan dan
/// menemukan config-nya: PATH/PATHEXT (spawn shim), HOME/
/// USERPROFILE/APPDATA/LOCALAPPDATA (config discovery), variabel
/// sistem Windows (SystemRoot/windir/ComSpec untuk .cmd shim),
/// dan locale. Sengaja TIDAK diteruskan: API key/token, proxy
/// (bisa berisi kredensial), NODE_OPTIONS (vektor eksekusi kode),
/// dan override config dir (CODEX_HOME, XDG_*, OPENCODE_CONFIG —
/// probe membaca config default di bawah HOME; flag capability
/// adalah milik binary, bukan config). TMPDIR/TEMP/TMP dan PWD
/// tidak diwarisi, melainkan ditunjuk ke direktori probe supaya
/// tulisan temp dan `$PWD` basi tidak menyentuh cwd invoker.
const PROBE_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "PATHEXT",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "SystemRoot",
    "windir",
    "ComSpec",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
];

fn probe_env(cwd: &std::path::Path) -> Vec<(String, String)> {
    filter_probe_env(
        std::env::vars_os().map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        }),
        cwd,
    )
}

fn filter_probe_env(
    vars: impl IntoIterator<Item = (String, String)>,
    cwd: &std::path::Path,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vars
        .into_iter()
        .filter(|(k, _)| {
            PROBE_ENV_ALLOWLIST
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(k))
        })
        .collect();
    let cwd = cwd.to_string_lossy().into_owned();
    for key in ["TMPDIR", "TEMP", "TMP", "PWD"] {
        out.push((key.to_string(), cwd.clone()));
    }
    out
}

/// Direktori netral untuk satu probe: temp dir segar per probe
/// (0700 di unix, dibuat dengan create_dir atomik — direktori
/// yang sudah ada, misalnya ditanam pihak lain di /tmp yang
/// world-writable, tidak pernah dipakai), dihapus setelah probe.
/// Fallback ke temp_dir itu sendiri bila pembuatan gagal; cwd
/// override eksplisit dipakai apa adanya dan tidak dihapus.
struct ProbeDir {
    path: PathBuf,
    owned: bool,
}

impl ProbeDir {
    fn new(cwd_override: Option<&std::path::Path>) -> Self {
        if let Some(cwd) = cwd_override {
            return Self {
                path: cwd.to_path_buf(),
                owned: false,
            };
        }
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = std::env::temp_dir();
        for _ in 0..16 {
            let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let candidate =
                base.join(format!("locus-probe-{}-{seq}-{nanos}", std::process::id()));
            match std::fs::create_dir(&candidate) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(
                            &candidate,
                            std::fs::Permissions::from_mode(0o700),
                        );
                    }
                    return Self {
                        path: candidate,
                        owned: true,
                    };
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => break,
            }
        }
        Self {
            path: base,
            owned: false,
        }
    }
}

impl Drop for ProbeDir {
    fn drop(&mut self) {
        if self.owned {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn probe_binary(kind: EngineKind, name: &str, cfg: &ProbeConfig) -> Capabilities {
    let Some(path) = locate_binary(kind, name, cfg) else {
        return Capabilities::not_installed(format!(
            "{name} not found on PATH{}",
            if cfg.binary_override.is_some() {
                " (binary override not an executable file)"
            } else {
                ""
            }
        ));
    };
    let prog = path.to_string_lossy().into_owned();
    // Only --version / --help. Never the agent, never login/models/doctor.
    // QA-PERF-02: one deadline for both subcommands. `--version` gets
    // at most half the budget so a version hang cannot starve
    // `--help` (capabilities matter more than the version string);
    // `--help` gets whatever remains. A zero budget spawns nothing.
    let deadline = Instant::now().checked_add(cfg.timeout);
    let remaining = |deadline: Option<Instant>| {
        deadline.map_or(cfg.timeout, |d| d.saturating_duration_since(Instant::now()))
    };
    // Probe tidak jalan di cwd invoker dengan env penuh: engine
    // bisa memuat config/MCP project dari cwd dan menulis ke sana
    // bahkan untuk --help, dan API key di env tidak ada urusannya
    // dengan capability check. Cwd netral + env allowlist saja.
    let probe_dir = ProbeDir::new(cfg.cwd.as_deref());
    let probe_env = cfg
        .env
        .clone()
        .unwrap_or_else(|| probe_env(&probe_dir.path));
    let run_probe_cmd = |arg: &str, timeout: Duration| {
        let spec = CommandSpec {
            program: prog.clone(),
            args: vec![arg.to_string()],
            env: probe_env.clone(),
            cwd: Some(probe_dir.path.clone()),
            notes: Vec::new(),
            env_clear: false,
            stdin_data: None,
            prompt_file: None,
        };
        run_command_spec_isolated(
            &spec,
            &RunOptions {
                timeout,
                max_output_bytes: 64 * 1024,
            },
        )
    };
    let version_budget = remaining(deadline).min(cfg.timeout / 2);
    let version_out = if version_budget.is_zero() {
        None
    } else {
        Some(run_probe_cmd("--version", version_budget))
    };
    let help_budget = remaining(deadline);
    let help_out = if help_budget.is_zero() {
        None
    } else {
        Some(run_probe_cmd("--help", help_budget))
    };

    let mut notes = vec![
        format!("binary: {}", path.display()),
        "probe ran in a neutral temp cwd with a minimized env allowlist          (no API keys, no project config)"
            .into(),
    ];
    // Output dari run yang gagal/timeout tidak dipercaya: binary rusak
    // atau bukan engine sama sekali bisa mencetak token apa pun lalu
    // exit non-zero, dan itu bukan bukti capability.
    let version = match &version_out {
        None => {
            notes.push("--version skipped: probe budget exhausted; version UNKNOWN".into());
            None
        }
        Some(Ok(o)) if o.success() => {
            let text = format!("{}{}", o.stdout_lossy(), o.stderr_lossy());
            let line = sanitize_version_line(text.lines().next().unwrap_or(""));
            if line.is_empty() {
                notes.push("--version produced no output; version UNKNOWN".into());
                None
            } else {
                Some(line)
            }
        }
        Some(Ok(o)) => {
            notes.push(format!(
                "--version exited {:?}{}; version UNKNOWN",
                o.status_code,
                if o.timed_out { " (timed out)" } else { "" }
            ));
            None
        }
        Some(Err(e)) => {
            notes.push(format!("--version failed to run: {e}"));
            None
        }
    };
    let help = match &help_out {
        None => {
            notes.push("--help skipped: probe budget exhausted; capabilities UNKNOWN".into());
            String::new()
        }
        Some(Ok(o)) if o.success() => {
            format!("{}{}", o.stdout_lossy(), o.stderr_lossy()).to_lowercase()
        }
        Some(Ok(o)) => {
            notes.push(format!(
                "--help exited {:?}{}; capabilities UNKNOWN",
                o.status_code,
                if o.timed_out { " (timed out)" } else { "" }
            ));
            String::new()
        }
        Some(Err(e)) => {
            notes.push(format!("--help failed to run: {e}; capabilities UNKNOWN"));
            String::new()
        }
    };
    let has = |tok: &str| has_token(&help, tok);

    let mut caps = Capabilities {
        installed: true,
        capabilities_known: matches!(&help_out, Some(Ok(o)) if o.success())
            && !help.trim().is_empty(),
        version,
        headless: false,
        json_output: false,
        session_resume: false,
        mcp: has("mcp"),
        sandbox: false,
        notes,
    };
    match kind {
        EngineKind::Agy => {
            caps.headless = has("--print") || has("-p") || has("--input-format");
            caps.json_output = has("--output-format");
            caps.session_resume = has("--continue") || has("--conversation");
            caps.sandbox = has("--sandbox");
            caps.notes.push(
                "agy headless soft-denies approval-needing actions and exits 0; \
                 verify effects + stderr/status, not exit code alone"
                    .into(),
            );
            caps.notes.push(
                "agy may attach to a shared local server (--no-server isolates); \
                 behaviour under many spawns UNKNOWN per audit"
                    .into(),
            );
        }
        EngineKind::Codex => {
            caps.headless = has("exec");
            caps.json_output = has("--json");
            caps.session_resume = has("resume");
            caps.sandbox = has("--sandbox") || has("-s");
            caps.notes.push(
                "codex exec defaults to read-only sandbox; exit-code table UNKNOWN per audit"
                    .into(),
            );
        }
        EngineKind::OpenCode => {
            caps.headless = has("run");
            caps.json_output = has("--format");
            caps.session_resume = has("--continue") || has("--session");
            caps.sandbox = false; // audit: no OS sandbox, ever
            let major = caps
                .version
                .as_deref()
                .and_then(|v| {
                    v.split(|c: char| !c.is_ascii_digit())
                        .find(|t| !t.is_empty())
                        .and_then(|t| t.parse::<u32>().ok())
                });
            caps.notes.push(match major {
                Some(1) => "opencode v1 detected: legacy config/MCP dialect; v1/v2 differ".into(),
                Some(2) => "opencode v2 detected: mcp.servers dialect; v1 plugins do not run".into(),
                _ => "opencode major version UNKNOWN from --version; v1/v2 uncertainty — \
                      probe subcommand --help before relying on flags"
                    .into(),
            });
            caps.notes.push(
                "opencode has NO OS sandbox and permissive defaults; run waits \
                 indefinitely on background jobs — impose process timeout"
                    .into(),
            );
        }
        EngineKind::ExternalApi => unreachable!("external api has no binary to probe"),
    }
    if help.is_empty() {
        caps.notes
            .push("help text empty: capability booleans are UNKNOWN, reported false".into());
    }
    caps
}


/// Probe one kind with an explicit config (shared by adapters and
/// [`probe_all`]). ExternalApi has no binary: its probe is an env
/// presence check, instant, and ignores timeout/override.
fn probe_kind(kind: EngineKind, cfg: &ProbeConfig) -> Capabilities {
    match kind {
        EngineKind::Agy => probe_binary(kind, "agy", cfg),
        EngineKind::Codex => probe_binary(kind, "codex", cfg),
        EngineKind::OpenCode => probe_binary(kind, "opencode", cfg),
        EngineKind::ExternalApi => ExternalApiAdapter::new().probe(),
    }
}

/// Probe several engines IN PARALLEL (QA-PERF-02), one scoped thread
/// per engine, each bounded by `per_engine_timeout` as a total
/// budget across its `--version`/`--help` subcommands. Wall time is
/// ~the slowest engine, not the sum: 3 hanging engines at the 5s
/// default cost ~5s, not 30s. Result order matches `kinds` order
/// (duplicates allowed, probed independently). A probe thread that
/// panics yields unavailable + a note instead of taking the caller
/// down. Binaries are located via PATH/fallback locations, exactly
/// like [`EngineAdapter::probe`].
pub fn probe_all(
    kinds: &[EngineKind],
    per_engine_timeout: Duration,
) -> Vec<(EngineKind, Capabilities)> {
    let entries: Vec<(EngineKind, Option<PathBuf>)> =
        kinds.iter().map(|k| (*k, None)).collect();
    probe_all_with_binaries(&entries, per_engine_timeout)
}

/// [`probe_all`] with an optional explicit binary path per engine
/// (`None` = PATH lookup), for non-PATH installs and tests with
/// fake binaries. Same parallelism, budget, and ordering contract.
pub fn probe_all_with_binaries(
    entries: &[(EngineKind, Option<PathBuf>)],
    per_engine_timeout: Duration,
) -> Vec<(EngineKind, Capabilities)> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = entries
            .iter()
            .map(|(kind, binary_override)| {
                let cfg = ProbeConfig {
                    binary_override: binary_override.clone(),
                    timeout: per_engine_timeout,
                    ..ProbeConfig::default()
                };
                let kind = *kind;
                scope.spawn(move || (kind, probe_kind(kind, &cfg)))
            })
            .collect();
        // Join in input order; the probes already ran concurrently,
        // so this preserves order without serializing the work.
        handles
            .into_iter()
            .zip(entries.iter())
            .map(|(handle, (kind, _))| {
                handle.join().unwrap_or_else(|_| {
                    (
                        *kind,
                        Capabilities::not_installed(
                            "probe thread panicked; capabilities UNKNOWN".into(),
                        ),
                    )
                })
            })
            .collect()
    })
}

/// Token utuh di help text, bukan substring: "run" di "runtime" dan
/// "-s" di "--settings" bukan bukti capability.
fn has_token(help: &str, tok: &str) -> bool {
    let boundary = |c: Option<char>| match c {
        None => true,
        Some(c) => !(c.is_ascii_alphanumeric() || c == '-' || c == '_'),
    };
    help.match_indices(tok).any(|(i, _)| {
        let prev = help[..i].chars().next_back();
        let next = help[i + tok.len()..].chars().next();
        boundary(prev) && (boundary(next) || next == Some('='))
    })
}

/// Baris versi dari binary asing: buang escape ANSI/control char
/// (terminal injection saat ditampilkan) dan batasi panjangnya.
fn sanitize_version_line(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI sequence: ESC [ ... final byte 0x40..=0x7e
            if chars.peek() == Some(&'[') {
                chars.next();
                for c2 in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c2) {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() {
            out.push(c);
        }
        if out.chars().count() >= 128 {
            break;
        }
    }
    out.trim().to_string()
}

/// Nilai config (model/session id) yang kosong atau diawali '-' tidak
/// diteruskan sebagai argv: bisa terbaca parser engine sebagai flag
/// lain (mis. session "--last", model "--dangerously-...").
fn clean_config_value(
    spec: &mut CommandSpec,
    what: &str,
    value: &Option<String>,
) -> Option<String> {
    match value {
        None => None,
        Some(v) if v.trim().is_empty() || v.starts_with('-') => {
            spec.notes.push(format!(
                "{what} {v:?} kosong/diawali '-': diabaikan supaya tidak                  terbaca sebagai flag engine"
            ));
            None
        }
        Some(v) => Some(v.clone()),
    }
}

fn clean_session(spec: &mut CommandSpec, resume: &ResumeMode) -> ResumeMode {
    match resume {
        ResumeMode::Session(id) => {
            match clean_config_value(spec, "session id", &Some(id.clone())) {
                Some(id) => ResumeMode::Session(id),
                None => ResumeMode::None,
            }
        }
        other => other.clone(),
    }
}

// ---------------------------------------------------------------- agy

#[derive(Debug, Clone, Default)]
pub struct AgyAdapter {
    cfg: ProbeConfig,
}

impl AgyAdapter {
    pub fn new() -> Self {
        Self::default()
    }
    /// Injectable binary path for tests / non-PATH installs.
    pub fn with_binary_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.cfg.binary_override = Some(path.into());
        self
    }
    /// Total probe budget across `--version` + `--help`
    /// (QA-PERF-02), not per subcommand.
    pub fn with_probe_timeout(mut self, timeout: Duration) -> Self {
        self.cfg.timeout = timeout;
        self
    }
    /// Probe cwd override (default: neutral temp dir per probe).
    pub fn with_probe_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cfg.cwd = Some(cwd.into());
        self
    }
    /// Probe env override: exact environment for `--version`/
    /// `--help` (default: minimized allowlist, no API keys).
    pub fn with_probe_env(mut self, env: Vec<(String, String)>) -> Self {
        self.cfg.env = Some(env);
        self
    }
    fn program(&self) -> String {
        self.cfg
            .binary_override
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "agy".into())
    }
    fn apply_common(&self, spec: &mut CommandSpec, model: &Option<String>, resume: &ResumeMode, sandbox: SandboxPreference, permission: PermissionPreference, dangerous: bool) {
        if let Some(m) = clean_config_value(spec, "model", model) {
            spec.args.push("--model".into());
            spec.args.push(m);
        }
        match clean_session(spec, resume) {
            ResumeMode::None => {}
            ResumeMode::ContinueLast => spec.args.push("--continue".into()),
            ResumeMode::Session(id) => {
                spec.args.push("--conversation".into());
                spec.args.push(id);
            }
        }
        // --mode default|accept-edits|auto|plan (audit)
        let mode = match permission {
            PermissionPreference::Inherit => None,
            PermissionPreference::Default => Some("default"),
            PermissionPreference::Plan => Some("plan"),
            PermissionPreference::AcceptEdits => Some("accept-edits"),
            PermissionPreference::Auto => Some("auto"),
        };
        if let Some(mode) = mode {
            spec.args.push("--mode".into());
            spec.args.push(mode.into());
        }
        match sandbox {
            SandboxPreference::Inherit | SandboxPreference::DangerFullAccess => {}
            SandboxPreference::Enabled
            | SandboxPreference::ReadOnly
            | SandboxPreference::WorkspaceWrite => {
                spec.args.push("--sandbox".into());
                if sandbox != SandboxPreference::Enabled {
                    spec.notes.push(
                        "agy --sandbox is a terminal sandbox, not a read-only/workspace-write \
                         level; exact equivalence UNKNOWN"
                            .into(),
                    );
                }
            }
        }
        if dangerous {
            spec.args.push("--dangerously-skip-permissions".into());
        }
    }
}

impl EngineAdapter for AgyAdapter {
    fn kind(&self) -> EngineKind {
        EngineKind::Agy
    }
    fn binary_name(&self) -> Option<&str> {
        Some("agy")
    }
    fn probe(&self) -> Capabilities {
        probe_binary(EngineKind::Agy, "agy", &self.cfg)
    }
    fn build_interactive_command(&self, params: &LaunchParams) -> CommandSpec {
        let mut spec = CommandSpec::new(self.program());
        spec.cwd = params.cwd.clone();
        spec.env = params.env.clone();
        self.apply_common(&mut spec, &params.model, &params.resume, params.sandbox, params.permission, params.dangerously_skip_permissions);
        if let Some(prompt) = &params.initial_prompt {
            // -i/--prompt-interactive: initial prompt, then stay interactive.
            // Tidak ada jalur stdin terdokumentasi untuk TUI agy, jadi
            // prompt awal tetap argv — dan terlihat di ps.
            spec.args.push("-i".into());
            spec.args.push(prompt.clone());
            spec.notes.push(
                "initial prompt interaktif ada di argv (-i): terlihat lewat ps; \
                 audit tidak mendokumentasikan jalur stdin untuk TUI agy — \
                 jangan taruh memory/rahasia di initial prompt interaktif"
                    .into(),
            );
        }
        spec
    }
    fn build_headless_command(&self, task_prompt: &str, opts: &HeadlessOpts) -> Option<CommandSpec> {
        let mut spec = CommandSpec::new(self.program());
        spec.cwd = opts.cwd.clone();
        spec.env = opts.env.clone();
        // Prompt lewat stdin NDJSON (--input-format stream-json,
        // audit), BUKAN `-p <prompt>` di argv yang terlihat di ps.
        // Pasangan terdokumentasinya --output-format stream-json:
        // output NDJSON init/step_update/result, bukan envelope
        // json/text mode -p. Satu event user, lalu runner menutup
        // stdin untuk mengakhiri turn.
        spec.args.push("--input-format".into());
        spec.args.push("stream-json".into());
        spec.args.push("--output-format".into());
        spec.args.push("stream-json".into());
        spec.stdin_data = Some(format!(
            "{{\"event\":\"user\",\"message\":{{\"content\":\"{}\"}}}}\n",
            crate::api::json_escape(task_prompt)
        ));
        if !opts.json_output {
            spec.notes.push(
                "json_output=false tidak bisa dipenuhi di mode stream-json input: \
                 pasangan terdokumentasi hanya --output-format stream-json (NDJSON)"
                    .into(),
            );
        }
        if opts.print_timeout_secs.is_some() {
            // --print-timeout terdokumentasi untuk mode print (-p);
            // kombinasinya dengan stream-json input UNKNOWN per audit.
            spec.notes.push(
                "--print-timeout tidak diteruskan: kombinasinya dengan \
                 --input-format stream-json UNKNOWN per audit; tegakkan \
                 timeout lewat process timeout runner"
                    .into(),
            );
        }
        self.apply_common(&mut spec, &opts.model, &opts.resume, opts.sandbox, opts.permission, opts.dangerously_skip_permissions);
        spec.notes.push(
            "prompt dikirim via stdin NDJSON stream-json, bukan argv; \
             output NDJSON (init/step_update/result), bukan envelope json mode -p"
                .into(),
        );
        spec.notes.push(
            "soft-deny trap: approval-needing actions may be denied with exit 0; \
             check status/stderr and verify workspace effects"
                .into(),
        );
        Some(spec)
    }
}

// ---------------------------------------------------------------- codex

#[derive(Debug, Clone, Default)]
pub struct CodexAdapter {
    cfg: ProbeConfig,
}

impl CodexAdapter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_binary_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.cfg.binary_override = Some(path.into());
        self
    }
    /// Total probe budget across `--version` + `--help`
    /// (QA-PERF-02), not per subcommand.
    pub fn with_probe_timeout(mut self, timeout: Duration) -> Self {
        self.cfg.timeout = timeout;
        self
    }
    /// Probe cwd override (default: neutral temp dir per probe).
    pub fn with_probe_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cfg.cwd = Some(cwd.into());
        self
    }
    /// Probe env override: exact environment for `--version`/
    /// `--help` (default: minimized allowlist, no API keys).
    pub fn with_probe_env(mut self, env: Vec<(String, String)>) -> Self {
        self.cfg.env = Some(env);
        self
    }
    fn program(&self) -> String {
        self.cfg
            .binary_override
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "codex".into())
    }
    fn apply_sandbox_permission(&self, spec: &mut CommandSpec, sandbox: SandboxPreference, permission: PermissionPreference, dangerous: bool, headless: bool) {
        // -s/--sandbox read-only|workspace-write|danger-full-access (audit)
        let level = match sandbox {
            SandboxPreference::Inherit => {
                if headless {
                    Some("read-only") // exec default, made explicit
                } else {
                    None
                }
            }
            SandboxPreference::Enabled | SandboxPreference::ReadOnly => Some("read-only"),
            SandboxPreference::WorkspaceWrite => Some("workspace-write"),
            SandboxPreference::DangerFullAccess => Some("danger-full-access"),
        };
        if let Some(level) = level {
            spec.args.push("-s".into());
            spec.args.push(level.into());
        }
        // -a/--ask-for-approval on-request|never (local 0.164 help per audit)
        match permission {
            PermissionPreference::Inherit => {}
            PermissionPreference::Default => {
                spec.args.push("-a".into());
                spec.args.push("on-request".into());
            }
            PermissionPreference::Auto => {
                spec.args.push("-a".into());
                spec.args.push("never".into());
            }
            PermissionPreference::Plan | PermissionPreference::AcceptEdits => {
                spec.notes.push(
                    "codex has no documented plan/accept-edits approval flag in audit; \
                     mapping UNKNOWN, omitted"
                        .into(),
                );
            }
        }
        if dangerous {
            spec.args
                .push("--dangerously-bypass-approvals-and-sandbox".into());
        }
    }
}

impl EngineAdapter for CodexAdapter {
    fn kind(&self) -> EngineKind {
        EngineKind::Codex
    }
    fn binary_name(&self) -> Option<&str> {
        Some("codex")
    }
    fn probe(&self) -> Capabilities {
        probe_binary(EngineKind::Codex, "codex", &self.cfg)
    }
    fn build_interactive_command(&self, params: &LaunchParams) -> CommandSpec {
        let mut spec = CommandSpec::new(self.program());
        spec.cwd = params.cwd.clone();
        spec.env = params.env.clone();
        match clean_session(&mut spec, &params.resume) {
            ResumeMode::None => {}
            ResumeMode::ContinueLast => {
                spec.args.push("resume".into());
                spec.args.push("--last".into());
            }
            ResumeMode::Session(id) => {
                spec.args.push("resume".into());
                spec.args.push(id);
            }
        }
        if let Some(m) = clean_config_value(&mut spec, "model", &params.model) {
            spec.args.push("-m".into());
            spec.args.push(m);
        }
        self.apply_sandbox_permission(&mut spec, params.sandbox, params.permission, params.dangerously_skip_permissions, false);
        if let Some(prompt) = &params.initial_prompt {
            if prompt.starts_with('-') {
                spec.notes.push(
                    "initial prompt diawali '-': parser codex bisa membacanya                      sebagai flag; separator '--' untuk TUI belum terverifikasi"
                        .into(),
                );
            }
            spec.args.push(prompt.clone()); // codex [PROMPT] / resume [ID] [PROMPT]
            spec.notes.push(
                "initial prompt interaktif ada di argv: terlihat lewat ps; \
                 audit tidak mendokumentasikan jalur stdin untuk TUI codex — \
                 jangan taruh memory/rahasia di initial prompt interaktif"
                    .into(),
            );
        }
        spec
    }
    fn build_headless_command(&self, task_prompt: &str, opts: &HeadlessOpts) -> Option<CommandSpec> {
        let mut spec = CommandSpec::new(self.program());
        spec.cwd = opts.cwd.clone();
        spec.env = opts.env.clone();
        spec.args.push("exec".into());
        let resuming = match clean_session(&mut spec, &opts.resume) {
            ResumeMode::None => false,
            ResumeMode::ContinueLast => {
                spec.args.push("resume".into());
                spec.args.push("--last".into());
                true
            }
            ResumeMode::Session(id) => {
                spec.args.push("resume".into());
                spec.args.push(id);
                true
            }
        };
        if opts.json_output {
            spec.args.push("--json".into()); // JSONL event stream
        }
        if let Some(m) = clean_config_value(&mut spec, "model", &opts.model) {
            spec.args.push("-m".into());
            spec.args.push(m);
        }
        self.apply_sandbox_permission(&mut spec, opts.sandbox, opts.permission, opts.dangerously_skip_permissions, true);
        if opts.print_timeout_secs.is_some() {
            spec.notes.push(
                "codex exec timeout flag UNKNOWN in audit; enforce via process timeout".into(),
            );
        }
        // Prompt lewat stdin (`exec -`, audit), BUKAN argv yang
        // terlihat di ps. Sekaligus prompt diawali '-' tidak lagi
        // bisa terbaca sebagai flag.
        spec.args.push("-".into());
        spec.stdin_data = Some(task_prompt.to_string());
        spec.notes.push("prompt dikirim via stdin (exec -), bukan argv".into());
        if resuming {
            spec.notes.push(
                "stdin '-' terdokumentasi untuk codex exec; untuk exec resume \
                 audit hanya mendokumentasikan [PROMPT] posisional — kombinasi \
                 resume + stdin belum terverifikasi live"
                    .into(),
            );
        }
        Some(spec)
    }
}

// ---------------------------------------------------------------- opencode

#[derive(Debug, Clone, Default)]
pub struct OpenCodeAdapter {
    cfg: ProbeConfig,
}

impl OpenCodeAdapter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_binary_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.cfg.binary_override = Some(path.into());
        self
    }
    /// Total probe budget across `--version` + `--help`
    /// (QA-PERF-02), not per subcommand.
    pub fn with_probe_timeout(mut self, timeout: Duration) -> Self {
        self.cfg.timeout = timeout;
        self
    }
    /// Probe cwd override (default: neutral temp dir per probe).
    pub fn with_probe_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cfg.cwd = Some(cwd.into());
        self
    }
    /// Probe env override: exact environment for `--version`/
    /// `--help` (default: minimized allowlist, no API keys).
    pub fn with_probe_env(mut self, env: Vec<(String, String)>) -> Self {
        self.cfg.env = Some(env);
        self
    }
    fn program(&self) -> String {
        self.cfg
            .binary_override
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "opencode".into())
    }
    fn apply_common(&self, spec: &mut CommandSpec, model: &Option<String>, resume: &ResumeMode, sandbox: SandboxPreference, permission: PermissionPreference, dangerous: bool) {
        if let Some(m) = clean_config_value(spec, "model", model) {
            spec.args.push("--model".into());
            spec.args.push(m);
        }
        match clean_session(spec, resume) {
            ResumeMode::None => {}
            ResumeMode::ContinueLast => spec.args.push("--continue".into()),
            ResumeMode::Session(id) => {
                spec.args.push("--session".into());
                spec.args.push(id);
            }
        }
        if sandbox != SandboxPreference::Inherit {
            spec.notes.push(
                "opencode has NO OS sandbox (audit); sandbox preference cannot be honoured \
                 by flags — isolation must come from LOCUS (container/VM/worktree)"
                    .into(),
            );
        }
        match permission {
            PermissionPreference::Inherit | PermissionPreference::Default => {}
            PermissionPreference::Auto => spec.args.push("--auto".into()),
            PermissionPreference::Plan | PermissionPreference::AcceptEdits => {
                spec.notes.push(
                    "opencode permission posture is config rules, not a CLI flag in audit; \
                     plan/accept-edits mapping UNKNOWN, omitted"
                        .into(),
                );
            }
        }
        if dangerous {
            // No --dangerously-* equivalent documented; --auto is the ceiling.
            if permission != PermissionPreference::Auto {
                spec.args.push("--auto".into());
            }
            spec.notes.push(
                "no opencode --dangerously-* flag documented; --auto (approve not-explicitly-denied) used"
                    .into(),
            );
        }
    }
}

impl EngineAdapter for OpenCodeAdapter {
    fn kind(&self) -> EngineKind {
        EngineKind::OpenCode
    }
    fn binary_name(&self) -> Option<&str> {
        Some("opencode")
    }
    fn probe(&self) -> Capabilities {
        probe_binary(EngineKind::OpenCode, "opencode", &self.cfg)
    }
    fn build_interactive_command(&self, params: &LaunchParams) -> CommandSpec {
        let mut spec = CommandSpec::new(self.program());
        spec.cwd = params.cwd.clone();
        spec.env = params.env.clone();
        self.apply_common(&mut spec, &params.model, &params.resume, params.sandbox, params.permission, params.dangerously_skip_permissions);
        if params.resume != ResumeMode::None {
            spec.notes.push(
                "bare-TUI --continue/--session documented for v1/mini; v2 bare TUI UNKNOWN per audit — probe first"
                    .into(),
            );
        }
        if params.initial_prompt.is_some() {
            // --prompt documented for `mini` only; bare TUI UNKNOWN.
            // Diabaikan total, jadi tidak bocor ke argv/ps juga.
            spec.notes.push(
                "opencode bare-TUI initial-prompt flag UNKNOWN in audit (only mini --prompt); \
                 omitted (not passed via argv either)"
                    .into(),
            );
        }
        spec.notes
            .push("opencode v1/v2 share the binary name; detect major version via probe".into());
        spec
    }
    fn build_headless_command(&self, task_prompt: &str, opts: &HeadlessOpts) -> Option<CommandSpec> {
        let mut spec = CommandSpec::new(self.program());
        spec.cwd = opts.cwd.clone();
        spec.env = opts.env.clone();
        spec.args.push("run".into());
        if opts.json_output {
            spec.args.push("--format".into());
            spec.args.push("json".into()); // NDJSON; event schema UNKNOWN per audit
        }
        self.apply_common(&mut spec, &opts.model, &opts.resume, opts.sandbox, opts.permission, opts.dangerously_skip_permissions);
        if opts.print_timeout_secs.is_some() {
            spec.notes.push(
                "opencode run has no documented timeout flag and waits on background jobs; \
                 enforce via process timeout + group kill"
                    .into(),
            );
        }
        // opencode run tidak punya jalur stdin terdokumentasi
        // (audit): message hanya argv, yang terlihat di ps.
        // Satu-satunya jalur non-argv terdokumentasi adalah
        // --file <path> (attachment). Jadi prompt ditulis runner
        // ke tempfile 0600 dan argv hanya memuat path + instruksi
        // pendek tetap untuk mengikuti file terlampir. Semantiknya
        // berubah (attachment, bukan message): model bisa saja
        // memperlakukannya sebagai konteks, bukan instruksi utama
        // — belum terverifikasi live, dicatat apa adanya.
        spec.args.push("--file".into());
        spec.args.push(PROMPT_FILE_PLACEHOLDER.into());
        spec.args.push(
            "Ikuti instruksi lengkap di file terlampir sebagai instruksi tugas utama \
             kamu, bukan sekadar referensi: baca seluruh isinya lalu kerjakan."
                .into(),
        );
        spec.prompt_file = Some(task_prompt.to_string());
        spec.notes.push(
            "prompt tidak di argv: opencode run tanpa stdin terdokumentasi, jadi prompt \
             ditulis runner ke tempfile 0600 (--file, dihapus setelah run); argv hanya \
             path + instruksi pendek. Semantik attachment vs message belum terverifikasi \
             live — model mungkin memperlakukan file sebagai konteks"
                .into(),
        );
        spec.notes.push(
            "run --format json event schema UNKNOWN per audit; parse defensively".into(),
        );
        Some(spec)
    }
}

// ---------------------------------------------------------------- external api

/// External API adapter: no engine binary. Headless execution is a
/// real HTTPS chat-completions turn implemented in [`crate::api`]
/// (curl transport); it is NOT a spawnable command, so
/// `build_headless_command` returns `None` and the CLI calls
/// [`crate::api::run_api_turn`] directly.
#[derive(Debug, Clone, Default)]
pub struct ExternalApiAdapter {
    /// Test injection: override endpoint-configured detection.
    endpoint_configured_override: Option<bool>,
}

impl ExternalApiAdapter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_endpoint_configured(mut self, configured: bool) -> Self {
        self.endpoint_configured_override = Some(configured);
        self
    }
    /// Env vars a real implementation would require. Values are never
    /// read into specs/logs by this stub (endpoint name only).
    pub fn required_env_vars(&self) -> Vec<&'static str> {
        vec![
            "LOCUS_EXTERNAL_API_ENDPOINT",
            "LOCUS_EXTERNAL_API_KEY_ENV",
            "LOCUS_EXTERNAL_API_MODEL",
        ]
    }
    fn stub_spec(&self, cwd: Option<PathBuf>, model: &Option<String>) -> CommandSpec {
        let mut spec = CommandSpec::new("locus-external-api-stub".into());
        spec.cwd = cwd;
        spec.env = self
            .required_env_vars()
            .iter()
            .map(|k| {
                let v = if *k == "LOCUS_EXTERNAL_API_MODEL" {
                    model.clone().unwrap_or_default()
                } else {
                    String::new() // caller fills; stub never reads secrets
                };
                (k.to_string(), v)
            })
            .collect();
        spec.notes.push(
            "api engine has no interactive process; do not spawn. Required env: LOCUS_EXTERNAL_API_ENDPOINT, LOCUS_EXTERNAL_API_KEY_ENV \
             (name of env var holding the key), LOCUS_EXTERNAL_API_MODEL"
                .into(),
        );
        spec
    }
}

impl EngineAdapter for ExternalApiAdapter {
    fn kind(&self) -> EngineKind {
        EngineKind::ExternalApi
    }
    fn binary_name(&self) -> Option<&str> {
        None
    }
    fn probe(&self) -> Capabilities {
        // Configured means endpoint + key-env name + model all
        // present and endpoint valid; the key value is never read.
        let configured = self
            .endpoint_configured_override
            .unwrap_or_else(|| crate::api::ApiConfig::configured(None));
        Capabilities {
            installed: configured,
            // Stub: capability-nya memang diketahui (belum ada).
            capabilities_known: true,
            version: None,
            headless: configured, // chat-completions turn via curl; no tool loop
            json_output: false,
            session_resume: false,
            mcp: false,
            sandbox: false,
            notes: vec![
                if configured {
                    "endpoint/key-env/model configured (key value not read)".into()
                } else {
                    "api not configured: set LOCUS_EXTERNAL_API_ENDPOINT, LOCUS_EXTERNAL_API_KEY_ENV, LOCUS_EXTERNAL_API_MODEL".into()
                },
                "api engine: OpenAI-compatible chat completions over HTTPS via curl; text-only, no tool/file access".into(),
            ],
        }
    }
    fn build_interactive_command(&self, params: &LaunchParams) -> CommandSpec {
        let mut spec = self.stub_spec(params.cwd.clone(), &params.model);
        spec.notes
            .push("ExternalApi has no interactive TUI".into());
        spec
    }
    fn build_headless_command(&self, _task_prompt: &str, _opts: &HeadlessOpts) -> Option<CommandSpec> {
        // Not a process: see crate::api::run_api_turn.
        None
    }
}

#[cfg(test)]
mod probe_env_tests {
    use super::*;

    #[test]
    fn allowlist_keeps_discovery_drops_secrets_and_config_overrides() {
        let vars = [
            ("PATH", "/usr/bin"),
            ("HOME", "/home/u"),
            ("LANG", "id_ID.UTF-8"),
            ("SystemRoot", "C:\\Windows"),
            ("OPENAI_API_KEY", "sk-rahasia"),
            ("ANTHROPIC_API_KEY", "sk-rahasia"),
            ("GH_TOKEN", "ghp_rahasia"),
            ("HTTPS_PROXY", "http://user:pass@proxy"),
            ("NODE_OPTIONS", "--require /tmp/evil.js"),
            ("CODEX_HOME", "/project/.codex"),
            ("XDG_CONFIG_HOME", "/project/.config"),
            ("PWD", "/project"),
            ("TMPDIR", "/project/tmp"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let env = filter_probe_env(vars, std::path::Path::new("/tmp/locus-probe-x"));
        let get = |k: &str| {
            env.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("PATH"), Some("/usr/bin"));
        assert_eq!(get("HOME"), Some("/home/u"));
        assert_eq!(get("LANG"), Some("id_ID.UTF-8"));
        assert_eq!(get("SystemRoot"), Some("C:\\Windows"));
        for dropped in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GH_TOKEN",
            "HTTPS_PROXY",
            "NODE_OPTIONS",
            "CODEX_HOME",
            "XDG_CONFIG_HOME",
        ] {
            assert_eq!(get(dropped), None, "{dropped} bocor ke probe");
        }
        // TMP*/PWD ditunjuk ke direktori probe, bukan warisan.
        for key in ["TMPDIR", "TEMP", "TMP", "PWD"] {
            assert_eq!(get(key), Some("/tmp/locus-probe-x"), "{key}");
        }
    }
}
