#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TestServer {
    root: PathBuf,
    srv: RunningServer,
}

impl TestServer {
    async fn start(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-desk-mobile-auth-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
            .await
            .expect("spawn server");
        Self { root, srv }
    }

    fn port(&self) -> u16 {
        self.srv.port()
    }

    async fn stop(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-mobile-auth".to_string(),
        host_mode: HostMode::Normal,
        headless_host: false,
        instance_id: "inst-mobile-auth-test".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle"),
        ),
    }
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    json_body: Option<&Value>,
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
    let bytes = match json_body {
        Some(v) => Bytes::from(serde_json::to_vec(v).expect("encode json")),
        None => Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if json_body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let resp = sender
        .send_request(builder.body(Full::new(bytes)).expect("build request"))
        .await
        .expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn pair_device(port: u16, device_id: &str, public_key: &str) -> String {
    let (st, issued) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "issue pair code failed: {issued}");
    let (st, exchanged) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": issued["code"],
            "env": issued["environmentId"],
            "deviceId": device_id,
            "deviceName": device_id,
            "platform": "ios",
            "biometricPublicKey": public_key,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

async fn device_key(port: u16, device_id: &str) -> Option<String> {
    let (st, body) = send_http(port, "GET", "/api/mobile/devices", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "list devices failed: {body}");
    let devices = body["devices"].as_array().expect("devices array");
    let record = devices
        .iter()
        .find(|d| d["deviceId"] == device_id)
        .unwrap_or_else(|| panic!("device {device_id} missing from {body}"));
    record["biometricPublicKey"]
        .as_str()
        .map(ToString::to_string)
}

#[tokio::test]
async fn t6_password_sign_in_route_is_gone_and_not_exempt_from_auth() {
    let server = TestServer::start("t6").await;
    let port = server.port();
    let body = json!({ "password": "anything-at-all" });

    let (st, anon) = send_http(port, "POST", "/api/auth/sign-in", None, Some(&body)).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "anonymous sign-in: {anon}");
    assert_ne!(anon["ok"], json!(true));

    let (st, authed) = send_http(
        port,
        "POST",
        "/api/auth/sign-in",
        Some(TEST_TOKEN),
        Some(&body),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "authenticated sign-in: {authed}");
    assert_eq!(authed["error"]["code"], "not_found");

    let (st, status) = send_http(port, "GET", "/api/auth/status", None, None).await;
    assert_eq!(st, StatusCode::OK, "auth status stays public: {status}");

    server.stop().await;
}

#[tokio::test]
async fn t7_deleting_biometric_key_clears_it_for_the_same_device() {
    let server = TestServer::start("t7").await;
    let port = server.port();
    pair_device(port, "dev-phone-a", "KEY_A_V1").await;
    assert_eq!(
        device_key(port, "dev-phone-a").await.as_deref(),
        Some("KEY_A_V1")
    );

    let (st, deleted) = send_http(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        Some(&json!({ "deviceId": "dev-phone-a" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "delete failed: {deleted}");
    assert_eq!(device_key(port, "dev-phone-a").await, None);

    let (st, reregistered) = send_http(
        port,
        "POST",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        Some(&json!({ "deviceId": "dev-phone-a", "biometricPublicKey": "KEY_A_V2" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "re-register after delete: {reregistered}"
    );
    assert_eq!(
        device_key(port, "dev-phone-a").await.as_deref(),
        Some("KEY_A_V2")
    );

    let (st, missing_id) = send_http(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing_id}");
    assert_eq!(missing_id["error"]["code"], "device_id_required");

    let (st, unknown) = send_http(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        Some(&json!({ "deviceId": "dev-never-paired" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unknown}");
    assert_eq!(unknown["error"]["code"], "device_not_found");

    server.stop().await;
}

#[tokio::test]
async fn t7_mobile_session_deletes_only_its_own_biometric_key() {
    let server = TestServer::start("t7-own").await;
    let port = server.port();
    let token_a = pair_device(port, "dev-phone-a", "KEY_A").await;
    pair_device(port, "dev-phone-b", "KEY_B").await;

    let (st, deleted) = send_http(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        Some(&token_a),
        Some(&json!({ "deviceId": "dev-phone-b" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "own delete failed: {deleted}");
    assert_eq!(device_key(port, "dev-phone-a").await, None);
    assert_eq!(
        device_key(port, "dev-phone-b").await.as_deref(),
        Some("KEY_B")
    );

    server.stop().await;
}
