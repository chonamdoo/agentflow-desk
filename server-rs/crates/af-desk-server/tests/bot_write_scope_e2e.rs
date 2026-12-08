#![forbid(unsafe_code)]

use std::{fs, path::PathBuf};

use af_desk_server::{
    config::{Config, HostMode},
    server::{RunningServer, spawn_server},
};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "bot-write-scope-e2e-token-0123456789abcdef";

struct Fx {
    srv: RunningServer,
    root: PathBuf,
}

impl Fx {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-bot-scope-e2e-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        for dir in [&data, &lock] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "bot-scope-test".into(),
            instance_id: "bot-scope-test".into(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(cfg, None).await.expect("spawn server");
        Self { srv, root }
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let io = TokioIo::new(
            TcpStream::connect(("127.0.0.1", self.srv.port()))
                .await
                .expect("tcp connect"),
        );
        let (mut tx, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("http1 handshake");
        tokio::spawn(conn);
        let bytes = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.srv.port()))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes))
            .expect("build request");
        let resp = tx.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let json = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
        (status, json)
    }

    async fn finish(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

fn workspace_write() -> Value {
    json!({ "direct": { "mode": "workspace_write" } })
}

fn read_only() -> Value {
    json!({ "direct": { "mode": "read_only", "reason": "as_configured" } })
}

fn agy_unavailable() -> Value {
    json!({
        "direct": {
            "mode": "unavailable",
            "reason": "as_configured",
            "blockedBy": "providers.agy_read_only"
        }
    })
}

async fn create_bot(fx: &Fx, id: &str, harness: &str, write_mode: &str) -> Value {
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": id,
                "slug": id,
                "displayName": id,
                "role": "engineer",
                "agentHarness": harness,
                "model": "offline-model",
                "writeMode": write_mode
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    created
}

#[tokio::test]
async fn bot_responses_carry_effective_write_scope_for_every_provider_and_mode() {
    let fx = Fx::start().await;

    let cases = [
        (
            "bot-claude-ww",
            "claude",
            "workspace_write",
            workspace_write(),
        ),
        ("bot-claude-ro", "claude", "read_only", read_only()),
        ("bot-agy-ww", "agy", "workspace_write", workspace_write()),
        ("bot-agy-ro", "agy", "read_only", agy_unavailable()),
    ];

    for (id, harness, mode, expected) in &cases {
        let created = create_bot(&fx, id, harness, mode).await;
        assert_eq!(
            created["bot"]["effectiveWriteScope"], *expected,
            "create {id}: {created}"
        );
    }

    let (st, list) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let listed = list["bots"].as_array().expect("bots array");
    for (id, _, _, expected) in &cases {
        let bot = listed
            .iter()
            .find(|b| b["botId"] == *id)
            .unwrap_or_else(|| panic!("{id} missing from list"));
        assert_eq!(bot["effectiveWriteScope"], *expected, "list {id}");
    }

    let (st, board) = fx.req(Method::GET, "/api/bots/board", None).await;
    assert_eq!(st, StatusCode::OK, "{board}");
    for (id, _, _, expected) in &cases {
        let bot = board["bots"]
            .as_array()
            .expect("board bots")
            .iter()
            .find(|b| b["botId"] == *id)
            .unwrap_or_else(|| panic!("{id} missing from board"));
        assert_eq!(bot["effectiveWriteScope"], *expected, "board {id}");
    }

    for (id, _, _, expected) in &cases {
        let (st, detail) = fx.req(Method::GET, &format!("/api/bots/{id}"), None).await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        assert_eq!(
            detail["bot"]["effectiveWriteScope"], *expected,
            "detail {id}"
        );
        assert_eq!(detail["effectiveWriteScope"], *expected, "detail top {id}");
    }

    let (st, updated) = fx
        .req(
            Method::PATCH,
            "/api/bots/bot-agy-ro",
            Some(json!({ "writeMode": "workspace_write" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["bot"]["effectiveWriteScope"], workspace_write());

    let (st, updated) = fx
        .req(
            Method::PATCH,
            "/api/bots/bot-agy-ww",
            Some(json!({ "writeMode": "read_only" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["bot"]["effectiveWriteScope"], agy_unavailable());

    let (st, updated) = fx
        .req(
            Method::PATCH,
            "/api/bots/bot-claude-ww",
            Some(json!({ "writeMode": "read_only" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["bot"]["effectiveWriteScope"], read_only());

    fx.finish().await;
}
