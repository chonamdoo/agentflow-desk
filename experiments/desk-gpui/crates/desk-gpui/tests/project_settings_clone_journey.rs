#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::af_ops::validate_clone_url;
use desk_protocol::{DeskClient, DeskConfig, DeskError, ProjectAddFailure, ProjectSettingsPatch};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const TOKEN: &str = "g47-g50-gpui-journey-token-0123456789abcdef";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn resolve_server_binary() -> PathBuf {
    if let Some(bin) = std::env::var_os("AFDESK_SERVER_BIN")
        .or_else(|| std::env::var_os("AF_DESK_SERVER_BIN"))
        .filter(|v| !v.is_empty())
    {
        let path = PathBuf::from(bin);
        assert!(path.is_file(), "missing server bin: {}", path.display());
        return path;
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let candidate = target_dir.join("debug/af-desk-server");
    if candidate.is_file() {
        return candidate;
    }
    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server"])
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    assert!(
        candidate.is_file(),
        "af-desk-server binary missing after build at {}",
        candidate.display()
    );
    candidate
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "GPUI Journey")
        .env("GIT_AUTHOR_EMAIL", "gpui-journey@example.com")
        .env("GIT_COMMITTER_NAME", "GPUI Journey")
        .env("GIT_COMMITTER_EMAIL", "gpui-journey@example.com")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn create_bare_repo_fixture(root: &Path, org: &str, repo: &str, marker: &str) -> PathBuf {
    let seed = root.join(format!("seed-{org}-{repo}"));
    let bare = root.join("remotes").join(org).join(format!("{repo}.git"));
    fs::create_dir_all(&seed).expect("mkdir seed");
    fs::create_dir_all(&bare).expect("mkdir bare");

    run_git(&seed, &["init", "-b", "main"]);
    run_git(&seed, &["config", "user.name", "GPUI Journey"]);
    run_git(&seed, &["config", "user.email", "gpui-journey@example.com"]);
    fs::write(seed.join(marker), "gpui-bare-fixture\n").expect("write marker");
    run_git(&seed, &["add", "."]);
    run_git(&seed, &["commit", "-m", "fixture commit"]);

    run_git(&bare, &["init", "--bare", "--initial-branch=main"]);
    run_git(
        &seed,
        &["push", bare.to_str().expect("bare utf8"), "main:main"],
    );
    bare
}

fn spawn_server_subprocess(
    server_bin: &Path,
    root: &Path,
    remotes_root: &Path,
) -> (ChildGuard, String, u16) {
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let fake_home = root.join("home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");

    let mut child = Command::new(server_bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_home.to_str().expect("lock utf8"),
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations utf8"),
        ])
        .env("AFDESK_TOKEN", TOKEN)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", &fake_home)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("GIT_CONFIG_COUNT", "1")
        .env(
            "GIT_CONFIG_KEY_0",
            format!("url.file://{}/.insteadOf", remotes_root.display()),
        )
        .env("GIT_CONFIG_VALUE_0", "https://github.com/")
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let guard = ChildGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready");
    assert!(n > 0, "server exited early");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let base_url = ready["url"].as_str().expect("ready url").to_string();
    let port = ready["port"].as_u64().expect("ready port") as u16;
    (guard, base_url, port)
}

async fn http_get_json(port: u16, path: &str) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let head = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.expect("write head");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header separator");
    let head_str = String::from_utf8_lossy(&raw[..split]);
    let status: u16 = head_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .expect("http status");
    let parsed = serde_json::from_slice(&raw[split + 4..]).unwrap_or(Value::Null);
    (status, parsed)
}

async fn http_post_json(port: u16, path: &str, payload: &Value) -> (u16, Value) {
    let body = serde_json::to_vec(payload).expect("encode json");
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.expect("write head");
    stream.write_all(&body).await.expect("write body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header separator");
    let head_str = String::from_utf8_lossy(&raw[..split]);
    let status: u16 = head_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .expect("http status");
    let parsed = serde_json::from_slice(&raw[split + 4..]).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn desk_client_clones_shorthand_from_bare_fixture_and_persists_agent_ci_env() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g47-g50-gpui-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&root).expect("mkdir root");
    let _tmp_guard = TempDirGuard(root.clone());

    let bare = create_bare_repo_fixture(&root, "agentflow", "gpui-bare-repo", "MARKER.md");
    let remotes_root = bare
        .parent()
        .expect("org dir")
        .parent()
        .expect("remotes dir");

    let shorthand = validate_clone_url("  agentflow/gpui-bare-repo  ").expect("valid shorthand");
    assert_eq!(shorthand, "agentflow/gpui-bare-repo");

    let server_bin = resolve_server_binary();
    let (guard1, base_url1, port1) = spawn_server_subprocess(&server_bin, &root, remotes_root);
    let client1 =
        DeskClient::new(DeskConfig::new(&base_url1, TOKEN).expect("cfg")).expect("client");

    let cloned_path_str = client1
        .clone_project(&shorthand)
        .await
        .expect("clone via shorthand");
    let cloned_path = PathBuf::from(&cloned_path_str);
    assert!(cloned_path.join(".git").exists());
    assert_eq!(
        fs::read_to_string(cloned_path.join("MARKER.md")).expect("read marker"),
        "gpui-bare-fixture\n"
    );

    let (st, created) = http_post_json(
        port1,
        "/api/projects",
        &json!({ "path": cloned_path_str, "name": "ClonedBareProj" }),
    )
    .await;
    assert_eq!(st, 201, "create project failed: {created}");
    assert_eq!(created["project"]["agentCiEnv"], json!(true));
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let patched_off = client1
        .patch_project_settings(
            &pid,
            &ProjectSettingsPatch {
                agent_ci_env: Some(false),
                ..Default::default()
            },
        )
        .await
        .expect("patch agentCiEnv=false");
    assert_eq!(patched_off.agent_ci_env, Some(false));

    let auth_listener = TcpListener::bind("127.0.0.1:0").expect("bind auth listener");
    let auth_port = auth_listener.local_addr().expect("auth addr").port();
    let stop_auth = Arc::new(AtomicBool::new(false));
    let stop_auth_bg = Arc::clone(&stop_auth);
    let auth_thread = std::thread::spawn(move || {
        let _ = auth_listener.set_nonblocking(true);
        while !stop_auth_bg.load(Ordering::Relaxed) {
            match auth_listener.accept() {
                Ok((mut stream, _)) => {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let _ = stream.write_all(
                        b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"git\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let t0 = Instant::now();
    let clone_err = client1
        .clone_project(&format!(
            "http://127.0.0.1:{auth_port}/agentflow/locked.git"
        ))
        .await
        .expect_err("401 clone must fail fast");
    let elapsed = t0.elapsed();
    stop_auth.store(true, Ordering::Relaxed);
    let _ = auth_thread.join();
    assert!(
        elapsed < Duration::from_secs(5),
        "clone hung on 401 auth prompt for {elapsed:?}"
    );
    match &clone_err {
        DeskError::HttpStatus { status, .. } => assert_eq!(*status, 502),
        other => panic!("expected HttpStatus 502, got {other:?}"),
    }
    let modal_failure = ProjectAddFailure::from_desk_error(clone_err, None);
    assert!(modal_failure.summary_ko.contains("502"));
    assert!(modal_failure.raw_detail.is_some());

    drop(guard1);

    let (guard2, base_url2, port2) = spawn_server_subprocess(&server_bin, &root, remotes_root);
    let (st, snap) = http_get_json(port2, "/api/snapshot").await;
    assert_eq!(st, 200);
    let persisted = snap["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|p| p["id"] == pid)
        .expect("persisted project after restart");
    assert_eq!(persisted["agentCiEnv"], json!(false));

    let client2 =
        DeskClient::new(DeskConfig::new(&base_url2, TOKEN).expect("cfg")).expect("client");
    let patched_on = client2
        .patch_project_settings(
            &pid,
            &ProjectSettingsPatch {
                agent_ci_env: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("patch agentCiEnv=true");
    assert_eq!(patched_on.agent_ci_env, Some(true));

    drop(guard2);
}
