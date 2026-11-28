#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::automations_github_qa::validate_ssrf_remote_image_url;
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-b2-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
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

#[tokio::test]
async fn batch2_control_crud_af_compositions_secrets_ssrf_and_qa() {
    let root = temp_dir("e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        instance_id: "inst-b2".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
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
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, created_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_dir.display().to_string(), "name": "B2Proj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, patched) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "pinned": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched["pinned"], true);

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/projects/order",
        Some(&json!({ "projectIds": [pid] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, settings) = send_req(
        port,
        "PATCH",
        "/api/settings",
        Some(&json!({ "locale": "en" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(settings["locale"], "en");

    let (st, wrote) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({
            "root": "project",
            "projectId": pid,
            "path": "notes.txt",
            "content": "v1"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sha1 = wrote["sha256"].as_str().expect("sha").to_string();

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({
            "root": "project",
            "projectId": pid,
            "path": "notes.txt",
            "content": "v2",
            "expectedSha256": "0000"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({
            "root": "project",
            "projectId": pid,
            "path": "notes.txt",
            "content": "v2",
            "expectedSha256": sha1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({ "root": "claude", "path": ".credentials.json", "content": "{}" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/secrets/openai_api_key",
        Some(&json!({ "value": "sk-secret-value-never-echo" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, secrets_list) = send_req(port, "GET", "/api/secrets", None).await;
    assert_eq!(st, StatusCode::OK);
    let secrets_str = secrets_list.to_string();
    assert!(secrets_str.contains("openai_api_key"));
    assert!(!secrets_str.contains("sk-secret-value-never-echo"));

    let (st, comp) = send_req(
        port,
        "PUT",
        "/api/af/compositions/comp1",
        Some(&json!({ "composition": { "name": "fast", "steps": [] } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let csha = comp["sha256"].as_str().expect("csha").to_string();
    let (st, _) = send_req(
        port,
        "PUT",
        "/api/af/compositions/comp1",
        Some(&json!({ "expectedSha256": "bad", "composition": { "name": "fast" } })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = send_req(
        port,
        "PUT",
        "/api/af/compositions/comp1",
        Some(&json!({ "expectedSha256": csha, "composition": { "name": "fast-2" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({ "name": "Hourly", "trigger": {}, "action": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let auid = auto["id"].as_str().expect("auid").to_string();
    let (st, run) = send_req(
        port,
        "POST",
        &format!("/api/automations/{auid}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let run_id = run["id"].as_str().expect("run_id").to_string();
    let (st, cancelled) = send_req(
        port,
        "POST",
        &format!("/api/automations/runs/{run_id}/cancel"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cancelled["status"], "cancelled");

    let (st, qa) = send_req(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({ "projectId": pid, "commitSha": "deadbeef" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let qid = qa["requestId"].as_str().expect("qid").to_string();
    let (st, approved) = send_req(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/approve"),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(approved["state"], "approved");

    assert!(validate_ssrf_remote_image_url("http://127.0.0.1/a.png").is_err());
    assert!(validate_ssrf_remote_image_url("http://169.254.169.254/latest").is_err());
    assert!(validate_ssrf_remote_image_url("http://localhost:8080/a.png").is_err());
    assert!(validate_ssrf_remote_image_url("file:///etc/passwd").is_err());
    let (st, _) = send_req(
        port,
        "POST",
        "/api/remote-image",
        Some(&json!({ "url": "http://169.254.169.254/latest/meta-data" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, grant) = send_req(
        port,
        "POST",
        "/api/remote-image",
        Some(&json!({ "url": "https://93.184.216.34/pic.png" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let gid = grant["id"].as_str().expect("gid").to_string();
    let (st, _) = send_req(port, "GET", &format!("/api/remote-image/{gid}"), None).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    let (st, _) = send_req(port, "GET", &format!("/api/remote-image/{gid}"), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = send_req(port, "POST", "/api/auth/ws-ticket", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(port, "POST", "/api/af/unknown-bad-op", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}
