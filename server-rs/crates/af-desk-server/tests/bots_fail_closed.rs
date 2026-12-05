#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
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
        "af-bots-fail-closed-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

async fn send(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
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

#[tokio::test]
async fn t9_browser_ops_run_creation_is_refused_without_a_bot_run_row() {
    let h = Harness::start("t9").await;
    let bot_id = h.create_bot("browser-bot").await;

    let (st, refused) = h
        .owner(
            "POST",
            &format!("/api/bots/{bot_id}/runs"),
            Some(&json!({ "domain": "browser_ops", "prompt": "open the site" })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::NOT_IMPLEMENTED,
        "browser_ops must be refused: {refused}"
    );
    assert_eq!(refused["error"]["code"], "capability_unavailable");
    assert_eq!(refused["error"]["capability"], "bots.browser");
    assert_eq!(refused["error"]["reason"], "not_built");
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
