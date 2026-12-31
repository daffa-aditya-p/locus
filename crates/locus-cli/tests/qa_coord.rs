//! Qual round 2: messaging CLI + coordinator loop + memory trust.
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
            "locus-qa-coord-{tag}-{}-{n}-{nanos}",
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
fn run(home: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_locus"));
    cmd.arg("--home").arg(home).args(args);
    cmd.env_remove("LOCUS_HOME");
    cmd.stdin(Stdio::null());
    cmd.output().unwrap()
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
fn code(home: &Path, args: &[&str]) -> i32 {
    run(home, args).status.code().unwrap_or(-1)
}

#[test]
fn message_visibility_coordinator_semua_worker_terbatas() {
    let h = TempHome::new("msg");
    ok(&h.0, &["init"]);
    ok(&h.0, &["message", "send", "--from", "sweet", "--to", "suro", "--body", "rahasia duo"]);
    ok(&h.0, &["message", "send", "--from", "suro", "--to", "shared", "--body", "pengumuman"]);
    let coord = ok(&h.0, &["message", "list", "--as", "coordinator"]);
    assert!(coord.contains("rahasia duo") && coord.contains("pengumuman"), "{coord}");
    let dipan = ok(&h.0, &["message", "list", "--as", "dipan"]);
    assert!(!dipan.contains("rahasia duo"), "{dipan}");
    assert!(dipan.contains("pengumuman"), "{dipan}");
    assert_ne!(code(&h.0, &["message", "send", "--from", "nobody", "--to", "suro", "--body", "x"]), 0);
    assert_ne!(code(&h.0, &["message", "list"]), 0);
}

#[test]
fn coordinate_routing_cap_dan_dry_run() {
    let h = TempHome::new("coord");
    ok(&h.0, &["init"]);
    ok(&h.0, &["task", "add", "perbaiki software engineering bug"]);
    ok(&h.0, &["task", "add", "deep research paper"]);
    ok(&h.0, &["task", "add", "tugas ketiga design"]);
    let dry = ok(&h.0, &["coordinate", "--dry-run"]);
    assert!(dry.contains("[dry-run]"), "{dry}");
    let list = ok(&h.0, &["task", "list"]);
    assert!(!list.contains("in_progress"), "dry-run tidak menyimpan: {list}");
    let out = ok(&h.0, &["coordinate"]);
    assert!(out.contains("t-1 -> sweet"), "{out}");
    assert!(out.contains("t-2 -> alexandra"), "{out}");
    // Cap 2: tugas ketiga tetap todo.
    assert!(!out.contains("t-3 ->"), "{out}");
    let msgs = ok(&h.0, &["message", "list", "--as", "sweet"]);
    assert!(msgs.contains("assignment: t-1"), "{msgs}");
    // Pass kedua: cap penuh, tidak ada routing baru.
    let again = ok(&h.0, &["coordinate"]);
    assert!(again.contains("nothing to route"), "{again}");
}

#[test]
fn memory_add_trust_default_agent_user_butuh_yes() {
    let h = TempHome::new("trust");
    ok(&h.0, &["init"]);
    let out = ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "a", "--body", "b"]);
    assert!(out.contains("trust=agent"), "{out}");
    assert_ne!(
        code(&h.0, &["memory", "add", "--namespace", "shared", "--title", "c", "--body", "d", "--trust", "user"]),
        0
    );
    let out = ok(&h.0, &["memory", "add", "--namespace", "shared", "--title", "c", "--body", "d", "--trust", "user", "--yes"]);
    assert!(out.contains("trust=user"), "{out}");
    assert_ne!(
        code(&h.0, &["memory", "add", "--namespace", "shared", "--title", "e", "--body", "f", "--trust", "bogus"]),
        0
    );
}

#[cfg(unix)]
#[test]
fn approval_shim_blokir_push_dan_mcp_terinjeksi() {
    use std::os::unix::fs::PermissionsExt;
    let h = TempHome::new("shim");
    ok(&h.0, &["init"]);
    let cfg_path = h.0.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("engine = \"agy\"", "engine = \"codex\"")
        .replace("mcp_servers = []", "mcp_servers = [\"filesystem\", \"github\"]");
    std::fs::write(&cfg_path, cfg).unwrap();
    std::fs::write(
        h.0.join("mcp-servers.toml"),
        "[[servers]]\nname = \"filesystem\"\nenabled = true\ntransport = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"server-filesystem\", \"{workspace}\"]\nenv_refs = []\n\n[allowlists]\nsweet = [\"filesystem\"]\n",
    )
    .unwrap();
    let bin_dir = h.0.join("fakebin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("codex");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'codex-cli 0.0.0-fake'; exit 0; fi\necho \"ARGS:$*\"\ngit push origin main; echo \"push-exit:$?\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let work = h.0.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let launch = |home: &Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_locus"));
        cmd.arg("--home").arg(home).args([
            "launch", "--agent", "sweet", "--approve", "--headless", "--prompt", "kerja",
            "--timeout", "20", "--mcp", "--cwd",
        ]).arg(&work);
        cmd.env_remove("LOCUS_HOME");
        cmd.env("PATH", format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap_or_default()));
        cmd.stdin(Stdio::null());
        cmd.output().unwrap()
    };
    let out = launch(&h.0);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("mcp_servers.filesystem.command"), "mcp -c tidak terinjeksi: {text}");
    assert!(text.contains("push-exit:126"), "git push tidak diblokir shim: {text}");
    let list = ok(&h.0, &["approval", "list"]);
    assert!(list.contains("kind=push"), "{list}");
    let req = list.split_whitespace().next().unwrap().to_string();
    assert_ne!(code(&h.0, &["approval", "grant", &req]), 0, "grant tanpa --yes");
    ok(&h.0, &["approval", "grant", &req, "--yes"]);
    let out2 = launch(&h.0);
    let text2 = format!("{}{}", String::from_utf8_lossy(&out2.stdout), String::from_utf8_lossy(&out2.stderr));
    assert!(!text2.contains("push-exit:126"), "grant tidak terkonsumsi: {text2}");
    // Grant sekali pakai: launch ketiga diblokir lagi.
    let out3 = launch(&h.0);
    let text3 = format!("{}{}", String::from_utf8_lossy(&out3.stdout), String::from_utf8_lossy(&out3.stderr));
    assert!(text3.contains("push-exit:126"), "grant bisa dipakai ulang: {text3}");
}

#[test]
fn mcp_render_allowlist_dan_disabled() {
    let h = TempHome::new("mcp");
    ok(&h.0, &["init"]);
    let cfg_path = h.0.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("mcp_servers = []", "mcp_servers = [\"filesystem\", \"github\"]");
    std::fs::write(&cfg_path, cfg).unwrap();
    std::fs::write(
        h.0.join("mcp-servers.toml"),
        "[[servers]]\nname = \"filesystem\"\nenabled = true\ntransport = \"stdio\"\ncommand = \"npx\"\nargs = [\"{workspace}\"]\n\n[[servers]]\nname = \"github\"\nenabled = false\ntransport = \"stdio\"\ncommand = \"npx\"\nargs = []\n",
    )
    .unwrap();
    let out = ok(&h.0, &["mcp", "render", "--agent", "sweet", "--engine", "codex", "--cwd", "/tmp/ws"]);
    assert!(out.contains("[mcp_servers.filesystem]"), "{out}");
    assert!(!out.contains("github"), "disabled server ter-render: {out}");
    assert!(out.contains("/tmp/ws"), "{{workspace}} tidak diganti: {out}");
}

#[test]
fn approval_request_traversal_ditolak() {
    let h = TempHome::new("trav");
    ok(&h.0, &["init"]);
    let dir = h.0.join(".approval-requests");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("req-1.txt"),
        "id=req-../../config.toml\nkind=push\nagent=sweet\ncwd=/tmp\ncommand=git push\n",
    )
    .unwrap();
    let before = std::fs::read_to_string(h.0.join("config.toml")).unwrap();
    let list = ok(&h.0, &["approval", "list"]);
    assert!(list.contains("no pending"), "{list}");
    assert_ne!(code(&h.0, &["approval", "grant", "req-../../config.toml", "--yes"]), 0);
    assert_eq!(std::fs::read_to_string(h.0.join("config.toml")).unwrap(), before);
}
