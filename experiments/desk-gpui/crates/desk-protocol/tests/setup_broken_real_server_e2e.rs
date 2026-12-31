#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{BrokenExecutableCode, DeskClient, DeskConfig, SetupCheckState};
use serde_json::Value;
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "setup-broken-real-server-token-0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildServer {
    child: Child,
    port: u16,
    base_url: String,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn temp_dir(label: &str) -> TempDirGuard {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-proto-setup-broken-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    TempDirGuard(dir)
}

fn find_repo_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        if ancestor.join("server-rs/Cargo.toml").is_file()
            && ancestor
                .join("server-rs/crates/af-desk-db/migrations")
                .is_dir()
        {
            return ancestor.to_path_buf();
        }
    }
    panic!(
        "failed to locate repository root from {}",
        manifest_dir.display()
    );
}

fn resolve_server_and_migrations() -> (PathBuf, PathBuf) {
    static SERVER_BIN: OnceLock<PathBuf> = OnceLock::new();
    let repo_root = find_repo_root();
    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    assert!(migrations_dir.is_dir(), "missing migrations dir");

    let server_bin = SERVER_BIN
        .get_or_init(|| {
            for key in ["AF_DESK_SERVER_BIN", "AFDESK_SERVER_BIN"] {
                if let Ok(raw) = std::env::var(key) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() {
                        let p = PathBuf::from(trimmed);
                        let abs = if p.is_absolute() {
                            p
                        } else {
                            repo_root.join(p)
                        };
                        assert!(abs.is_file(), "{key} does not exist: {}", abs.display());
                        return abs;
                    }
                }
            }

            let target_dir = std::env::var("CARGO_TARGET_DIR")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(|v| {
                    let p = PathBuf::from(v);
                    if p.is_absolute() {
                        p
                    } else {
                        repo_root.join(p)
                    }
                })
                .unwrap_or_else(|| repo_root.join("server-rs/target"));

            let manifest = repo_root.join("server-rs/Cargo.toml");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
            let status = Command::new(cargo)
                .current_dir(&repo_root)
                .args([
                    "build",
                    "--locked",
                    "--quiet",
                    "--manifest-path",
                    &manifest.display().to_string(),
                    "--target-dir",
                    &target_dir.display().to_string(),
                    "-p",
                    "af-desk-server",
                    "--bin",
                    "af-desk-server",
                ])
                .status()
                .expect("build af-desk-server binary");
            assert!(status.success(), "cargo build af-desk-server failed");

            let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            let built = target_dir.join("debug").join(exe);
            assert!(
                built.is_file(),
                "built server binary missing at {}",
                built.display()
            );
            built
        })
        .clone();

    (server_bin, migrations_dir)
}

async fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    lock_dir: &Path,
    home_dir: &Path,
    fake_bin: &Path,
) -> ChildServer {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let xdg_state = root.join("xdg-state");
    fs::create_dir_all(&xdg_state).expect("xdg state dir");

    let mut cmd = Command::new(&server_bin);
    cmd.env("HOME", home_dir)
        .env("AFDESK_HOME", data_dir)
        .env("XDG_STATE_HOME", &xdg_state)
        .env_remove("AF_BIN")
        .env_remove("AFDESK_B_OFF")
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token"),
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    cmd.env_remove("AGENT_FLOW_STATE_ROOT")
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", fake_bin)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1");

    let child = cmd.spawn().expect("spawn af-desk-server");
    let mut srv = ChildServer {
        child,
        port: 0,
        base_url: String::new(),
    };
    let stdout = srv.child.stdout.take().expect("stdout pipe");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;
    srv.base_url = format!("http://127.0.0.1:{}", srv.port);

    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if TcpStream::connect(("127.0.0.1", srv.port)).await.is_ok()
            && client.get_snapshot().await.is_ok()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    srv
}

#[tokio::test]
async fn real_server_setup_status_reports_broken_installs_to_desk_client() {
    let root_guard = temp_dir("journey");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    let fake_bin = root.join("fake-bin");
    for dir in [&data_dir, &lock_dir, &home_dir, &fake_bin] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let claude_link = fake_bin.join("claude");
    std::os::unix::fs::symlink(
        "../lib/node_modules/@anthropic-ai/claude-code/cli.js",
        &claude_link,
    )
    .expect("dangling claude link");
    let codex_copy = fake_bin.join("codex");
    fs::write(&codex_copy, "#!/bin/sh\necho codex-cli 0.160.0\n").expect("write codex");
    fs::set_permissions(&codex_copy, fs::Permissions::from_mode(0o644)).expect("chmod codex");

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, &fake_bin).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let status = client.get_setup_status(true).await.expect("setup status");
    let check = |id: &str| {
        status
            .checks
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing {id} check"))
            .clone()
    };

    let claude = check("claude");
    assert_eq!(claude.state, SetupCheckState::Error);
    assert!(!claude.installed);
    assert!(claude.is_broken_install());
    assert_eq!(claude.executable_path, None);
    assert_eq!(claude.logged_in, None);
    assert_eq!(claude.version, None);
    assert_eq!(claude.detail, None);
    assert_eq!(
        claude.fix.as_ref().map(|f| f.kind.as_str()),
        Some("install")
    );
    assert_eq!(claude.broken.len(), 1);
    let link = &claude.broken[0];
    assert_eq!(link.path, claude_link.display().to_string());
    assert_eq!(link.code, Some(BrokenExecutableCode::DanglingLink));
    assert_eq!(link.reason, "없는 파일을 가리킵니다");
    assert!(
        link.target
            .as_deref()
            .unwrap_or("")
            .ends_with("lib/node_modules/@anthropic-ai/claude-code/cli.js")
    );
    assert!(claude.message.contains(&format!(
        "설치되어 있지만 깨졌습니다: `{}` 없는 파일을 가리킵니다",
        claude_link.display()
    )));

    let codex = check("codex");
    assert_eq!(codex.state, SetupCheckState::Error);
    assert!(codex.is_broken_install());
    assert_eq!(codex.broken.len(), 1);
    assert_eq!(codex.broken[0].path, codex_copy.display().to_string());
    assert_eq!(
        codex.broken[0].code,
        Some(BrokenExecutableCode::NotExecutable)
    );
    assert_eq!(codex.broken[0].reason, "실행 권한이 없습니다");
    assert_eq!(codex.broken[0].target, None);

    let agy = check("agy");
    assert_eq!(agy.state, SetupCheckState::Missing);
    assert!(!agy.installed);
    assert!(agy.broken.is_empty());
    assert!(!agy.is_broken_install());

    let raw: Value = reqwest::Client::builder()
        .gzip(false)
        .build()
        .unwrap()
        .get(format!("{}/api/setup/status", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .send()
        .await
        .expect("raw setup status")
        .json()
        .await
        .expect("raw json");
    let raw_claude = raw["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "claude")
        .expect("raw claude");
    assert_eq!(
        serde_json::to_value(&claude.broken).expect("serialize broken"),
        raw_claude["broken"]
    );
    let raw_agy = raw["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "agy")
        .expect("raw agy");
    assert!(raw_agy.get("broken").is_none());
    assert!(!status.ready);
}
