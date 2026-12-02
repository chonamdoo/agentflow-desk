#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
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
        "af-desk-684-{label}-{}-{seq}-{nanos}",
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
async fn project_config_schema_and_diagnostics_http_e2e() {
    let root = temp_dir("http");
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
        version: "0.7.10-684".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-684".to_string(),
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
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, schema) = send_req(port, "GET", "/api/projects/config-schema", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(schema["file"], ".codeden/project.json");
    assert!(schema["fields"]["checks"].is_object());
    assert!(schema["fields"]["defaultProvider"]["allowedValues"].is_array());
    assert!(schema["example"].is_object());

    let (st, missing_proj) = send_req(
        port,
        "GET",
        "/api/projects/does-not-exist/config-diagnostics",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(missing_proj["error"]["code"], "project_not_found");

    let (st, created_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_dir.display().to_string(), "name": "Proj684" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, absent_diag) = send_req(
        port,
        "GET",
        &format!("/api/projects/{pid}/config-diagnostics"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(absent_diag["projectId"], pid);
    assert_eq!(absent_diag["exists"], false);
    assert_eq!(absent_diag["valid"], true);
    assert!(absent_diag["schema"]["fields"].is_object());

    let codeden_dir = repo_dir.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        r#"{ "check": ["cargo test"], "checks": "wrong" }"#,
    )
    .expect("write project.json");

    let (st, invalid_diag) = send_req(
        port,
        "GET",
        &format!("/api/projects/{pid}/config-diagnostics"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(invalid_diag["projectId"], pid);
    assert_eq!(invalid_diag["exists"], true);
    assert_eq!(invalid_diag["path"], ".codeden/project.json");
    assert_eq!(invalid_diag["valid"], false);
    assert!(invalid_diag["config"].is_null());
    assert!(
        invalid_diag["errors"]
            .as_array()
            .is_some_and(|errs| errs.iter().any(|e| e["path"] == "checks"))
    );
    assert!(
        invalid_diag["warnings"]
            .as_array()
            .is_some_and(|warns| warns.iter().any(|w| w["suggestion"] == "checks"))
    );

    fs::write(
        codeden_dir.join("project.json"),
        r#"{ "setup": ["cargo fetch"], "defaultProvider": "claude", "checks": ["cargo test"] }"#,
    )
    .expect("write valid project.json");

    let (st, valid_diag) = send_req(
        port,
        "GET",
        &format!("/api/projects/{pid}/config-diagnostics"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(valid_diag["exists"], true);
    assert_eq!(valid_diag["valid"], true);
    assert_eq!(valid_diag["config"]["defaultProvider"], "claude");
    assert_eq!(valid_diag["config"]["checks"], json!(["cargo test"]));

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}
