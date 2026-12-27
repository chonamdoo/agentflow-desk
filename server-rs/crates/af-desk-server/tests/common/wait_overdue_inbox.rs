use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::test_support::migrations_dir;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::attach::AfAttachConfig;
use af_desk_server::server::{RunningServer, spawn_server_with_attach_and_projection_poll};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use super::af_board::install_fake_af;

const TEST_TOKEN: &str = "wait-overdue-token-0123456789abcdef";
const BACKOFF_ID: &str = "af:proj-wait:card:backoff:wait_overdue";
const CI_ID: &str = "af:proj-wait:card:ci:wait_overdue";

struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("af-wait-overdue-{}", uuid::Uuid::new_v4()));
        let fx = Self { root };
        for dir in ["data", "lock", "state", "repo"] {
            fs::create_dir_all(fx.root.join(dir)).expect("mkdir");
        }
        fx
    }

    fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    fn board_file(&self) -> PathBuf {
        self.root.join("board.json")
    }

    fn write_board(&self, runs: &[(&str, &str, u64)]) {
        let rows: Vec<Value> = runs
            .iter()
            .map(|(name, kind, since)| {
                json!({
                    "run": format!("run-{name}"),
                    "origin": format!("card:{name}"),
                    "desired": "live",
                    "card_state": "WORKING",
                    "worktree": path_text(&self.root.join("repo")),
                    "provider": "never-seen-cli",
                    "host": "another-host",
                    "waiting": {
                        "kind": kind, "since": since, "retry_at": null, "retries": 1, "argv": null
                    },
                })
            })
            .collect();
        let cards: Vec<Value> = runs
            .iter()
            .map(|(name, _, _)| {
                json!({
                    "key": format!("card:{name}"),
                    "origin": format!("card:{name}"),
                    "title": name,
                    "provider": "never-seen-cli",
                    "host": "another-host",
                    "request_id": format!("req-{name}"),
                    "run": format!("run-{name}"),
                    "card_state": "WORKING",
                })
            })
            .collect();
        let board = json!({
            "schema": "af-board/1",
            "state_root": path_text(&self.root.join("state")),
            "global": { "hold": null, "roles": [] },
            "self": { "version": "2.0.0-alpha.2" },
            "projects": [{
                "id": "proj-wait",
                "path": path_text(&self.root.join("repo")),
                "kit": { "version": "2.0.0-alpha.2" },
                "board": {
                    "schema": "af-board/1",
                    "runs": rows,
                    "requests": [],
                    "cards": cards,
                    "prs": [],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "proj-wait" },
                    "capacity": { "max_live_runs": 4, "counted": 0 }
                }
            }]
        });
        fs::write(self.board_file(), board.to_string()).expect("write board");
    }

    async fn start(&self, class_b_off: bool) -> RunningServer {
        install_fake_af(
            &self.root.join("bin"),
            &self.data_dir(),
            &self.root.join("state"),
            &self.board_file(),
            None,
        );
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: self.root.join("lock"),
            data_dir: Some(self.data_dir()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.0.0-wait-overdue".to_string(),
            instance_id: format!("inst-wait-{}", uuid::Uuid::new_v4()),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        spawn_server_with_attach_and_projection_poll(
            config,
            None,
            Some(AfAttachConfig {
                poll_interval: Duration::from_millis(50),
                class_b_off_override: Some(class_b_off),
                ..AfAttachConfig::default()
            }),
            Duration::from_millis(50),
        )
        .await
        .expect("spawn server")
    }

    fn af_writes(&self) -> usize {
        fs::read_to_string(self.data_dir().join("af-calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|call| call["kind"] == "write")
            .count()
    }
}

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs()
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let payload = body.map(|v| v.to_string()).unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let value = serde_json::from_slice(&raw)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw) }));
    (status, value)
}

type InboxWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open_ws(port: u16) -> InboxWs {
    let (st, ticket) = http_req(port, Method::POST, "/api/auth/ws-ticket", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{ticket}");
    let ticket = ticket["ticket"].as_str().expect("ticket");
    tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws?ticket={ticket}"))
        .await
        .expect("ws connect")
        .0
}

async fn wait_for_overdue_ids(ws: &mut InboxWs, want: &[&str]) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let msg = ws.next().await.expect("ws open").expect("ws message");
            let tokio_tungstenite::tungstenite::Message::Text(text) = msg else {
                continue;
            };
            let frame: Value = serde_json::from_str(text.as_str()).expect("frame json");
            if frame["type"] == "inbox" && overdue_ids(&frame["items"]) == want {
                return;
            }
        }
    })
    .await
    .expect("inbox frame before timeout");
}

async fn poll_inbox(port: u16, want: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let (st, listed) = http_req(port, Method::GET, "/api/inbox", None).await;
            if st == StatusCode::OK && want(&listed) {
                return listed;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("inbox before timeout")
}

fn overdue_ids(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .expect("items")
        .iter()
        .filter(|item| item["kind"] == "wait_overdue")
        .filter_map(|item| item["id"].as_str())
        .collect()
}

#[tokio::test]
async fn an_overdue_wait_reaches_the_inbox_once_and_leaves_when_it_ends_or_is_turned_off() {
    let fx = Fixture::new();
    let old = now_secs() - 2 * 60 * 60;
    let recent = now_secs() - 60;
    fx.write_board(&[("busy", "none", 0)]);
    let srv = fx.start(false).await;
    let port = srv.port();
    let mut ws = open_ws(port).await;
    fx.write_board(&[
        ("backoff", "provider_backoff", old),
        ("ci", "ci", old),
        ("fresh", "ci", recent),
        ("busy", "none", 0),
    ]);
    wait_for_overdue_ids(&mut ws, &[BACKOFF_ID, CI_ID]).await;

    let (st, listed) = http_req(port, Method::GET, "/api/inbox?projectId=proj-wait", None).await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert_eq!(overdue_ids(&listed), vec![BACKOFF_ID, CI_ID], "{listed}");
    let item = listed
        .as_array()
        .expect("list")
        .iter()
        .find(|item| item["id"] == BACKOFF_ID)
        .expect("backoff item");
    assert_eq!(item["status"], "open");
    assert_eq!(item["priority"], "high");
    assert_eq!(item["notify"], "needs_you");
    let af = &item["resolution"]["af"];
    assert_eq!(af["project"], "proj-wait");
    assert_eq!(af["cardKey"], "card:backoff");
    assert_eq!(af["run"], "run-backoff");
    assert_eq!(af["waitingKind"], "provider_backoff");
    assert_eq!(af["deadlineMs"], 1_800_000);

    let (_, other) = http_req(port, Method::GET, "/api/inbox?projectId=proj-other", None).await;
    assert_eq!(other, json!([]));

    let (st, refused) = http_req(
        port,
        Method::POST,
        &format!("/api/inbox/{BACKOFF_ID}/resolve"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "af_inbox_read_only");
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("af.progress")),
        "{refused}"
    );

    let (st, saved) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "af": { "progress": { "providerBackoffDeadlineMs": 0 } } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    wait_for_overdue_ids(&mut ws, &[CI_ID]).await;

    fx.write_board(&[("backoff", "provider_backoff", old), ("ci", "none", 0)]);
    wait_for_overdue_ids(&mut ws, &[]).await;
    assert_eq!(fx.af_writes(), 0, "a notice must not change any run");
    srv.shutdown().await;
}

#[tokio::test]
async fn a_restart_keeps_one_item_and_class_b_off_hides_it() {
    let fx = Fixture::new();
    fx.write_board(&[("ci", "ci", now_secs() - 2 * 60 * 60)]);
    let mut seen = Vec::new();
    for _ in 0..2 {
        let srv = fx.start(false).await;
        let listed = poll_inbox(srv.port(), |items| overdue_ids(items) == [CI_ID]).await;
        seen.push(listed);
        srv.shutdown().await;
    }
    assert_eq!(seen[0], seen[1]);

    let srv = fx.start(true).await;
    let (st, listed) = http_req(srv.port(), Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert_eq!(overdue_ids(&listed), Vec::<&str>::new(), "{listed}");
    srv.shutdown().await;
}
