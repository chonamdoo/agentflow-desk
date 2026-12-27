use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use desk_protocol::{
    CreateProviderAccountRequest, DeskClient, DeskConfig, LoopbackCallbackListener,
    ProviderAccountAuthMode, ProviderLoginAttemptState, parse_expected_loopback_target,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener as TokioTcpListener, TcpStream};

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
            "af-provider-login-e2e-{}-{nanos}",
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
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind free port");
    listener.local_addr().expect("local addr").port()
}

fn find_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        if ancestor.join("server-rs/Cargo.toml").is_file() {
            return ancestor.to_path_buf();
        }
    }
    panic!(
        "could not locate repository root from {}",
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
            let bin = target_dir.join("debug").join("af-desk-server");
            assert!(
                bin.is_file(),
                "built af-desk-server missing at {}",
                bin.display()
            );
            bin
        })
        .clone();

    (server_bin, migrations_dir)
}

fn write_fake_claude_oauth(bin_dir: &Path, cb_port: u16, expected_state: &str) {
    fs::create_dir_all(bin_dir).expect("create fake bin dir");
    let claude_path = bin_dir.join("claude");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"auth login\"*)\n    echo 'https://claude.ai/oauth/authorize?client_id=test&state={expected_state}&redirect_uri=http%3A%2F%2F127.0.0.1%3A{cb_port}%2Fauth%2Fcallback'\n    sleep 15\n    ;;\n  *)\n    exit 0\n    ;;\nesac\n"
    );
    fs::write(&claude_path, script).expect("write fake claude");
    let mut perms = fs::metadata(&claude_path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&claude_path, perms).expect("chmod +x");
}

async fn send_raw_http(port: u16, raw: &str) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("connect loopback");
    stream.write_all(raw.as_bytes()).await.expect("write");
    let mut out = String::new();
    stream.read_to_string(&mut out).await.expect("read");
    out
}

#[tokio::test]
async fn real_server_remote_login_loopback_capture_relay_and_cancel_journey() {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let tmp = TempDirGuard::new();
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    let fake_bin = tmp.path().join("fake-bin");
    let lock_home = tmp.path().join("lock");
    fs::create_dir_all(&data_dir).expect("create data_dir");
    fs::create_dir_all(&home_dir).expect("create home_dir");
    fs::create_dir_all(&lock_home).expect("create lock_home");

    let cb_port = pick_free_port();
    let expected_state = "e2e-oauth-state-9700";
    write_fake_claude_oauth(&fake_bin, cb_port, expected_state);

    let port = pick_free_port();
    let token = "test-provider-login-e2e-token-123456";
    let token_file = tmp.path().join("token");
    fs::write(&token_file, token).expect("write token file");
    let mut tok_perms = fs::metadata(&token_file).expect("tok meta").permissions();
    tok_perms.set_mode(0o600);
    fs::set_permissions(&token_file, tok_perms).expect("chmod 0600");
    let path_env = format!("{}:/usr/bin:/bin", fake_bin.display());

    let child = Command::new(&server_bin)
        .args(["--host", "127.0.0.1", "--version", "0.1.0-login-e2e"])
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
        .arg(format!("login-e2e-{}", std::process::id()))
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
        let config = DeskConfig::new(&base_url, token).expect("DeskConfig");
        let candidate = DeskClient::new(config).expect("DeskClient");
        if candidate.list_provider_accounts().await.is_ok() {
            break candidate;
        }
        assert!(Instant::now() < deadline, "server failed to become ready");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    let list = client
        .list_provider_accounts()
        .await
        .expect("list_provider_accounts");
    assert_eq!(list.login_session_supported, Some(true));
    assert!(!list.account_capabilities_by_provider.is_empty());

    let created = client
        .create_provider_account(&CreateProviderAccountRequest {
            provider_kind: "claude".to_string(),
            label: Some("E2E Claude".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: Some("isolated_dir".to_string()),
            api_key: None,
            endpoint_url: None,
            default_model: None,
            default_effort: None,
        })
        .await
        .expect("create_provider_account");
    let account_id = created.account.id;

    let started = client
        .start_provider_login_session(&account_id, "e2e-req-1", false)
        .await
        .expect("start_provider_login_session");
    let attempt_id = started.attempt_id.clone();

    let poll_deadline = Instant::now() + Duration::from_secs(10);
    let auth_url = loop {
        let status = client
            .get_provider_login_session_status(&account_id, &attempt_id)
            .await
            .expect("get_provider_login_session_status");
        if let Some(url) = status.authorization_url {
            break url;
        }
        assert!(
            Instant::now() < poll_deadline,
            "timed out waiting for auth url"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    let target = parse_expected_loopback_target(&auth_url).expect("parse loopback target");
    assert_eq!(target.port, cb_port);
    assert_eq!(target.path, "/auth/callback");
    assert_eq!(target.expected_state.as_deref(), Some(expected_state));

    let listener = LoopbackCallbackListener::bind(target).expect("bind loopback listener");
    let wait_task = tokio::spawn(
        listener.wait_for_callback(Duration::from_secs(5), std::future::pending::<()>()),
    );

    let fav = send_raw_http(
        cb_port,
        &format!(
            "GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(fav.starts_with("HTTP/1.1 404 Not Found"));

    let bad_state = send_raw_http(
        cb_port,
        &format!("GET /auth/callback?code=wrong&state=bad HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert!(bad_state.starts_with("HTTP/1.1 400 Bad Request"));

    let ok = send_raw_http(
        cb_port,
        &format!("GET /auth/callback?code=e2e-code-1&state={expected_state} HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert!(ok.starts_with("HTTP/1.1 200 OK"));

    let captured = wait_task.await.expect("join listener").expect("captured");
    assert!(!format!("{captured:?}").contains("e2e-code-1"));

    let remote_cb_listener = TokioTcpListener::bind((Ipv4Addr::LOCALHOST, cb_port))
        .await
        .expect("bind mock remote callback receiver");
    let relay_receiver = tokio::spawn(async move {
        let mut saw_callback = false;
        let mut saw_success = false;
        for _ in 0..2 {
            let (mut sock, _) = remote_cb_listener.accept().await.expect("accept relay");
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            if first.starts_with("GET /auth/callback?code=e2e-code-1") {
                saw_callback = true;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{cb_port}/success\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                sock.write_all(resp.as_bytes()).await.expect("write 302");
            } else if first.starts_with("GET /success") {
                saw_success = true;
                sock.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                )
                .await
                .expect("write 200");
            }
        }
        (saw_callback, saw_success)
    });

    let relay_resp = client
        .relay_provider_login_callback(&attempt_id, captured.as_str())
        .await
        .expect("relay_provider_login_callback");
    assert!(relay_resp.ok);
    assert_eq!(relay_resp.outcome.as_deref(), Some("relayed"));

    let (saw_callback, saw_success) = relay_receiver.await.expect("join relay receiver");
    assert!(saw_callback && saw_success);

    let cancelled = client
        .cancel_provider_login_session(&account_id, &attempt_id)
        .await
        .expect("cancel_provider_login_session");
    assert_eq!(cancelled.state, ProviderLoginAttemptState::Cancelled);
}
