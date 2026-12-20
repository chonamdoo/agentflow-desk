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
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::{Duration, timeout};

const TOKEN: &str = "personal-assist-1082-e2e-token-0123456789abcdef";

const TABLES: [&str; 7] = [
    "personal_reply_drafts",
    "personal_assist_install_owner",
    "personal_assist_server_receipts",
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
    if path.starts_with("/api/personal-assist/") {
        assert_eq!(
            resp.headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
    }
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn assert_unavailable_before_body(port: u16, path: &str) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let headers = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: 200\r\nExpect: 100-continue\r\n\r\n"
    );
    stream.write_all(headers.as_bytes()).await.unwrap();
    let mut status = String::new();
    timeout(
        Duration::from_secs(3),
        BufReader::new(stream).read_line(&mut status),
    )
    .await
    .expect("route waited for the request body")
    .unwrap();
    assert!(status.starts_with("HTTP/1.1 503 "), "{path} {status}");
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
            "/api/personal-assist/drafts",
            json!({"clientRequestId":"9af75cb2-27d8-4ad0-aa22-cc3dbc418e72","input":"답장"}),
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
    assert_unavailable_before_body(port, "/api/personal-assist/signals").await;
    assert_unavailable_before_body(port, "/api/personal-assist/drafts").await;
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

#[tokio::test]
async fn failed_receipt_transition_blocks_only_personal_assist_until_reopen() {
    let root = temp_root();
    let path = root.0.join("data/agentflow.db");
    let open = || DeskDb::open(&path, Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let db = open();
    db.with_conn(|conn| Ok(conn.execute_batch(
        "DROP TABLE personal_assist_server_receipts;
         INSERT INTO personal_assist_exposures
            (suggestion_id,account_id,feature,request_id,device_id,status,evidence_count,claimed_at_ms,lease_expires_at_ms)
            VALUES ('legacy','account','reply_style','request','device','shown',3,1,2);
         CREATE TRIGGER block_transition BEFORE UPDATE ON personal_assist_exposures
            BEGIN SELECT RAISE(ABORT, 'transition blocked'); END;"
    )?)).unwrap();
    drop(db);
    let server = start(&root.0).await;
    let port = server.local_addr.port();
    let (status, _) = request(port, &Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_unavailable_before_body(port, "/api/personal-assist/style/examples").await;
    for (method, path, _) in journey() {
        let (status, body) = request(port, &method, path, &Value::Null).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {body}");
        assert_eq!(
            body["error"]["reason"], "missing_dependency",
            "{path}: {body}"
        );
    }
    server.shutdown().await;
    let failed = open();
    assert!(!failed.personal_assist_ready());
    failed
        .with_conn(|conn| {
            let open: i64 = conn.query_row(
                "SELECT COUNT(*) FROM personal_assist_exposures WHERE status = 'shown'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(open, 1);
            let migrated: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE name = 'personal_assist_server_receipts'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(migrated, 0);
            conn.execute_batch("DROP TRIGGER block_transition")?;
            Ok(())
        })
        .unwrap();
    drop(failed);
    let restarted = start(&root.0).await;
    assert_disabled_everywhere(restarted.local_addr.port()).await;
    restarted.shutdown().await;
    let restored = open();
    assert!(restored.personal_assist_ready());
    restored
        .with_conn(|conn| {
            let invalidated: i64 = conn.query_row(
                "SELECT COUNT(*) FROM personal_assist_exposures WHERE status = 'invalidated'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(invalidated, 1);
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn personal_host_status_and_claim_e2e() {
    let root = temp_root();
    let server = start(&root.0).await;
    let port = server.local_addr.port();

    let (status, host_status) = request(
        port,
        &Method::GET,
        "/api/personal-connections/host/status",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{host_status}");
    assert_eq!(host_status["lease"]["restorePaused"], false);
    assert!(host_status["boundaries"]["network"]["available"].is_boolean());

    let (status, claimed) = request(
        port,
        &Method::POST,
        "/api/personal-connections/host/claim",
        &json!({ "hostId": "vm-e2e-1", "hostKind": "dedicated_vm" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    assert_eq!(claimed["lease"]["activeHostId"], "vm-e2e-1");
    assert_eq!(claimed["lease"]["hostEpoch"], 1);

    server.shutdown().await;
}
