#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "personal-assist-1082-e2e-token-0123456789abcdef";

const TABLES: [&str; 5] = [
    "personal_assist_install_owner",
    "personal_assist_signals",
    "personal_assist_feature_prefs",
    "personal_assist_exposures",
    "personal_assist_style_examples",
];

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_root() -> TempRoot {
    let dir = std::env::temp_dir().join(format!(
        "af-pa-1082-e2e-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    for sub in ["home", "data", "discovery-home", "discovery-bin"] {
        fs::create_dir_all(dir.join(sub)).expect("mkdir");
    }
    TempRoot(dir)
}

async fn start(root: &Path) -> RunningServer {
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.join("home"),
        data_dir: Some(root.join("data")),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-test".to_string(),
        instance_id: "pa-1082-e2e-inst".to_string(),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server_with_isolated_discovery(
        config,
        root.join("discovery-home"),
        root.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server")
}

async fn request(port: u16, method: &Method, path: &str, body: &Value) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = if body.is_null() {
        Vec::new()
    } else {
        serde_json::to_vec(body).expect("encode")
    };
    let req = Request::builder()
        .method(method.clone())
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

fn journey() -> Vec<(Method, &'static str, Value)> {
    vec![
        (Method::GET, "/api/personal-assist/context", Value::Null),
        (
            Method::GET,
            "/api/personal-assist/devices/phone/access",
            Value::Null,
        ),
        (
            Method::PUT,
            "/api/personal-assist/devices/phone/access",
            json!({"accountId":"acct-a","allowed":true}),
        ),
        (
            Method::POST,
            "/api/personal-assist/signals",
            json!({
                "accountId": "acct-a",
                "requestId": "r1",
                "taskKind": "personal_reply",
                "outcome": "succeeded",
            }),
        ),
        (
            Method::POST,
            "/api/personal-assist/suggestions/evaluate",
            json!({ "accountId": "acct-a", "deviceId": "dev-1", "requestId": "r1" }),
        ),
        (
            Method::POST,
            "/api/personal-assist/suggestions/pa-sug-1/shown",
            json!({ "deviceId": "dev-1" }),
        ),
        (
            Method::POST,
            "/api/personal-assist/suggestions/pa-sug-1/feedback",
            json!({ "action": "dismiss" }),
        ),
        (
            Method::GET,
            "/api/personal-assist/preferences?accountId=acct-a",
            Value::Null,
        ),
        (
            Method::POST,
            "/api/personal-assist/preferences/opt-in",
            json!({ "accountId": "acct-a" }),
        ),
        (
            Method::GET,
            "/api/personal-assist/style?accountId=acct-a",
            Value::Null,
        ),
        (
            Method::POST,
            "/api/personal-assist/style/examples",
            json!({ "accountId": "acct-a", "text": "좋아요, 목요일에 뵐게요!" }),
        ),
        (
            Method::DELETE,
            "/api/personal-assist/style/examples/pa-ex-1?accountId=acct-a",
            Value::Null,
        ),
        (
            Method::POST,
            "/api/personal-assist/style/revoke",
            json!({ "accountId": "acct-a" }),
        ),
    ]
}

async fn assert_disabled_everywhere(port: u16) {
    let (status, snapshot) = request(port, &Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    assert_eq!(
        snapshot["capabilities"]["items"]["personal_assist.reply_style"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    for (method, path, body) in journey() {
        let (status, resp) = request(port, &method, path, &body).await;
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {path}: {resp}"
        );
        assert_eq!(resp["error"]["code"], "capability_unavailable", "{path}");
        assert_eq!(
            resp["error"]["capability"], "personal_assist.reply_style",
            "{path}"
        );
        assert_eq!(resp["error"]["reason"], "disabled", "{path}");
    }
}

#[tokio::test]
async fn disabled_reply_style_journey_rejects_every_route_across_restart_with_zero_rows() {
    let root = temp_root();
    let server = start(&root.0).await;
    assert_disabled_everywhere(server.local_addr.port()).await;
    server.shutdown().await;

    let restarted = start(&root.0).await;
    assert_disabled_everywhere(restarted.local_addr.port()).await;
    restarted.shutdown().await;

    let db = DeskDb::open(
        &root.0.join("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen db");
    for table in TABLES {
        let count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
            })
            .expect("count");
        assert_eq!(count, 0, "{table}");
    }
}
