#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{HeaderValue, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[path = "support/subagent_stop.rs"]
mod subagent_stop;
#[cfg(unix)]
#[path = "support/subagent_stop_live.rs"]
mod subagent_stop_live;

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
        enable_ssh_attach: false,
        instance_id: "inst-mobile-auth-test".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    }
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let authorization = bearer
        .map(|tok| HeaderValue::from_str(&format!("Bearer {tok}")).expect("authorization header"));
    send_with_authorization(port, method, path, authorization, json_body).await
}

async fn send_with_authorization(
    port: u16,
    method: &str,
    path: &str,
    authorization: Option<HeaderValue>,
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
    if let Some(value) = authorization {
        builder = builder.header(AUTHORIZATION, value);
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

struct PairedDevice {
    token: String,
    session_id: String,
}

async fn pair_device(port: u16, device_id: &str, public_key: Option<&str>) -> PairedDevice {
    pair_device_with_scope(port, device_id, public_key, "mobile:standard").await
}

async fn pair_device_with_scope(
    port: u16,
    device_id: &str,
    public_key: Option<&str>,
    scope: &str,
) -> PairedDevice {
    let (st, issued) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": true, "scope": scope })),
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
    PairedDevice {
        token: exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string(),
        session_id: exchanged["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string(),
    }
}

fn obs_text_bearer(token: &str) -> HeaderValue {
    let mut raw = b"Bearer \xa0".to_vec();
    raw.extend_from_slice(token.as_bytes());
    HeaderValue::from_bytes(&raw).expect("obs-text authorization header")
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
    assert!(status.get("deviceId").is_none());

    let (st, owner_status) =
        send_http(port, "GET", "/api/auth/status", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "owner auth status: {owner_status}");
    assert!(owner_status.get("deviceId").is_none());

    server.stop().await;
}

#[tokio::test]
async fn t7_deleting_biometric_key_clears_it_for_the_same_device() {
    let server = TestServer::start("t7").await;
    let port = server.port();
    pair_device(port, "dev-phone-a", Some("KEY_A_V1")).await;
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
    let phone_a = pair_device(port, "dev-phone-a", Some("KEY_A")).await;
    pair_device(port, "dev-phone-b", Some("KEY_B")).await;

    let (st, deleted) = send_http(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        Some(&phone_a.token),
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

#[tokio::test]
async fn t7_mobile_session_with_unparsed_bearer_is_refused_not_promoted() {
    let server = TestServer::start("t7-obs").await;
    let port = server.port();
    let phone_a = pair_device(port, "dev-phone-a", Some("KEY_A")).await;
    pair_device(port, "dev-phone-b", Some("KEY_B")).await;

    for method in ["DELETE", "POST"] {
        let (st, refused) = send_with_authorization(
            port,
            method,
            "/api/mobile/biometric-key",
            Some(obs_text_bearer(&phone_a.token)),
            Some(&json!({ "deviceId": "dev-phone-b", "publicKey": "ATTACKER_KEY" })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{method} obs-text bearer: {refused}"
        );
    }
    assert_eq!(
        device_key(port, "dev-phone-a").await.as_deref(),
        Some("KEY_A")
    );
    assert_eq!(
        device_key(port, "dev-phone-b").await.as_deref(),
        Some("KEY_B")
    );

    server.stop().await;
}

#[tokio::test]
async fn t7_revoked_mobile_session_cannot_touch_other_device_keys() {
    let server = TestServer::start("t7-revoked").await;
    let port = server.port();
    let phone_a = pair_device(port, "dev-phone-a", Some("KEY_A")).await;
    pair_device(port, "dev-phone-b", Some("KEY_B")).await;

    let (st, revoked) = send_http(
        port,
        "DELETE",
        &format!("/api/mobile/devices/{}", phone_a.session_id),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "revoke phone a: {revoked}");

    let (st, refused) = send_http(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        Some(&phone_a.token),
        Some(&json!({ "deviceId": "dev-phone-b" })),
    )
    .await;
    assert!(
        st == StatusCode::UNAUTHORIZED || st == StatusCode::FORBIDDEN,
        "revoked session delete: {st} {refused}"
    );
    assert_eq!(
        device_key(port, "dev-phone-b").await.as_deref(),
        Some("KEY_B")
    );

    server.stop().await;
}

#[tokio::test]
async fn t7_mobile_session_registers_key_only_on_its_own_record() {
    let server = TestServer::start("t7-post").await;
    let port = server.port();
    let phone_a = pair_device(port, "dev-phone-a", None).await;
    let phone_b = pair_device(port, "dev-phone-b", Some("KEY_B")).await;

    let (st, deleted) = send_http(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        Some(&json!({ "deviceId": "dev-phone-b" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "desktop delete b: {deleted}");

    let (st, planted) = send_http(
        port,
        "POST",
        "/api/mobile/biometric-key",
        Some(&phone_a.token),
        Some(&json!({ "deviceId": "dev-phone-b", "publicKey": "KEY_A" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "own register: {planted}");
    assert_eq!(
        device_key(port, "dev-phone-a").await.as_deref(),
        Some("KEY_A")
    );
    assert_eq!(device_key(port, "dev-phone-b").await, None);

    let (st, rotated) = send_http(
        port,
        "POST",
        "/api/mobile/biometric-key",
        Some(&phone_a.token),
        Some(&json!({ "deviceId": "dev-phone-b", "publicKey": "KEY_A_ROTATED" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "own rotation: {rotated}");
    let (st, _) = send_http(port, "GET", "/api/snapshot", Some(&phone_b.token), None).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "phone b session must survive a's rotation"
    );

    let (st, missing_id) = send_http(
        port,
        "POST",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        Some(&json!({ "publicKey": "KEY_X" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing_id}");
    assert_eq!(missing_id["error"]["code"], "device_id_required");

    let (st, missing_key) = send_http(
        port,
        "POST",
        "/api/mobile/biometric-key",
        Some(&phone_b.token),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing_key}");
    assert_eq!(missing_key["error"]["code"], "invalid_biometric_key");

    let (st, unknown) = send_http(
        port,
        "POST",
        "/api/mobile/biometric-key",
        Some(TEST_TOKEN),
        Some(&json!({ "deviceId": "dev-never-paired", "publicKey": "KEY_X" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unknown}");

    server.stop().await;
}

#[tokio::test]
async fn f1_mobile_session_cannot_revoke_another_device() {
    let server = TestServer::start("f1-other").await;
    let port = server.port();
    let phone_a = pair_device(port, "dev-phone-a", None).await;
    let phone_b = pair_device(port, "dev-phone-b", None).await;
    let other = format!("/api/mobile/devices/{}", phone_b.session_id);

    let (st, refused) = send_http(port, "DELETE", &other, Some(&phone_a.token), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "cross-device revoke: {refused}");
    assert_eq!(refused["error"]["code"], "forbidden");

    let (st, refused) = send_with_authorization(
        port,
        "DELETE",
        &other,
        Some(obs_text_bearer(&phone_a.token)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "obs-text bearer: {refused}");

    let (st, _) = send_http(port, "GET", "/api/snapshot", Some(&phone_b.token), None).await;
    assert_eq!(st, StatusCode::OK, "phone b session must survive");

    let (st, own) = send_http(
        port,
        "DELETE",
        &format!("/api/mobile/devices/{}", phone_a.session_id),
        Some(&phone_a.token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "own revoke by id: {own}");
    assert_eq!(own["revoked"], true);

    let (st, by_owner) = send_http(port, "DELETE", &other, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "owner revoke: {by_owner}");
    assert_eq!(by_owner["revoked"], true);
    let (st, _) = send_http(port, "GET", "/api/snapshot", Some(&phone_b.token), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "phone b revoked by owner");

    server.stop().await;
}

#[tokio::test]
async fn f1_current_alias_revokes_only_the_callers_session() {
    let server = TestServer::start("f1-current").await;
    let port = server.port();
    let phone_a = pair_device(port, "dev-phone-a", None).await;
    let phone_b = pair_device(port, "dev-phone-b", None).await;

    let (st, owner_current) = send_http(
        port,
        "DELETE",
        "/api/mobile/devices/current",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "owner current: {owner_current}"
    );
    assert_eq!(owner_current["error"]["code"], "device_id_required");

    let (st, revoked) = send_http(
        port,
        "DELETE",
        "/api/mobile/devices/current",
        Some(&phone_a.token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "current revoke: {revoked}");
    assert_eq!(revoked["revoked"], true);
    assert_eq!(revoked["id"], phone_a.session_id.as_str());

    let (st, _) = send_http(port, "GET", "/api/snapshot", Some(&phone_a.token), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "phone a must be signed out");
    let (st, _) = send_http(port, "GET", "/api/snapshot", Some(&phone_b.token), None).await;
    assert_eq!(st, StatusCode::OK, "phone b session must survive");

    let (st, list) = send_http(port, "GET", "/api/mobile/devices", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let ids: Vec<&str> = list["devices"]
        .as_array()
        .expect("devices array")
        .iter()
        .filter_map(|d| d["id"].as_str())
        .collect();
    assert_eq!(ids, vec![phone_b.session_id.as_str()]);

    server.stop().await;
}

#[tokio::test]
async fn f1_readonly_session_disconnects_itself_but_nothing_else() {
    let server = TestServer::start("f1-readonly").await;
    let port = server.port();
    let viewer = pair_device_with_scope(port, "dev-viewer", None, "mobile:readonly").await;
    let (st, preflight) = send_http(
        port,
        "POST",
        "/api/policy/evaluate",
        Some(&viewer.token),
        Some(&json!({"provider":"codex","surface":"session"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{preflight}");
    assert!(preflight["allowed"].is_boolean());
    let phone_b = pair_device(port, "dev-phone-b", None).await;

    let (st, reg_b) = send_http(
        port,
        "POST",
        "/api/mobile/push-token",
        Some(&phone_b.token),
        Some(&json!({ "platform": "apns", "token": "tok-b" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "phone b push register: {reg_b}");

    let (st, reg_own) = send_http(
        port,
        "POST",
        "/api/mobile/push-token",
        Some(&viewer.token),
        Some(&json!({
            "deviceId": phone_b.session_id,
            "platform": "apns",
            "token": "tok-viewer",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "readonly own push register: {reg_own}");
    assert_eq!(reg_own["registered"], true);

    let tokens = server
        .srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_mobile_push_tokens()
        .expect("list push tokens");
    assert_eq!(
        tokens
            .iter()
            .find(|t| t.device_id == viewer.session_id)
            .map(|t| t.token.as_str()),
        Some("tok-viewer")
    );
    assert_eq!(
        tokens
            .iter()
            .find(|t| t.device_id == phone_b.session_id)
            .map(|t| t.token.as_str()),
        Some("tok-b")
    );

    let (st, del_own) = send_http(
        port,
        "DELETE",
        "/api/mobile/push-token",
        Some(&viewer.token),
        Some(&json!({ "deviceId": phone_b.session_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "readonly own push delete: {del_own}");
    assert_eq!(del_own["removed"], true);

    let tokens = server
        .srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_mobile_push_tokens()
        .expect("list push tokens after delete");
    assert!(tokens.iter().all(|t| t.device_id != viewer.session_id));
    assert_eq!(
        tokens
            .iter()
            .find(|t| t.device_id == phone_b.session_id)
            .map(|t| t.token.as_str()),
        Some("tok-b")
    );

    for (method, path, body) in [
        (
            "PUT",
            "/api/mobile/push-token",
            Some(json!({ "platform": "apns", "token": "tok-put" })),
        ),
        (
            "POST",
            "/api/mobile/biometric-key",
            Some(json!({ "deviceId": phone_b.session_id, "publicKey": "KEY_X" })),
        ),
    ] {
        let (st, refused) = send_http(port, method, path, Some(&viewer.token), body.as_ref()).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "readonly {method} {path}: {refused}"
        );
    }

    for path in [
        "/api/sessions/a%2Fb/diff",
        "/api/sessions/a%252Fb/diff",
        "/api/sessions/sess-1/diff/",
        "/api/sessions/sess-1/diff/extra",
        "/api/sessions/sess-1/git/commit",
    ] {
        let (st, refused) =
            send_http(port, "POST", path, Some(&viewer.token), Some(&json!({}))).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "readonly POST {path}: {refused}");
    }
    let (st, missing_diff) = send_http(
        port,
        "POST",
        "/api/sessions/missing-sess/diff",
        Some(&viewer.token),
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "readonly POST valid diff path reaches handler: {missing_diff}"
    );

    for path in [
        format!("/api/mobile/devices/{}", phone_b.session_id),
        format!("/api/network/devices/{}", phone_b.session_id),
        "/api/network/devices".to_string(),
    ] {
        let (st, refused) = send_http(port, "DELETE", &path, Some(&viewer.token), None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {refused}");
    }
    let (st, _) = send_http(port, "GET", "/api/snapshot", Some(&phone_b.token), None).await;
    assert_eq!(st, StatusCode::OK, "phone b session must survive");

    let (st, revoked) = send_http(
        port,
        "DELETE",
        "/api/mobile/devices/current",
        Some(&viewer.token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "readonly current revoke: {revoked}");
    assert_eq!(revoked["revoked"], true);
    assert_eq!(revoked["id"], viewer.session_id.as_str());
    let (st, _) = send_http(port, "GET", "/api/snapshot", Some(&viewer.token), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "viewer must be signed out");

    server.stop().await;
}

async fn send_raw_ws_upgrade(
    port: u16,
    method: &str,
    path: &str,
    bearer: &str,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect raw ws");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {bearer}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write ws");
    stream.flush().await.expect("flush ws");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read ws");
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("missing HTTP separator in response: {text:?}"));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("invalid status line: {head:?}"));
    (status, head.to_string(), body.to_string())
}

#[tokio::test]
async fn mobile_browser_ws_rejections_return_403_json_forbidden_body() {
    let server = TestServer::start("browser-ws-403").await;
    let port = server.port();
    let readonly = pair_device_with_scope(port, "dev-ro-ws", None, "mobile:readonly").await;
    let standard = pair_device_with_scope(port, "dev-std-ws", None, "mobile:standard").await;

    for token in [&readonly.token, &standard.token] {
        let (st, _) = send_http(port, "GET", "/api/snapshot", Some(token), None).await;
        assert_eq!(st, StatusCode::OK);
    }

    for (path, token, label) in [
        (
            "/ws/browser",
            readonly.token.as_str(),
            "readonly /ws/browser",
        ),
        (
            "/ws/browser-host",
            readonly.token.as_str(),
            "readonly /ws/browser-host",
        ),
        (
            "/ws/browser-host",
            standard.token.as_str(),
            "standard /ws/browser-host",
        ),
    ] {
        let (status, head, raw_body) = send_raw_ws_upgrade(port, "GET", path, token).await;
        assert_eq!(status, 403, "{label}: {head}\n{raw_body}");
        assert!(
            head.to_ascii_lowercase()
                .contains("content-type: application/json"),
            "{label}: missing JSON content-type in {head}"
        );
        assert!(
            !raw_body.trim().is_empty(),
            "{label}: expected non-empty JSON body on 403 WS rejection"
        );
        let parsed: Value = serde_json::from_str(&raw_body)
            .unwrap_or_else(|err| panic!("{label}: invalid JSON body {raw_body:?}: {err}"));
        assert_eq!(parsed["error"]["code"], "forbidden", "{label}: {parsed}");
    }

    let (head_status, head_headers, head_body) =
        send_raw_ws_upgrade(port, "HEAD", "/ws/browser", &readonly.token).await;
    assert_eq!(head_status, 403, "HEAD /ws/browser: {head_headers}");
    assert!(
        head_body.is_empty(),
        "HEAD /ws/browser must keep empty body, got: {head_body:?}"
    );

    let (std_status, std_head, std_body) =
        send_raw_ws_upgrade(port, "GET", "/ws/browser", &standard.token).await;
    assert_ne!(
        std_status, 403,
        "mobile:standard must not be forbidden on /ws/browser: {std_head}\n{std_body}"
    );

    server.stop().await;
}
