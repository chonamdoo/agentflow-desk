#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals, spawn_server};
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
        "af-bots-fail-closed-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut headers = vec![("host", format!("127.0.0.1:{port}"))];
    if let Some(tok) = bearer {
        headers.push(("authorization", format!("Bearer {tok}")));
    }
    send_with_headers(port, method, path, &headers, body).await
}

async fn send_with_headers(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: Option<&Value>,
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
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, value.as_str());
    }
    let payload = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

struct Harness {
    root: PathBuf,
    port: u16,
    state: Arc<ServerState>,
    task: tokio::task::JoinHandle<()>,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.0.0-bots-fail-closed".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-bots-fail-closed-{label}"),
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
        let task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });
        Self {
            root,
            port,
            state,
            task,
        }
    }

    fn db(&self) -> &DeskDb {
        self.state.db.as_deref().expect("db")
    }

    async fn owner(&self, method: &str, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
        send(self.port, method, path, Some(TEST_TOKEN), body).await
    }

    async fn pair_mobile_standard(&self) -> String {
        let (st, issued) = self
            .owner(
                "POST",
                "/api/network/mobile-pair",
                Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "pair issuance failed: {issued}");
        let code = issued["code"].as_str().expect("pair code").to_string();
        let (st, exchanged) = send(
            self.port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            Some(&json!({
                "code": code,
                "deviceName": "phone-estop",
                "scope": "mobile:standard",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    }

    async fn create_bot(&self, slug: &str) -> String {
        let (st, created) = self
            .owner(
                "POST",
                "/api/bots",
                Some(&json!({ "slug": slug, "displayName": slug, "kind": "specialist", "role": "ops" })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "bot create failed: {created}");
        created["bot"]["botId"].as_str().expect("botId").to_string()
    }

    fn estop_flag(&self) -> bool {
        self.db().get_estop_state().expect("estop state").0
    }

    fn bot_run_count(&self, bot_id: &str) -> i64 {
        self.db()
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1",
                    [bot_id],
                    |r| r.get(0),
                )?)
            })
            .expect("count bot_runs")
    }

    fn stop(self) {
        self.task.abort();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn t8_mobile_standard_session_cannot_release_estop_but_install_token_can() {
    let h = Harness::start("t8").await;
    let mobile = h.pair_mobile_standard().await;

    let (st, engaged) = h
        .owner("POST", "/api/bots/estop", Some(&json!({ "active": true })))
        .await;
    assert_eq!(st, StatusCode::OK, "engage failed: {engaged}");
    assert!(h.estop_flag());

    for body in [
        json!({ "active": false }),
        json!({ "enabled": false }),
        json!({ "estop": false }),
        json!({
            "active": false,
            "reason": "mobile release",
            "biometricChallengeId": "00000000-0000-4000-8000-000000000000",
            "biometricSignature": "AAAA",
        }),
    ] {
        let (st, refused) = send(
            h.port,
            "POST",
            "/api/bots/estop",
            Some(&mobile),
            Some(&body),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "mobile release must be refused: {refused}"
        );
        assert_eq!(refused["error"]["code"], "biometric_required");
        assert!(h.estop_flag(), "estop must stay engaged after {body}");
    }

    let (st, status) = send(h.port, "GET", "/api/bots/status", Some(&mobile), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status["estop"], true);

    let (st, reengaged) = send(
        h.port,
        "POST",
        "/api/bots/estop",
        Some(&mobile),
        Some(&json!({ "active": true })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "mobile engage must stay allowed: {reengaged}"
    );
    assert!(h.estop_flag());

    let (st, released) = h
        .owner("POST", "/api/bots/estop", Some(&json!({ "active": false })))
        .await;
    assert_eq!(st, StatusCode::OK, "owner release failed: {released}");
    assert!(!h.estop_flag());

    h.stop();
}

async fn mcp_estop(port: u16, bearer: &str, arguments: Value) -> (StatusCode, Value) {
    send(
        port,
        "POST",
        "/mcp",
        Some(bearer),
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "desk.bots.estop", "arguments": arguments }
        })),
    )
    .await
}

#[tokio::test]
async fn t8_mcp_bot_and_session_tokens_cannot_release_estop_but_install_token_can() {
    let h = Harness::start("t8-mcp").await;
    let bot_id = h.create_bot("mcp-estop-bot").await;
    h.db()
        .issue_mcp_token("bots-fail-closed-bot-token", "bot", &bot_id, None)
        .expect("issue bot token");
    h.db()
        .issue_mcp_token(
            "bots-fail-closed-session-token",
            "session",
            "sess-estop",
            None,
        )
        .expect("issue session token");

    let (st, engaged) = mcp_estop(h.port, TEST_TOKEN, json!({ "active": true })).await;
    assert_eq!(st, StatusCode::OK, "install token engage failed: {engaged}");
    assert!(h.estop_flag());

    for token in [
        "bots-fail-closed-bot-token",
        "bots-fail-closed-session-token",
    ] {
        for arguments in [
            json!({ "active": false }),
            json!({ "enabled": false }),
            json!({ "estop": false }),
        ] {
            let (st, refused) = mcp_estop(h.port, token, arguments.clone()).await;
            assert_eq!(
                st,
                StatusCode::OK,
                "{token} must return JSON-RPC error on HTTP 200 with {arguments}: {refused}"
            );
            assert!(
                refused.get("result").is_none(),
                "{token} must not return result with {arguments}: {refused}"
            );
            assert_eq!(
                refused["error"]["code"], -32003,
                "{token} must return -32003 with {arguments}: {refused}"
            );
            assert_eq!(refused["error"]["data"]["code"], "desktop_owner_required");
            assert!(h.estop_flag(), "estop must stay engaged after {token}");
        }
        let (st, reengaged) = mcp_estop(h.port, token, json!({ "active": true })).await;
        assert_eq!(
            st,
            StatusCode::OK,
            "{token} engage must stay allowed: {reengaged}"
        );
        assert!(h.estop_flag());
    }

    let (st, released) = mcp_estop(h.port, TEST_TOKEN, json!({ "active": false })).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "install token release failed: {released}"
    );
    assert!(!h.estop_flag());

    h.stop();
}

#[tokio::test]
async fn t8_ssh_attach_session_can_release_estop() {
    let root = temp_dir("t8-attach");
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.0.0-bots-fail-closed".to_string(),
        host_mode: HostMode::Normal,
        attach_port: Some(0),
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-bots-fail-closed-attach".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: root.join("lock"),
        data_dir: Some(root.join("data")),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let attach_port = srv.ssh_attach_port().expect("attach port");
    let forward_host = "127.0.0.1:54327".to_string();
    let forward_origin = "http://127.0.0.1:54327".to_string();

    let (st, issued) = send(
        srv.port(),
        "POST",
        "/api/auth/device/issue",
        Some(TEST_TOKEN),
        Some(&json!({ "label": "attach-estop" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "device issue failed: {issued}");
    let code = issued["code"].as_str().expect("code").to_string();

    let exchange = send_raw_exchange(
        attach_port,
        &forward_host,
        &forward_origin,
        &json!({ "code": code, "deviceLabel": "attach-estop", "instanceId": srv.instance_id() }),
    )
    .await;
    let attach_headers = vec![
        ("host", forward_host.clone()),
        ("origin", forward_origin.clone()),
        ("cookie", exchange),
    ];

    let (st, engaged) = send(
        srv.port(),
        "POST",
        "/api/bots/estop",
        Some(TEST_TOKEN),
        Some(&json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "engage failed: {engaged}");

    let (st, released) = send_with_headers(
        attach_port,
        "POST",
        "/api/bots/estop",
        &attach_headers,
        Some(&json!({ "active": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "ssh_attach release failed: {released}");
    assert_eq!(released["estop"], false);

    let (st, status) = send(
        srv.port(),
        "GET",
        "/api/bots/status",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status["estop"], false);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

async fn send_raw_exchange(
    attach_port: u16,
    forward_host: &str,
    forward_origin: &str,
    body: &Value,
) -> String {
    let stream = TcpStream::connect(("127.0.0.1", attach_port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method("POST")
        .uri("/api/auth/device/exchange")
        .header("host", forward_host)
        .header("origin", forward_origin)
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(
            serde_json::to_vec(body).expect("serialize body"),
        )))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    assert_eq!(resp.status(), StatusCode::OK, "device exchange failed");
    let cookie_name = format!("codeden_attach_{attach_port}=");
    resp.headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|raw| raw.starts_with(&cookie_name))
        .and_then(|raw| raw.split(';').next())
        .expect("attach cookie")
        .to_string()
}

#[tokio::test]
async fn t9_browser_ops_run_creation_is_refused_without_a_bot_run_row() {
    let h = Harness::start("t9").await;
    let bot_id = h.create_bot("browser-bot").await;

    h.state.set_test_live_browser_bin(None).await;
    let (st, refused) = h
        .owner(
            "POST",
            &format!("/api/bots/{bot_id}/runs"),
            Some(&json!({ "domain": "browser_ops", "prompt": "open the site" })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::SERVICE_UNAVAILABLE,
        "browser_ops without binary must be refused: {refused}"
    );
    assert_eq!(refused["error"]["code"], "capability_unavailable");
    assert_eq!(refused["error"]["capability"], "bots.browser");
    assert_eq!(refused["error"]["reason"], "missing_dependency");
    assert_eq!(h.bot_run_count(&bot_id), 0);

    h.state
        .set_test_live_browser_bin(Some(PathBuf::from("/bin/sh")))
        .await;
    let (st_no_cap, refused_no_cap) = h
        .owner(
            "POST",
            &format!("/api/bots/{bot_id}/runs"),
            Some(&json!({ "domain": "browser_ops", "prompt": "open the site" })),
        )
        .await;
    assert_eq!(
        st_no_cap,
        StatusCode::FORBIDDEN,
        "browser_ops without browser.read capability must be refused: {refused_no_cap}"
    );
    assert_eq!(
        refused_no_cap["error"]["code"],
        "browser_read_capability_required"
    );
    assert_eq!(h.bot_run_count(&bot_id), 0);

    let (st, created) = h
        .owner(
            "POST",
            &format!("/api/bots/{bot_id}/runs"),
            Some(&json!({ "domain": "research" })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "research run must still start: {created}"
    );
    assert_eq!(created["domain"], "research");
    assert_eq!(h.bot_run_count(&bot_id), 1);

    h.stop();
}

#[tokio::test]
async fn t10_deleted_bot_stub_routes_are_not_found() {
    let h = Harness::start("t10").await;
    let bot_id = h.create_bot("stub-bot").await;
    let walkthrough = format!("/api/bots/{bot_id}/walkthrough");

    for (method, path) in [
        ("GET", "/api/bots/delegation/capabilities"),
        ("POST", "/api/bots/workspace/scan"),
        ("POST", "/api/bots/media-slots"),
        ("GET", "/api/bots/media-slots"),
        ("GET", walkthrough.as_str()),
    ] {
        let body = (method == "POST").then(|| json!({}));
        let (st, resp) = h.owner(method, path, body.as_ref()).await;
        assert_eq!(
            st,
            StatusCode::NOT_FOUND,
            "{method} {path} must be gone: {resp}"
        );
        assert!(
            resp.get("ok").is_none(),
            "{method} {path} must not report success: {resp}"
        );
    }

    h.stop();
}
