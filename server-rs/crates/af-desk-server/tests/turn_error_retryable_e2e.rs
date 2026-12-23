#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "turn-error-retryable-token-0123456789";

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-retryable-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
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
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn wait_for_session_idle(port: u16, session_id: &str, min_turns_completed: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{snap}");
        let done_turns = snap["turns"]
            .as_array()
            .map(|turns| {
                turns
                    .iter()
                    .filter(|t| {
                        !matches!(
                            t["status"].as_str(),
                            Some("running" | "starting" | "queued")
                        )
                    })
                    .count()
            })
            .unwrap_or(0);
        if snap["session"]["status"] == "idle" && done_turns >= min_turns_completed {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {session_id}: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn failed_turn_error(label: &str, provider: &str, cli_stdout: &[&str]) -> Value {
    let root = unique_temp_dir(label);
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    for dir in [&lock_dir, &data_dir, &repo_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    fs::write(
        data_dir.join("settings.json"),
        json!({ "sessions": { "autoRetry": false } }).to_string(),
    )
    .expect("settings");
    let fake_cli = root.join(format!("fake-{provider}"));
    let lines: String = cli_stdout
        .iter()
        .map(|line| format!("printf '%s\\n' '{line}'\n"))
        .collect();
    write_executable(&fake_cli, &format!("#!/bin/sh\n{lines}exit 1\n"));

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: format!("turn-error-retryable-{label}"),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": provider,
            "text": "질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{label}: {created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_idle(port, &sid, 1).await;
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(snap["turns"][0]["status"], "failed", "{label}: {snap}");
    let errors: Vec<&Value> = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|row| row["item"]["kind"] == "error")
        .collect();
    assert_eq!(errors.len(), 1, "{label}: {snap}");
    errors[0]["item"]["error"].clone()
}

#[tokio::test]
async fn failed_turn_error_items_carry_retryable_by_whether_resending_can_succeed() {
    let auth = failed_turn_error(
        "auth",
        "claude",
        &[r#"{"type":"result","subtype":"success","is_error":true,"result":"OAuth token has expired, please log in","session_id":"cl-auth-1","api_error_status":401}"#],
    )
    .await;
    assert_eq!(auth["code"], "auth_required", "{auth}");
    assert_eq!(
        auth["retryable"],
        json!(false),
        "an expired login fails again on resend, so the card must not offer retry: {auth}"
    );

    let limit = failed_turn_error(
        "limit",
        "codex",
        &[
            r#"{"type":"thread.started","thread_id":"cx-limit-1"}"#,
            r#"{"type":"turn.failed","error":{"message":"Rate limit reached for requests"}}"#,
        ],
    )
    .await;
    assert_eq!(limit["code"], "usage_limit_reached", "{limit}");
    assert_eq!(limit["retryable"], json!(false), "{limit}");

    let transient = failed_turn_error(
        "transient",
        "codex",
        &[
            r#"{"type":"thread.started","thread_id":"cx-transient-1"}"#,
            r#"{"type":"turn.failed","error":{"message":"Service temporarily unavailable"}}"#,
        ],
    )
    .await;
    assert_eq!(transient["code"], "network_error", "{transient}");
    assert!(
        transient["message"]
            .as_str()
            .is_some_and(|m| m.contains("Service temporarily unavailable")),
        "{transient}"
    );
    assert_eq!(
        transient["retryable"],
        json!(true),
        "a temporary outage may succeed on resend, so the card must offer retry: {transient}"
    );
    assert_eq!(transient["recoverable"], json!(true), "{transient}");
    assert_eq!(auth["recoverable"], json!(true), "{auth}");
}
