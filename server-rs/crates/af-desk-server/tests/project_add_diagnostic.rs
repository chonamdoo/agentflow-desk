#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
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
        "af-desk-proj-add-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    TempDirGuard(dir)
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_req(
    port: u16,
    method: Method,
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

async fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    lock_dir: &Path,
    home_dir: &Path,
    state_root_env: Option<&str>,
) -> ChildServer {
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let xdg_state = root.join("xdg-state");
    fs::create_dir_all(&xdg_state).expect("xdg state dir");

    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("HOME", home_dir)
        .env("XDG_STATE_HOME", &xdg_state)
        .env_remove("AF_BIN")
        .env_remove("AFDESK_B_OFF")
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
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

    if let Some(state_root) = state_root_env {
        cmd.env("AGENT_FLOW_STATE_ROOT", state_root);
    } else {
        cmd.env_remove("AGENT_FLOW_STATE_ROOT");
    }

    let child = cmd.spawn().expect("spawn af-desk-server");
    let mut srv = ChildServer { child, port: 0 };
    let stdout = srv.child.stdout.take().expect("stdout pipe");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", srv.port)).await {
            drop(stream);
            let (st, _) = send_req(srv.port, Method::GET, "/api/health", None).await;
            if st == StatusCode::OK {
                break;
            }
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
async fn real_server_project_add_fails_closed_with_structured_diagnostic_and_succeeds_when_locked()
{
    let root_guard = temp_dir("e2e");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    let state_root = root.join("state-root");
    let repo_dir = root.join("sample-repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&state_root).expect("mkdir state-root");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let repo_str = repo_dir.display().to_string();
    let expected_lock = data_dir.join("tools.lock.json");

    let (st_missing, body_missing) = send_req(
        srv.port,
        Method::POST,
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st_missing, StatusCode::BAD_GATEWAY);
    assert_eq!(body_missing["error"]["code"], "tools_lock_missing");
    assert_eq!(body_missing["diagnostic"]["code"], "tools_lock_missing");
    assert_eq!(
        body_missing["diagnostic"]["expectedLockPath"],
        expected_lock.display().to_string()
    );
    assert_eq!(
        body_missing["diagnostic"]["remediationCommand"],
        "af tools resolve"
    );
    assert_eq!(body_missing["diagnostic"]["envVarHint"], "AF_BIN");
    assert!(
        !repo_dir.join(".agent-flow").exists(),
        "tools_lock_missing must not touch repo .agent-flow"
    );
    assert!(
        !data_dir.join("af-calls.jsonl").exists(),
        "tools_lock_missing must not log af-calls.jsonl"
    );

    let (st_proj_0, proj_0) = send_req(srv.port, Method::GET, "/api/projects", None).await;
    assert_eq!(st_proj_0, StatusCode::OK);
    assert_eq!(proj_0.as_array().map(Vec::len), Some(0));

    fs::write(&expected_lock, "{invalid json").expect("write invalid lock");
    let (st_invalid, body_invalid) = send_req(
        srv.port,
        Method::POST,
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st_invalid, StatusCode::BAD_GATEWAY);
    assert_eq!(body_invalid["error"]["code"], "tools_lock_invalid");
    assert_eq!(body_invalid["diagnostic"]["code"], "tools_lock_invalid");
    assert_eq!(
        body_invalid["diagnostic"]["expectedLockPath"],
        expected_lock.display().to_string()
    );
    assert_eq!(
        body_invalid["diagnostic"]["remediationCommand"],
        "af tools resolve"
    );
    assert_eq!(body_invalid["diagnostic"]["envVarHint"], "AF_BIN");

    let non_exec_af = root.join("af-non-exec");
    fs::write(&non_exec_af, "#!/bin/sh\nexit 0\n").expect("write non-exec");
    fs::set_permissions(&non_exec_af, fs::Permissions::from_mode(0o644)).expect("chmod 644");
    fs::write(
        &expected_lock,
        json!({ "schema": 1, "af": { "path": non_exec_af.display().to_string() } }).to_string(),
    )
    .expect("write lock for non-exec");
    let (st_non_exec, body_non_exec) = send_req(
        srv.port,
        Method::POST,
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st_non_exec, StatusCode::BAD_GATEWAY);
    assert_eq!(body_non_exec["error"]["code"], "af_not_executable");
    assert_eq!(body_non_exec["diagnostic"]["code"], "af_not_executable");
    assert_eq!(
        body_non_exec["diagnostic"]["expectedLockPath"],
        expected_lock.display().to_string()
    );
    assert_eq!(
        body_non_exec["diagnostic"]["remediationCommand"],
        "af tools resolve"
    );
    assert_eq!(body_non_exec["diagnostic"]["envVarHint"], "AF_BIN");

    let fake_af = root.join("af-stub");
    let mode_file = root.join("af-mode.txt");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"state-root\" ]; then\n\
           echo '{{\"resolved\":\"{}\"}}'\n\
           exit 0\n\
         fi\n\
         MODE=$(cat \"{}\" 2>/dev/null || echo ok)\n\
         if [ \"$MODE\" = \"kit_upgrade_blocked\" ]; then\n\
           echo 'af: kit_upgrade_blocked: unfinished run run-9 exists' >&2\n\
           exit 78\n\
         fi\n\
         if [ \"$MODE\" = \"state_root_mismatch\" ]; then\n\
           echo '{{\"refused\":\"state_root_mismatch\",\"message\":\"state root differs\"}}'\n\
           exit 2\n\
         fi\n\
         printf '{{\"added\":true,\"kit\":{{\"action\":\"installed\",\"capabilities\":[\"afdesk/5\"],\"differs_from_machine\":false,\"digest\":\"{sha}\",\"version\":\"2.0.0\"}},\"project\":{{\"id\":\"proj-diag-1\",\"path\":\"%s\"}}}}\\n' \"$3\"\n\
         exit 0\n",
        state_root.display(),
        mode_file.display(),
        sha = "a".repeat(64),
    );
    fs::write(&fake_af, script).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    fs::write(
        &expected_lock,
        json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
    )
    .expect("write valid lock");

    fs::write(&mode_file, "kit_upgrade_blocked").expect("set mode blocked");
    let (st_blocked, body_blocked) = send_req(
        srv.port,
        Method::POST,
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st_blocked, StatusCode::CONFLICT);
    assert_eq!(body_blocked["error"]["code"], "kit_upgrade_blocked");
    assert_eq!(body_blocked["diagnostic"]["code"], "kit_upgrade_blocked");
    assert_eq!(body_blocked["diagnostic"]["exitCode"], 78);

    fs::write(&mode_file, "state_root_mismatch").expect("set mode mismatch");
    let (st_mismatch, body_mismatch) = send_req(
        srv.port,
        Method::POST,
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st_mismatch, StatusCode::CONFLICT);
    assert_eq!(body_mismatch["error"]["code"], "state_root_mismatch");
    assert_eq!(body_mismatch["diagnostic"]["code"], "state_root_mismatch");
    assert_eq!(body_mismatch["diagnostic"]["exitCode"], 2);

    let (st_proj_before_ok, proj_before_ok) =
        send_req(srv.port, Method::GET, "/api/projects", None).await;
    assert_eq!(st_proj_before_ok, StatusCode::OK);
    assert_eq!(proj_before_ok.as_array().map(Vec::len), Some(0));

    fs::write(&mode_file, "ok").expect("set mode ok");
    let (st_ok, body_ok) = send_req(
        srv.port,
        Method::POST,
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);
    assert_eq!(body_ok["code"], 0);
    assert_eq!(body_ok["registration"]["project"]["id"], "proj-diag-1");

    let (st_proj_after, proj_after) = send_req(srv.port, Method::GET, "/api/projects", None).await;
    assert_eq!(st_proj_after, StatusCode::OK);
    let list = proj_after.as_array().expect("projects array");
    assert!(
        list.iter()
            .any(|p| p["id"] == "proj-diag-1" && p["path"] == repo_str),
        "positive project-add must sync into SQLite: {proj_after}"
    );
    let audit = fs::read_to_string(data_dir.join("af-calls.jsonl")).expect("read audit log");
    assert!(audit.contains("project") && audit.contains("add"));

    drop(srv);

    let sr_root_guard = temp_dir("state-root-err");
    let sr_root = &sr_root_guard.0;
    let sr_data = sr_root.join("data");
    let sr_lock = sr_root.join("lock");
    let sr_home = sr_root.join("user-home");
    fs::create_dir_all(&sr_data).expect("mkdir sr data");
    fs::create_dir_all(&sr_lock).expect("mkdir sr lock");
    fs::create_dir_all(&sr_home).expect("mkdir sr home");
    let sr_srv = spawn_isolated_server(
        sr_root,
        &sr_data,
        &sr_lock,
        &sr_home,
        Some("relative/state"),
    )
    .await;
    let (st_sr, body_sr) = send_req(
        sr_srv.port,
        Method::POST,
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st_sr, StatusCode::BAD_GATEWAY);
    assert_eq!(body_sr["error"]["code"], "state_root_resolution_failed");
    assert_eq!(body_sr["diagnostic"]["envVarHint"], "AGENT_FLOW_STATE_ROOT");
    assert!(body_sr["diagnostic"].get("expectedLockPath").is_none());
    assert!(body_sr["diagnostic"].get("remediationCommand").is_none());
}
