#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-desk-effort-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn http_req(
    port: u16,
    token: &str,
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
        .header("authorization", format!("Bearer {token}"))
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
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn create_session_validates_effort_against_cached_model_capabilities() {
    let temp = unique_temp_dir("create");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let repo_dir = temp.join("repo");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let cache = json!({
        "version": 2,
        "providers": {
            "codex": {
                "provider": "codex",
                "fingerprint": {
                    "binaryPath": "/usr/local/bin/codex",
                    "fileSizeBytes": 123,
                    "mtimeUnixSecs": 1700000000
                },
                "status": "live",
                "fetchedAt": "2026-12-05T00:00:00Z",
                "models": [
                    {
                        "id": "gpt-5.4",
                        "label": "GPT-5.4",
                        "efforts": ["low", "medium", "high"],
                        "defaultEffort": "medium",
                        "isDefault": true
                    },
                    {
                        "id": "gpt-5.1-codex-mini",
                        "label": "GPT-5.1 Codex Mini",
                        "efforts": [],
                        "defaultEffort": null,
                        "isDefault": false
                    }
                ]
            },
            "claude": {
                "provider": "claude",
                "fingerprint": {
                    "binaryPath": "/usr/local/bin/claude",
                    "fileSizeBytes": 456,
                    "mtimeUnixSecs": 1700000000
                },
                "status": "live",
                "fetchedAt": "2026-12-05T00:00:00Z",
                "models": [
                    {
                        "id": "haiku",
                        "label": "Haiku",
                        "efforts": [],
                        "defaultEffort": null,
                        "isDefault": false
                    },
                    {
                        "id": "opus",
                        "label": "Opus",
                        "efforts": ["low", "medium", "high", "max"],
                        "defaultEffort": "medium",
                        "isDefault": true
                    }
                ]
            }
        }
    });
    fs::write(
        data_dir.join("provider-models-cache.json"),
        serde_json::to_string_pretty(&cache).expect("serialize cache"),
    )
    .expect("write model cache");

    let token = "effort-validation-test-token-0123456789";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "effort-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server_with_isolated_discovery(
        config,
        temp.join("discovery-home"),
        temp.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = srv.port();
    let cwd = repo_dir.display().to_string();

    let (st_xhigh, err_xhigh) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.4",
            "effort": "xhigh",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_xhigh, StatusCode::BAD_REQUEST, "body={err_xhigh}");
    assert_eq!(err_xhigh["error"]["code"], "invalid_effort");

    let (st_mini, err_mini) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.1-codex-mini",
            "effort": "high",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_mini, StatusCode::BAD_REQUEST, "body={err_mini}");
    assert_eq!(err_mini["error"]["code"], "invalid_effort");

    let (st_haiku, err_haiku) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "model": "haiku",
            "effort": "high",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_haiku, StatusCode::BAD_REQUEST, "body={err_haiku}");
    assert_eq!(err_haiku["error"]["code"], "invalid_effort");

    let (st_ok, created_ok) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.4",
            "effort": "HIGH",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::CREATED, "body={created_ok}");
    assert_eq!(created_ok["session"]["effort"], "high");

    let (st_omitted_bad, err_omitted_bad) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "effort": "xhigh",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(
        st_omitted_bad,
        StatusCode::BAD_REQUEST,
        "body={err_omitted_bad}"
    );
    assert_eq!(err_omitted_bad["error"]["code"], "invalid_effort");

    let (st_omitted_ok, created_omitted_ok) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "effort": "MEDIUM",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(
        st_omitted_ok,
        StatusCode::CREATED,
        "body={created_omitted_ok}"
    );
    assert_eq!(created_omitted_ok["session"]["effort"], "medium");

    let (st_null, created_null) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "model": "haiku",
            "effort": Value::Null,
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_null, StatusCode::CREATED, "body={created_null}");
    assert!(created_null["session"]["effort"].is_null());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn unlisted_and_cold_cache_models_reject_non_canonical_effort_on_post_and_patch() {
    let temp = unique_temp_dir("cold-cache");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let repo_dir = temp.join("repo");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let token = "effort-cold-cache-token-0123456789";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "effort-cold-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server_with_isolated_discovery(
        config,
        temp.join("discovery-home"),
        temp.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = srv.port();
    let cwd = repo_dir.display().to_string();

    let (st_bad_post, err_bad_post) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.4",
            "effort": "ultra_invalid",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_bad_post, StatusCode::BAD_REQUEST, "body={err_bad_post}");
    assert_eq!(err_bad_post["error"]["code"], "invalid_effort");

    let (st_ok_post, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.4",
            "effort": "HIGH",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_ok_post, StatusCode::CREATED, "body={created}");
    assert_eq!(created["session"]["effort"], "high");
    let sid = created["sessionId"].as_str().expect("sessionId");

    let (st_bad_patch, err_bad_patch) = http_req(
        port,
        token,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "effort": "ultra_invalid" })),
    )
    .await;
    assert_eq!(
        st_bad_patch,
        StatusCode::BAD_REQUEST,
        "body={err_bad_patch}"
    );
    assert_eq!(err_bad_patch["error"]["code"], "invalid_effort");

    let (st_ok_patch, patched) = http_req(
        port,
        token,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "effort": "XHIGH" })),
    )
    .await;
    assert_eq!(st_ok_patch, StatusCode::OK, "body={patched}");
    assert_eq!(patched["effort"], "xhigh");

    let (st_agy_bad, err_agy_bad) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-4-neon-high",
            "effort": "ultra_invalid",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_agy_bad, StatusCode::BAD_REQUEST, "body={err_agy_bad}");
    assert_eq!(err_agy_bad["error"]["code"], "invalid_effort");

    let (st_agy_suffixed, err_agy_suffixed) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-4-neon-high",
            "effort": "medium",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(
        st_agy_suffixed,
        StatusCode::BAD_REQUEST,
        "body={err_agy_suffixed}"
    );
    assert_eq!(err_agy_suffixed["error"]["code"], "invalid_effort");

    let (st_agy_ok, created_agy) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-4-neon",
            "effort": "medium",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_agy_ok, StatusCode::CREATED, "body={created_agy}");
    assert_eq!(created_agy["session"]["effort"], "medium");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
