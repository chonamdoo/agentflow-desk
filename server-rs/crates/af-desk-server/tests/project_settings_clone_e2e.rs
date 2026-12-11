#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "g47-g50-e2e-token-0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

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

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-g47-g50-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn find_real_git() -> PathBuf {
    let path_var = std::env::var_os("PATH").expect("PATH must be set");
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("git");
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("git binary not found in PATH");
}

fn run_git_ok(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test User")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test User")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn create_bare_repo_fixture(root: &Path, org: &str, repo: &str, marker_file: &str) -> PathBuf {
    let seed = root.join(format!("seed-{org}-{repo}"));
    let bare = root.join("remotes").join(org).join(format!("{repo}.git"));
    fs::create_dir_all(&seed).expect("mkdir seed");
    fs::create_dir_all(&bare).expect("mkdir bare");

    run_git_ok(&seed, &["init", "-b", "main"]);
    run_git_ok(&seed, &["config", "user.name", "Test User"]);
    run_git_ok(&seed, &["config", "user.email", "test@example.com"]);
    fs::write(seed.join(marker_file), "fixture-content\n").expect("write fixture file");
    run_git_ok(&seed, &["add", "."]);
    run_git_ok(&seed, &["commit", "-m", "seed commit"]);

    run_git_ok(&bare, &["init", "--bare", "--initial-branch=main"]);
    run_git_ok(
        &seed,
        &["push", bare.to_str().expect("bare utf8"), "main:main"],
    );
    bare
}

async fn send_req(
    port: u16,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = match json_body {
        Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
        None => bytes::Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if json_body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Full::new(bytes)).expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn spawn_in_process_server(
    root: &Path,
) -> (u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-g47-g50".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-g47-g50".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let handle = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (port, state, handle)
}

#[tokio::test]
async fn project_agent_ci_env_validates_and_persists_across_restart() {
    let root = temp_dir("ci-env-http");
    let _guard = TempDirGuard(root.clone());
    let repo_dir = root.join("local-repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    run_git_ok(&repo_dir, &["init"]);

    let (port, state, srv_task) = spawn_in_process_server(&root).await;

    for invalid in [json!("yes"), json!(null), json!(1)] {
        let (st, err) = send_req(
            port,
            "POST",
            "/api/projects",
            Some(&json!({
                "path": repo_dir.display().to_string(),
                "name": "InvalidCreate",
                "agentCiEnv": invalid,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(err["error"]["code"], "invalid_agent_ci_env");
    }

    let (st, created) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": repo_dir.display().to_string(),
            "name": "CiEnvProj",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["project"]["agentCiEnv"], json!(true));
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    for invalid in [json!("no"), json!(null), json!(0)] {
        let (st, err) = send_req(
            port,
            "PATCH",
            &format!("/api/projects/{pid}"),
            Some(&json!({ "agentCiEnv": invalid })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(err["error"]["code"], "invalid_agent_ci_env");
    }

    let (st, patched_off) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "agentCiEnv": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_off["agentCiEnv"], json!(false));

    let (st, renamed) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "name": "CiEnvProjRenamed" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(renamed["name"], json!("CiEnvProjRenamed"));
    assert_eq!(renamed["agentCiEnv"], json!(false));

    srv_task.abort();
    let _ = srv_task.await;
    drop(state);

    let (port2, state2, srv_task2) = spawn_in_process_server(&root).await;
    let (st, snap) = send_req(port2, "GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    let found = snap["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .find(|p| p["id"] == pid)
        .expect("persisted project");
    assert_eq!(found["agentCiEnv"], json!(false));

    let (st, patched_on) = send_req(
        port2,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "agentCiEnv": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_on["agentCiEnv"], json!(true));

    srv_task2.abort();
    let _ = srv_task2.await;
    drop(state2);
}

#[tokio::test]
async fn project_clone_handles_local_bare_repo_validation_and_401_fail_fast() {
    let root = temp_dir("clone-http");
    let _guard = TempDirGuard(root.clone());
    let bare = create_bare_repo_fixture(&root, "agentflow", "bare-demo", "README.md");

    let (port, state, srv_task) = spawn_in_process_server(&root).await;

    for bad_url in [
        "",
        "   ",
        "--upload-pack=evil",
        "just-a-word",
        "ftp://example.com/repo.git",
        "owner/.git",
        "https://github.com/owner/repo with space",
    ] {
        let (st, err) = send_req(
            port,
            "POST",
            "/api/projects/clone",
            Some(&json!({ "url": bad_url })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_url:?}, got {err}"
        );
        assert_eq!(err["error"]["code"], "invalid_request");
    }

    let file_url = format!("file://{}", bare.display());
    let (st, cloned) = send_req(
        port,
        "POST",
        "/api/projects/clone",
        Some(&json!({ "url": format!("  {file_url}  ") })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "clone response: {cloned}");
    let cloned_path = PathBuf::from(cloned["path"].as_str().expect("cloned path"));
    assert!(cloned_path.join(".git").exists());
    assert_eq!(
        fs::read_to_string(cloned_path.join("README.md")).expect("read cloned file"),
        "fixture-content\n"
    );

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

    let start = Instant::now();
    let (st, fail_resp) = send_req(
        port,
        "POST",
        "/api/projects/clone",
        Some(&json!({
            "url": format!("http://127.0.0.1:{auth_port}/agentflow/private.git")
        })),
    )
    .await;
    let elapsed = start.elapsed();
    stop_auth.store(true, Ordering::Relaxed);
    let _ = auth_thread.join();

    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(fail_resp["error"]["code"], "git_clone_failed");
    assert!(
        elapsed < Duration::from_secs(5),
        "git clone hung on auth prompt for {elapsed:?}"
    );

    srv_task.abort();
    let _ = srv_task.await;
    drop(state);
}

#[tokio::test]
async fn subprocess_server_expands_owner_repo_and_injects_ci_non_interactive_env() {
    let root = temp_dir("clone-subproc");
    let _guard = TempDirGuard(root.clone());
    let bare = create_bare_repo_fixture(&root, "agentflow", "shorthand-fixture", "HELLO.txt");
    let remotes_root = bare
        .parent()
        .expect("org dir")
        .parent()
        .expect("remotes dir");

    let real_git = find_real_git();
    let bin_dir = root.join("bin");
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let fake_home = root.join("home");
    let parent_dir = root.join("clones-parent");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&parent_dir).expect("mkdir parent");

    let env_log = root.join("git-env.log");
    let git_shim = bin_dir.join("git");
    let shim_body = format!(
        "#!/bin/sh\n{{ printf 'CI=%s\\nGIT_TERMINAL_PROMPT=%s\\nGCM_INTERACTIVE=%s\\nSSH_ASKPASS_REQUIRE=%s\\nGIT_ASKPASS=%s\\nSSH_ASKPASS=%s\\nAF_PUBLISH_GIT_USERNAME=%s\\nAF_PUBLISH_GIT_PASSWORD=%s\\nAFDESK_TOKEN=%s\\nARGS=%s\\n' \"${{CI:-}}\" \"${{GIT_TERMINAL_PROMPT:-}}\" \"${{GCM_INTERACTIVE:-}}\" \"${{SSH_ASKPASS_REQUIRE:-}}\" \"${{GIT_ASKPASS:-}}\" \"${{SSH_ASKPASS:-}}\" \"${{AF_PUBLISH_GIT_USERNAME:-}}\" \"${{AF_PUBLISH_GIT_PASSWORD:-}}\" \"${{AFDESK_TOKEN:-}}\" \"$*\"; }} >> \"{}\"\nexec \"{}\" \"$@\"\n",
        env_log.display(),
        real_git.display()
    );
    fs::write(&git_shim, shim_body).expect("write git shim");
    #[cfg(unix)]
    fs::set_permissions(&git_shim, fs::Permissions::from_mode(0o755)).expect("chmod git shim");

    let askpass_hang = root.join("hang-askpass.sh");
    fs::write(&askpass_hang, "#!/bin/sh\nsleep 30\n").expect("write askpass");
    #[cfg(unix)]
    fs::set_permissions(&askpass_hang, fs::Permissions::from_mode(0o755)).expect("chmod askpass");

    let orig_path = std::env::var_os("PATH").unwrap_or_default();
    let mut joined_paths = vec![bin_dir];
    joined_paths.extend(std::env::split_paths(&orig_path));
    let test_path = std::env::join_paths(joined_paths).expect("join PATH");

    let mut child =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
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
                migrations_dir().to_str().expect("migrations utf8"),
            ])
            .env("PATH", test_path)
            .env("AFDESK_TOKEN", TEST_TOKEN)
            .env("AFDESK_HOME", &root)
            .env("AF_DESK_HOME", &root)
            .env("HOME", &fake_home)
            .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
            .env("GIT_ASKPASS", &askpass_hang)
            .env("SSH_ASKPASS", &askpass_hang)
            .env("AF_PUBLISH_GIT_USERNAME", "forbidden-user")
            .env("AF_PUBLISH_GIT_PASSWORD", "forbidden-pass")
            .env_remove("CODEDEN_GIT_CREDENTIAL_FILE")
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.file://{}/.insteadOf", remotes_root.display()),
            )
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let _child_guard = ChildGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready");
    assert!(n > 0, "af-desk-server exited early");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let port = ready["port"].as_u64().expect("port") as u16;

    let (st, resp) = send_req(
        port,
        "POST",
        "/api/projects/clone",
        Some(&json!({
            "url": "agentflow/shorthand-fixture",
            "parentDir": parent_dir.display().to_string(),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "shorthand clone failed: {resp}");
    let cloned_path = PathBuf::from(resp["path"].as_str().expect("path"));
    assert_eq!(cloned_path, parent_dir.join("shorthand-fixture"));
    assert_eq!(
        fs::read_to_string(cloned_path.join("HELLO.txt")).expect("read cloned"),
        "fixture-content\n"
    );

    let logged = fs::read_to_string(&env_log).expect("read git env log");
    let clone_stanza = logged
        .split("CI=")
        .skip(1)
        .map(|part| format!("CI={part}"))
        .find(|stanza| stanza.contains("ARGS=clone -- "))
        .unwrap_or_else(|| panic!("missing git clone stanza in log: {logged}"));
    assert!(clone_stanza.contains("CI=true\n"), "logged: {clone_stanza}");
    assert!(
        clone_stanza.contains("GIT_TERMINAL_PROMPT=0\n"),
        "logged: {clone_stanza}"
    );
    assert!(
        clone_stanza.contains("GCM_INTERACTIVE=never\n"),
        "logged: {clone_stanza}"
    );
    assert!(
        clone_stanza.contains("SSH_ASKPASS_REQUIRE=never\n"),
        "logged: {clone_stanza}"
    );
    assert!(
        clone_stanza.contains("GIT_ASKPASS=\n"),
        "logged: {clone_stanza}"
    );
    assert!(
        clone_stanza.contains("SSH_ASKPASS=\n"),
        "logged: {clone_stanza}"
    );
    assert!(
        clone_stanza.contains("AF_PUBLISH_GIT_USERNAME=\n"),
        "logged: {clone_stanza}"
    );
    assert!(
        clone_stanza.contains("AF_PUBLISH_GIT_PASSWORD=\n"),
        "logged: {clone_stanza}"
    );
    assert!(
        clone_stanza.contains("AFDESK_TOKEN=\n"),
        "logged: {clone_stanza}"
    );
    assert!(!clone_stanza.contains(TEST_TOKEN), "logged: {clone_stanza}");
    assert!(
        clone_stanza.contains("https://github.com/agentflow/shorthand-fixture.git"),
        "logged: {clone_stanza}"
    );
}
