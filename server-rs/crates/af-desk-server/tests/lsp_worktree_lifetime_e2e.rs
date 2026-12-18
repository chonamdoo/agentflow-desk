#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "lsp-worktree-lifetime-e2e-token-0123456789";
const FIXTURE_ENV: &str = "AF_TEST_LSP_WORKTREE_LIFETIME_ROOT";
const TEST_NAME: &str = "archiving_session_stops_lsp_of_removed_worktree_only";

const FAKE_LSP_PY: &str = r#"import json, os, sys

def send(obj):
    raw = json.dumps(obj).encode("utf-8")
    sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
    sys.stdout.buffer.flush()

def read_msg():
    size = 0
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        text = line.decode("ascii").strip()
        if not text:
            break
        name, value = text.split(":", 1)
        if name.lower() == "content-length":
            size = int(value)
    return json.loads(sys.stdin.buffer.read(size))

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": msg["id"], "result": {"capabilities": {"workspaceSymbolProvider": True}}})
    elif method == "exit":
        with open(sys.argv[1], "a", encoding="utf-8") as fh:
            fh.write(f"{os.getpid()}\n")
        break
    elif "id" in msg and method:
        send({"jsonrpc": "2.0", "id": msg["id"], "result": [] if method == "workspace/symbol" else None})
"#;

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

async fn request(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body.map_or_else(Bytes::new, |value| {
        Bytes::from(serde_json::to_vec(&value).expect("serialize"))
    });
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(payload))
        .expect("request");
    let resp = tokio::time::timeout(Duration::from_secs(15), sender.send_request(req))
        .await
        .expect("http timeout")
        .expect("http response");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn query_lsp(port: u16, worktree: &Path) -> (StatusCode, Value) {
    request(
        port,
        Method::POST,
        "/api/lsp/query",
        Some(json!({
            "language": "rust",
            "worktreeRoot": worktree.display().to_string(),
            "operation": "workspace_symbols",
            "query": ""
        })),
    )
    .await
}

async fn lsp_pid(port: u16, worktree: &Path) -> u64 {
    let (status, body) = query_lsp(port, worktree).await;
    assert_eq!(status, StatusCode::OK, "lsp query: {body}");
    body["pid"].as_u64().expect("pid")
}

async fn active_pids(port: u16) -> Vec<u64> {
    let (status, body) = request(port, Method::GET, "/api/lsp/status", None).await;
    assert_eq!(status, StatusCode::OK, "lsp status: {body}");
    let mut pids: Vec<u64> = body["instances"]
        .as_array()
        .expect("instances")
        .iter()
        .filter_map(|instance| instance["pid"].as_u64())
        .collect();
    pids.sort_unstable();
    pids
}

async fn session_action(port: u16, session_id: &str, action: &str) -> Value {
    let (status, body) = request(
        port,
        Method::POST,
        &format!("/api/sessions/{session_id}/{action}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{action}: {body}");
    body
}

fn exited_pids(root: &Path) -> Vec<u64> {
    fs::read_to_string(root.join("exits.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.parse().ok())
        .collect()
}

async fn run_journey(root: &Path) {
    let data = root.join("data");
    let repo = root.join("repo");
    let worktree = root.join("wt");
    let sibling = root.join("wt-sibling");
    for dir in ["data", "lock", "home", "discovery", "repo"] {
        fs::create_dir_all(root.join(dir)).expect("fixture dir");
    }
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings");
    fs::write(repo.join("README.md"), "init\n").expect("readme");
    run_git(&repo, &["init"]);
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "init"]);
    for (path, branch) in [(&worktree, "br-target"), (&sibling, "br-sibling")] {
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                path.to_str().expect("utf8 path"),
            ],
        );
    }

    let srv = spawn_server_with_isolated_discovery(
        Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: root.join("lock"),
            data_dir: Some(data.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "lsp-lifetime-test".into(),
            instance_id: format!("inst-lsp-lifetime-{}", uuid::Uuid::new_v4()),
            attach_port: None,
            headless_host: true,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        root.join("home"),
        root.join("discovery"),
        true,
    )
    .await
    .expect("spawn server");
    let port = srv.port();

    let (status, project) = request(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "lsp-lifetime",
            "path": repo.display().to_string(),
            "defaultBranch": "main"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "project: {project}");
    let (status, session) = request(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project["project"]["id"],
            "role": "worker",
            "provider": "claude",
            "cwd": worktree.display().to_string()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "session: {session}");
    let session_id = session["sessionId"].as_str().expect("session id");
    DeskDb::open(
        &data.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
    .with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![session_id, worktree.display().to_string()],
        )?;
        Ok(())
    })
    .expect("register worktree");

    let target_pid = lsp_pid(port, &worktree).await;
    let sibling_pid = lsp_pid(port, &sibling).await;
    let mut both = vec![target_pid, sibling_pid];
    both.sort_unstable();
    assert_eq!(active_pids(port).await, both);

    fs::write(worktree.join("draft.txt"), "draft\n").expect("draft");
    let kept = session_action(port, session_id, "archive").await;
    assert_eq!(kept["worktree"]["status"], "kept_changes", "{kept}");
    assert_eq!(active_pids(port).await, both);
    assert!(exited_pids(root).is_empty());

    session_action(port, session_id, "unarchive").await;
    fs::remove_file(worktree.join("draft.txt")).expect("discard draft");
    let removed = session_action(port, session_id, "archive").await;
    assert_eq!(removed["worktree"]["status"], "removed", "{removed}");
    assert!(!worktree.exists());
    assert_eq!(active_pids(port).await, vec![sibling_pid]);
    assert_eq!(exited_pids(root), vec![target_pid]);
    assert_eq!(lsp_pid(port, &sibling).await, sibling_pid);

    let (status, missing) = query_lsp(port, &worktree).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(missing["error"]["code"], "invalid_worktree_root");

    run_git(
        &repo,
        &[
            "worktree",
            "add",
            worktree.to_str().expect("utf8 path"),
            "br-target",
        ],
    );
    let fresh_pid = lsp_pid(port, &worktree).await;
    let mut after = vec![fresh_pid, sibling_pid];
    after.sort_unstable();
    assert_eq!(active_pids(port).await, after);
    let (_, status_body) = request(port, Method::GET, "/api/lsp/status", None).await;
    assert_eq!(status_body["totalSpawns"], json!(3));

    let (status, _) = request(port, Method::POST, "/api/lsp/shutdown", None).await;
    assert_eq!(status, StatusCode::OK);
    srv.shutdown().await;
}

#[tokio::test]
async fn archiving_session_stops_lsp_of_removed_worktree_only() {
    if let Some(root) = std::env::var_os(FIXTURE_ENV) {
        run_journey(Path::new(&root)).await;
        return;
    }

    let root =
        TempRoot(std::env::temp_dir().join(format!("af-lsp-lifetime-{}", uuid::Uuid::new_v4())));
    let tools = root.0.join("tools");
    fs::create_dir_all(&tools).expect("tools dir");
    let script = root.0.join("fake_lsp.py");
    fs::write(&script, FAKE_LSP_PY).expect("fake lsp");
    let launcher = tools.join("rust-analyzer");
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nexec python3 -u '{}' '{}'\n",
            script.display(),
            root.0.join("exits.log").display()
        ),
    )
    .expect("launcher");
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).expect("chmod");
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(tools).chain(std::env::split_paths(&inherited)))
            .expect("join PATH");

    let out = tokio::process::Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", TEST_NAME, "--nocapture"])
        .env(FIXTURE_ENV, &root.0)
        .env("PATH", path)
        .env_remove("AFDESK_B_OFF")
        .env_remove("AFDESK_LSP_OFF")
        .env_remove("AFDESK_LSP_ENABLED")
        .kill_on_drop(true)
        .output()
        .await
        .expect("run journey process");
    assert!(
        out.status.success(),
        "journey failed\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(exited_pids(&root.0).len(), 3);
}
