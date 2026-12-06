#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::test_support::migrations_dir;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::workspace_isolation::acquire_workspace_write_lease;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "workbench-git-lease-test-token-0123456789abcdef";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-wb-lease-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

fn run_git_sync(dir: &Path, args: &[&str]) {
    let out = StdCommand::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("mkdir repo");
    run_git_sync(dir, &["init"]);
    run_git_sync(dir, &["config", "user.email", "test@example.invalid"]);
    run_git_sync(dir, &["config", "user.name", "Test User"]);
    fs::write(dir.join("README.md"), "init\n").expect("write readme");
    run_git_sync(dir, &["add", "-A"]);
    run_git_sync(dir, &["commit", "-m", "initial commit"]);
}

async fn start_test_server(root: &Path) -> RunningServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "wb-lease-test".to_string(),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server(cfg, None).await.expect("spawn server")
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn parse_timeline(log_path: &Path) -> Vec<(String, String, f64)> {
    let raw = fs::read_to_string(log_path).expect("read timeline log");
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut parts = line.split_whitespace();
            let event = parts.next().expect("event").to_string();
            let actor = parts
                .next()
                .expect("actor")
                .split_once('=')
                .expect("actor=")
                .1
                .to_string();
            let ts: f64 = parts
                .next()
                .expect("ts")
                .split_once('=')
                .expect("ts=")
                .1
                .parse()
                .expect("parse ts");
            (event, actor, ts)
        })
        .collect()
}

fn assert_strictly_serialized(
    events: &[(String, String, f64)],
    expected_first_prefix: Option<&str>,
) {
    assert_eq!(
        events.len(),
        4,
        "expected 4 timeline events, got {events:?}"
    );
    assert!(events[0].0.ends_with("ENTER"), "event 0: {events:?}");
    assert!(events[1].0.ends_with("EXIT"), "event 1: {events:?}");
    assert!(events[2].0.ends_with("ENTER"), "event 2: {events:?}");
    assert!(events[3].0.ends_with("EXIT"), "event 3: {events:?}");
    assert_eq!(
        events[0].1, events[1].1,
        "first pair actor mismatch: {events:?}"
    );
    assert_eq!(
        events[2].1, events[3].1,
        "second pair actor mismatch: {events:?}"
    );
    assert_ne!(
        events[0].1, events[2].1,
        "expected distinct actors: {events:?}"
    );
    assert!(
        events[2].2 >= events[1].2,
        "overlapping execution: exit1={} enter2={} ({events:?})",
        events[1].2,
        events[2].2
    );
    if let Some(prefix) = expected_first_prefix {
        assert!(
            events[0].0.starts_with(prefix),
            "expected first event to start with {prefix}: {events:?}"
        );
    }
}

#[tokio::test]
async fn workbench_git_commit_serializes_concurrent_commits() {
    let root = unique_temp_dir("commit-concurrent");
    let repo_dir = root.join("repo");
    init_git_repo(&repo_dir);

    let hook_log = root.join("commit.log");
    let bump_file = repo_dir.join("hook_bump.txt");
    let hook_path = repo_dir.join(".git/hooks/pre-commit");
    let hook_script = r#"#!/usr/bin/env python3
import os, pathlib, time
log = pathlib.Path(__LOG__)
bump = pathlib.Path(__BUMP__)
pid = os.getpid()
with log.open("a") as f:
    f.write(f"COMMIT_ENTER pid={pid} ts={time.time():.6f}\n")
time.sleep(0.3)
bump.write_text(f"{pid}-{time.time():.6f}\n")
with log.open("a") as f:
    f.write(f"COMMIT_EXIT pid={pid} ts={time.time():.6f}\n")
"#
    .replace("__LOG__", &format!("{:?}", hook_log))
    .replace("__BUMP__", &format!("{:?}", bump_file));
    write_executable(&hook_path, &hook_script);
    fs::write(repo_dir.join("change.txt"), "dirty\n").expect("write dirty file");

    let srv = start_test_server(&root).await;
    let port = srv.port();
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "worker", "cwd": repo_dir })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["session"]["id"].as_str().expect("sid").to_string();

    let commit_path = format!("/api/sessions/{sid}/git/commit");
    let (r1, r2) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &commit_path,
            Some(json!({ "message": "commit 1", "stageAll": true })),
        ),
        http_req(
            port,
            Method::POST,
            &commit_path,
            Some(json!({ "message": "commit 2", "stageAll": true })),
        ),
    );
    assert_eq!(r1.0, StatusCode::OK, "commit 1 failed: {:?}", r1.1);
    assert_eq!(r2.0, StatusCode::OK, "commit 2 failed: {:?}", r2.1);

    let events = parse_timeline(&hook_log);
    assert_strictly_serialized(&events, None);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn workbench_git_push_serializes_concurrent_pushes() {
    let root = unique_temp_dir("push-concurrent");
    let bare_dir = root.join("remote.git");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&bare_dir).expect("mkdir bare");
    run_git_sync(&bare_dir, &["init", "--bare"]);
    init_git_repo(&repo_dir);
    run_git_sync(
        &repo_dir,
        &[
            "remote",
            "add",
            "origin",
            bare_dir.to_str().expect("bare utf8"),
        ],
    );
    run_git_sync(&repo_dir, &["branch", "branch-a"]);
    run_git_sync(&repo_dir, &["branch", "branch-b"]);

    let hook_log = root.join("push.log");
    let pre_receive = bare_dir.join("hooks/pre-receive");
    let pre_receive_script = r#"#!/usr/bin/env python3
import os, pathlib, sys, time
_ = sys.stdin.read()
log = pathlib.Path(__LOG__)
pid = os.getpid()
with log.open("a") as f:
    f.write(f"PUSH_ENTER pid={pid} ts={time.time():.6f}\n")
time.sleep(0.3)
with log.open("a") as f:
    f.write(f"PUSH_EXIT pid={pid} ts={time.time():.6f}\n")
"#
    .replace("__LOG__", &format!("{:?}", hook_log));
    write_executable(&pre_receive, &pre_receive_script);

    let srv = start_test_server(&root).await;
    let port = srv.port();
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "worker", "cwd": repo_dir })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["session"]["id"].as_str().expect("sid").to_string();

    let push_path = format!("/api/sessions/{sid}/git/push");
    let (r1, r2) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &push_path,
            Some(json!({ "remote": "origin", "branch": "branch-a" })),
        ),
        http_req(
            port,
            Method::POST,
            &push_path,
            Some(json!({ "remote": "origin", "branch": "branch-b" })),
        ),
    );
    assert_eq!(r1.0, StatusCode::OK, "push 1 failed: {:?}", r1.1);
    assert_eq!(r2.0, StatusCode::OK, "push 2 failed: {:?}", r2.1);

    let events = parse_timeline(&hook_log);
    assert_strictly_serialized(&events, None);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn workbench_git_commit_serializes_with_concurrent_turn() {
    let root = unique_temp_dir("commit-vs-turn");
    let repo_dir = root.join("repo");
    init_git_repo(&repo_dir);

    let timeline_log = root.join("timeline.log");
    let fake_cli = root.join("fake-claude");
    let fake_cli_script = r#"#!/usr/bin/env python3
import os, pathlib, time
log = pathlib.Path(__LOG__)
out_file = pathlib.Path(__OUT__)
pid = os.getpid()
with log.open("a") as f:
    f.write(f"TURN_ENTER pid=turn-{pid} ts={time.time():.6f}\n")
time.sleep(0.35)
out_file.write_text("from-turn\n")
with log.open("a") as f:
    f.write(f"TURN_EXIT pid=turn-{pid} ts={time.time():.6f}\n")
print('{"result":"done","session_id":"turn-tok-1"}')
"#
    .replace("__LOG__", &format!("{:?}", timeline_log))
    .replace(
        "__OUT__",
        &format!("{:?}", repo_dir.join("turn_output.txt")),
    );
    write_executable(&fake_cli, &fake_cli_script);

    let pre_commit = repo_dir.join(".git/hooks/pre-commit");
    let pre_commit_script = r#"#!/usr/bin/env python3
import os, pathlib, time
log = pathlib.Path(__LOG__)
pid = os.getpid()
with log.open("a") as f:
    f.write(f"COMMIT_ENTER pid=commit-{pid} ts={time.time():.6f}\n")
time.sleep(0.2)
with log.open("a") as f:
    f.write(f"COMMIT_EXIT pid=commit-{pid} ts={time.time():.6f}\n")
"#
    .replace("__LOG__", &format!("{:?}", timeline_log));
    write_executable(&pre_commit, &pre_commit_script);

    let srv = start_test_server(&root).await;
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "provider": "claude", "cwd": repo_dir })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let (st, msg_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "write file" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "start turn failed: {msg_resp:?}");

    let enter_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(contents) = fs::read_to_string(&timeline_log)
            && contents.contains("TURN_ENTER")
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < enter_deadline,
            "timed out waiting for TURN_ENTER"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let (commit_status, commit_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/git/commit"),
        Some(json!({ "message": "commit after turn", "stageAll": true })),
    )
    .await;
    assert_eq!(
        commit_status,
        StatusCode::OK,
        "commit failed: {commit_body:?}"
    );
    assert!(repo_dir.join("turn_output.txt").is_file());

    let idle_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (st, snap) = http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
        assert_eq!(st, StatusCode::OK);
        if snap["session"]["status"] == "idle" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < idle_deadline,
            "timed out waiting for idle: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let events = parse_timeline(&timeline_log);
    assert_strictly_serialized(&events, Some("TURN_"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn workbench_readonly_routes_ignore_write_lease_and_restore_stays_501() {
    let root = unique_temp_dir("readonly-and-501");
    let repo_dir = root.join("repo");
    init_git_repo(&repo_dir);
    fs::write(repo_dir.join("README.md"), "modified\n").expect("modify readme");

    let srv = start_test_server(&root).await;
    let port = srv.port();
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "worker", "cwd": repo_dir })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["session"]["id"].as_str().expect("sid").to_string();

    let lease = acquire_workspace_write_lease(&repo_dir).await;

    let (st, status_body) = tokio::time::timeout(
        Duration::from_secs(2),
        http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/git/status"),
            None,
        ),
    )
    .await
    .expect("git/status must not block on write lease");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_body["clean"], false);

    let (st, diff_body) = tokio::time::timeout(
        Duration::from_secs(2),
        http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/diff"),
            Some(json!({ "kind": "uncommitted" })),
        ),
    )
    .await
    .expect("diff must not block on write lease");
    assert_eq!(st, StatusCode::OK);
    assert!(
        diff_body["diff"]
            .as_str()
            .is_some_and(|s| s.contains("+modified"))
    );

    let (st, restore_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/restore"),
        Some(json!({ "checkpointId": "cp-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(restore_body["error"]["code"], "capability_unavailable");

    drop(lease);

    let (st, clean_commit_err) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/git/commit"),
        Some(json!({ "message": "nothing staged", "stageAll": false })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(clean_commit_err["error"]["code"], "git_commit_failed");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
