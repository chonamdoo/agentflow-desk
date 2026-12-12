use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, ProviderCliUpdateOutcome, ProviderCliUpdateState};

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "af-provider-cli-e2e-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create tempdir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pick_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind free port");
    listener.local_addr().expect("local addr").port()
}

fn find_server_bin() -> PathBuf {
    if let Ok(path) = std::env::var("AFDESK_SERVER_BIN") {
        let pb = PathBuf::from(path);
        if pb.is_file() {
            return pb;
        }
    }
    let fallback = PathBuf::from("/tmp/af-target-w7-p6ui/debug/af-desk-server");
    if fallback.is_file() {
        return fallback;
    }
    panic!("AFDESK_SERVER_BIN not set and fallback binary not found");
}

fn write_fake_claude(bin_dir: &Path, ver_file: &Path) {
    fs::create_dir_all(bin_dir).expect("create fake bin dir");
    fs::write(ver_file, "1.0.0\n").expect("write initial version");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  read -r ver < \"{}\"\n  printf '%s (Claude Code)\\n' \"$ver\"\n  exit 0\nfi\nif [ \"$1\" = \"update\" ]; then\n  printf '2.0.0\\n' > \"{}\"\n  printf 'Updated to 2.0.0\\n'\n  exit 0\nfi\nexit 0\n",
        ver_file.display(),
        ver_file.display(),
    );
    let claude_path = bin_dir.join("claude");
    fs::write(&claude_path, script).expect("write fake claude");
    let mut perms = fs::metadata(&claude_path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&claude_path, perms).expect("chmod +x");
}

#[tokio::test]
async fn real_server_provider_cli_update_polls_to_idle_and_reinstall_surfaces_error() {
    let server_bin = find_server_bin();
    let tmp = TempDirGuard::new();
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    let fake_bin = tmp.path().join("fake-bin");
    let ver_file = tmp.path().join("claude-version.txt");
    fs::create_dir_all(&data_dir).expect("create data_dir");
    fs::create_dir_all(&home_dir).expect("create home_dir");
    write_fake_claude(&fake_bin, &ver_file);

    let port = pick_free_port();
    let token = "test-provider-cli-update-token-123456";
    let token_file = tmp.path().join("token");
    fs::write(&token_file, token).expect("write token file");
    let mut tok_perms = fs::metadata(&token_file).expect("tok meta").permissions();
    tok_perms.set_mode(0o600);
    fs::set_permissions(&token_file, tok_perms).expect("chmod 0600");
    let lock_home = tmp.path().join("lock");
    fs::create_dir_all(&lock_home).expect("create lock_home");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    let path_env = format!("{}:/usr/bin:/bin", fake_bin.display());

    let child = Command::new(&server_bin)
        .args(["--host", "127.0.0.1", "--version", "0.1.0-cli-e2e"])
        .arg("--port")
        .arg(port.to_string())
        .arg("--token-file")
        .arg(&token_file)
        .arg("--lock-home")
        .arg(&lock_home)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .arg("--instance-id")
        .arg(format!("cli-update-e2e-{}", std::process::id()))
        .env_clear()
        .env("PATH", &path_env)
        .env("HOME", &home_dir)
        .env("XDG_CONFIG_HOME", tmp.path().join("xdg-config"))
        .env("XDG_STATE_HOME", tmp.path().join("xdg-state"))
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &fake_bin)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let _guard = ChildGuard(child);

    let base_url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    let client = loop {
        if let Ok(raw_token) = fs::read_to_string(&token_file) {
            let trimmed = raw_token.trim();
            if !trimmed.is_empty() {
                let config = DeskConfig::new(&base_url, trimmed).expect("DeskConfig");
                let candidate = DeskClient::new(config).expect("DeskClient");
                if candidate.get_provider_cli_update("claude").await.is_ok() {
                    break candidate;
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "af-desk-server did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    };

    let initial = client
        .get_provider_cli_update("claude")
        .await
        .expect("initial GET /api/providers/claude/update");
    assert!(initial.installed);
    assert_eq!(initial.current_version.as_deref(), Some("1.0.0"));
    assert_eq!(initial.state, ProviderCliUpdateState::Idle);

    let triggered = client
        .trigger_provider_cli_update("claude")
        .await
        .expect("POST /api/providers/claude/update");
    assert_eq!(triggered.state, ProviderCliUpdateState::Updating);

    let poll_deadline = Instant::now() + Duration::from_secs(20);
    let completed = loop {
        let status = client
            .get_provider_cli_update("claude")
            .await
            .expect("poll GET /api/providers/claude/update");
        if status.state == ProviderCliUpdateState::Idle {
            break status;
        }
        assert!(
            Instant::now() < poll_deadline,
            "update did not finish in time"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    };

    assert_eq!(completed.current_version.as_deref(), Some("2.0.0"));
    let last = completed.last_update.expect("lastUpdate recorded");
    assert_eq!(last.outcome, ProviderCliUpdateOutcome::Updated);
    assert_eq!(last.before_version.as_deref(), Some("1.0.0"));
    assert_eq!(last.after_version.as_deref(), Some("2.0.0"));

    let reinstall_err = client
        .reinstall_af_root("/nonexistent/af/repo")
        .await
        .expect_err("reinstall_af_root must surface error on non-zero/failed install");
    assert!(!reinstall_err.to_string().trim().is_empty());
}
