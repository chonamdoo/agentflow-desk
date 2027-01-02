#![forbid(unsafe_code)]

#[path = "../fixtures/room_proposal_provider.rs"]
mod room_proposal_provider;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "dc4-metrics-wiring-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(20);

struct Fx {
    server: RunningServer,
    root: PathBuf,
}

impl Fx {
    async fn start(provider_lines: &[String]) -> Self {
        let root = std::env::temp_dir().join(format!("af-dc4-metrics-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(root.join("repo")).expect("repo dir");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(data_dir),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "dc4-metrics".to_string(),
                instance_id: "dc4-metrics".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
        let fx = Self { server, root };
        fx.set_provider_lines(provider_lines);
        fx
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn set_provider_lines(&self, provider_lines: &[String]) {
        let script = self.root.join("fake-provider.sh");
        let body: String = provider_lines
            .iter()
            .map(|line| format!("printf '%s\\n' '{line}'\n"))
            .collect();
        fs::write(&script, format!("#!/bin/sh\nset -eu\n{body}")).expect("write provider");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod provider");
        self.server.set_test_provider_bin(Some(script));
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let port = self.server.port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(conn);
        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(body.to_string())
        };
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(payload))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn summary(&self, query: &str) -> Value {
        let (st, summary) = self
            .request(
                Method::GET,
                &format!("/api/decision-metrics/summary{query}"),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{summary}");
        summary
    }

    async fn wait_summary(&self, query: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let summary = self.summary(query).await;
            if ready(&summary) {
                return summary;
            }
            assert!(
                Instant::now() < deadline,
                "summary never matched: {summary}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn wait_session_settled(&self, sid: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let (st, snap) = self
                .request(
                    Method::GET,
                    &format!("/api/sessions/{sid}/snapshot"),
                    Value::Null,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{snap}");
            let settled = snap["turns"].as_array().is_some_and(|turns| {
                !turns.is_empty()
                    && turns
                        .iter()
                        .all(|t| matches!(t["status"].as_str(), Some("completed" | "failed")))
            });
            if settled {
                return;
            }
            assert!(Instant::now() < deadline, "session did not settle: {snap}");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn new_session(&self, text: &str) -> String {
        let (st, sess) = self
            .request(
                Method::POST,
                "/api/sessions",
                json!({ "provider": "codex", "cwd": self.repo(), "input": { "text": text } }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{sess}");
        let sid = sess["sessionId"].as_str().expect("sid").to_string();
        self.wait_session_settled(&sid).await;
        sid
    }

    async fn create_bot(&self, bot_id: &str) {
        let (st, bot) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": bot_id,
                    "slug": bot_id,
                    "displayName": "Metrics Bot",
                    "role": "coding",
                    "agentHarness": "codex"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn link(path: &str) -> Value {
    json!({ "kind": "link", "url": format!("https://example.com/{path}") })
}

fn decision_block() -> Value {
    json!({
        "kind": "choice_list",
        "title": "Pick",
        "content": {
            "options": [
                {
                    "id": "a",
                    "title": "Option A",
                    "pros": [{ "text": "backed", "evidence": [link("a")] }]
                },
                {
                    "id": "b",
                    "title": "Option B",
                    "cons": [{ "text": "unbacked" }]
                }
            ],
            "recommendation": { "optionId": "b", "reason": "cheaper", "evidence": [link("b")] }
        }
    })
}

fn codex_reply_lines(text: &str) -> Vec<String> {
    vec![
        json!({ "type": "thread.started", "thread_id": "t-dc4m" }).to_string(),
        json!({ "type": "item.completed", "item": { "id": "m1", "type": "agent_message", "text": text } })
            .to_string(),
        json!({ "type": "turn.completed", "usage": { "input_tokens": 1, "output_tokens": 1 } })
            .to_string(),
    ]
}

fn card_reply_lines() -> Vec<String> {
    codex_reply_lines(&format!("고르세요\n```a2ui\n{}\n```", decision_block()))
}

#[tokio::test]
async fn t_met_wiring_session_card_is_recorded_with_closed_counts() {
    let fx = Fx::start(&card_reply_lines()).await;
    assert_eq!(fx.summary("").await["cardCount"], 0);
    let _sid = fx.new_session("선택지를 만들어 줘").await;
    let summary = fx
        .wait_summary("?surface=session", |s| s["cardCount"] == 1)
        .await;
    assert_eq!(summary["claimsTotal"], 2, "{summary}");
    assert_eq!(summary["claimsGrounded"], 1, "{summary}");
    assert_eq!(summary["unverifiedCount"], 1, "{summary}");
    assert_eq!(summary["codes"], json!({ "no_evidence": 1 }), "{summary}");
    assert_eq!(summary["kinds"], json!({ "link": 2 }), "{summary}");
    assert_eq!(summary["selectedCount"], 0, "{summary}");
    assert_eq!(fx.summary("?surface=room").await["cardCount"], 0);
    assert_eq!(fx.summary("?surface=bot").await["cardCount"], 0);
}

#[tokio::test]
async fn t_met_wiring_session_owner_reply_with_option_title_is_the_selection() {
    let fx = Fx::start(&card_reply_lines()).await;
    let matching = fx.new_session("선택지를 만들어 줘").await;
    let unrelated = fx.new_session("선택지를 만들어 줘").await;
    fx.wait_summary("", |s| s["cardCount"] == 2).await;
    fx.set_provider_lines(&codex_reply_lines("알겠습니다"));

    let (st, sent) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{unrelated}/messages"),
            json!({ "text": "다른 이야기를 해 봅시다" }),
        )
        .await;
    assert!(st.is_success(), "{sent}");
    assert_eq!(fx.summary("").await["selectedCount"], 0);

    let (st, sent) = fx
        .request(
            Method::POST,
            &format!("/api/sessions/{matching}/messages"),
            json!({ "text": "  Option A " }),
        )
        .await;
    assert!(st.is_success(), "{sent}");
    let summary = fx.summary("").await;
    assert_eq!(summary["selectedCount"], 1, "{summary}");
    assert_eq!(summary["recommendedSelectedCount"], 1, "{summary}");
    assert_eq!(
        summary["recommendedMatchCount"], 0,
        "A was chosen while B was recommended: {summary}"
    );
}

#[tokio::test]
async fn t_met_wiring_first_turn_text_equal_to_an_option_title_is_not_a_selection() {
    let fx = Fx::start(&card_reply_lines()).await;
    fx.new_session("Option A").await;
    let summary = fx.wait_summary("", |s| s["cardCount"] == 1).await;
    assert_eq!(summary["selectedCount"], 0, "{summary}");
}

fn room_proposal() -> Value {
    json!({
        "reason": "고르세요",
        "options": [
            {
                "optionId": "doc",
                "actionKind": "save_research_artifact",
                "label": "Save doc",
                "params": { "title": "Findings", "content": "body" },
                "pros": [{ "text": "documented", "evidence": [link("doc")] }],
                "cons": [{ "text": "slow" }]
            },
            { "optionId": "close", "actionKind": "dismiss", "label": "Close" }
        ],
        "recommendation": { "optionId": "doc", "reason": "keeps findings", "evidence": [link("rec")] }
    })
}

async fn room_with_card(fx: &Fx, room_id: &str, bot_id: &str) -> String {
    let (st, created) = fx
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": room_id,
                "name": room_id,
                "mode": "coordinator",
                "coordinatorBotId": bot_id,
                "members": [bot_id],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st, sent) = fx
        .request(
            Method::POST,
            &format!("/api/bots/rooms/{room_id}/messages"),
            json!({ "content": "제안해 줘", "replyTarget": { "mode": "bot", "botId": bot_id } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let deadline = Instant::now() + WAIT;
    loop {
        let (st, room) = fx
            .request(
                Method::GET,
                &format!("/api/bots/rooms/{room_id}"),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{room}");
        if let Some(card) = room["ownerCards"]
            .as_array()
            .and_then(|cards| cards.first())
            .filter(|_| room["state"] == "COMPLETED")
        {
            return card["cardId"].as_str().expect("cardId").to_string();
        }
        assert!(Instant::now() < deadline, "room did not complete: {room}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

#[tokio::test]
async fn t_met_wiring_room_card_is_recorded_and_commit_selects_but_dismiss_does_not() {
    let fx = Fx::start(&[]).await;
    room_proposal_provider::install(&fx.root, &room_proposal());
    fx.create_bot("bot-dc4m-room").await;

    let committed_card = room_with_card(&fx, "room-dc4m-1", "bot-dc4m-room").await;
    let summary = fx
        .wait_summary("?surface=room", |s| s["cardCount"] == 1)
        .await;
    assert_eq!(summary["claimsTotal"], 2, "{summary}");
    assert_eq!(summary["claimsGrounded"], 1, "{summary}");
    assert_eq!(summary["codes"], json!({ "no_evidence": 1 }), "{summary}");
    assert_eq!(summary["kinds"], json!({ "link": 2 }), "{summary}");
    assert_eq!(summary["selectedCount"], 0, "{summary}");

    let (st, done) = fx
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-dc4m-1/cards/{committed_card}/commit"),
            json!({ "actionKind": "save_research_artifact", "optionId": "doc" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{done}");
    let summary = fx.summary("?surface=room").await;
    assert_eq!(summary["selectedCount"], 1, "{summary}");
    assert_eq!(summary["recommendedSelectedCount"], 1, "{summary}");
    assert_eq!(summary["recommendedMatchCount"], 1, "{summary}");

    let dismissed_card = room_with_card(&fx, "room-dc4m-2", "bot-dc4m-room").await;
    fx.wait_summary("?surface=room", |s| s["cardCount"] == 2)
        .await;
    let (st, done) = fx
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-dc4m-2/cards/{dismissed_card}/commit"),
            json!({ "actionKind": "dismiss", "optionId": "close" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{done}");
    let summary = fx.summary("?surface=room").await;
    assert_eq!(summary["cardCount"], 2, "{summary}");
    assert_eq!(
        summary["selectedCount"], 1,
        "dismiss is not a selection: {summary}"
    );
}

#[tokio::test]
async fn t_met_wiring_room_card_counts_normalization_and_grounding_codes() {
    let proposal = json!({
        "reason": "고르세요",
        "options": [
            {
                "optionId": "doc",
                "actionKind": "save_research_artifact",
                "label": "Save doc",
                "params": { "title": "Findings", "content": "body" },
                "pros": [{ "text": "cited", "evidence": [
                    { "kind": "file_line", "path": "src/missing_file.rs", "line": 3 }
                ] }],
                "cons": [{ "text": "slow" }]
            },
            { "optionId": "close", "actionKind": "dismiss", "label": "Close" }
        ],
        "recommendation": { "optionId": "ghost", "reason": "unknown option", "evidence": [link("rec")] }
    });
    let fx = Fx::start(&[]).await;
    room_proposal_provider::install(&fx.root, &proposal);
    fx.create_bot("bot-dc4m-codes").await;
    room_with_card(&fx, "room-dc4m-codes", "bot-dc4m-codes").await;
    let summary = fx
        .wait_summary("?surface=room", |s| s["cardCount"] == 1)
        .await;
    assert_eq!(
        summary["codes"],
        json!({ "file_not_found": 1, "no_evidence": 1, "option_mismatch": 1 }),
        "{summary}"
    );
    assert_eq!(summary["unverifiedCount"], 3, "{summary}");
}

#[tokio::test]
async fn t_met_wiring_bot_block_is_recorded_and_submit_selects_the_matching_option() {
    let fx = Fx::start(&[]).await;
    fx.create_bot("bot-dc4m-bot").await;
    let mut block = decision_block();
    block["blockId"] = json!("blk-dc4m-1");
    let (st, created) = fx
        .request(Method::POST, "/api/bots/bot-dc4m-bot/genui", block)
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let summary = fx.summary("?surface=bot").await;
    assert_eq!(summary["cardCount"], 1, "{summary}");
    assert_eq!(summary["claimsTotal"], 2, "{summary}");
    assert_eq!(summary["codes"], json!({ "no_evidence": 1 }), "{summary}");
    assert_eq!(summary["selectedCount"], 0, "{summary}");

    let (st, submitted) = fx
        .request(
            Method::POST,
            "/api/bots/bot-dc4m-bot/genui/blk-dc4m-1/submit",
            json!({ "values": { "choice": "b", "note": "free text" } }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{submitted}");
    let summary = fx.summary("?surface=bot").await;
    assert_eq!(summary["selectedCount"], 1, "{summary}");
    assert_eq!(summary["recommendedSelectedCount"], 1, "{summary}");
    assert_eq!(summary["recommendedMatchCount"], 1, "{summary}");

    let mut metric_card = json!({
        "blockId": "blk-dc4m-metric",
        "kind": "metric_card",
        "title": "Not a decision",
        "content": { "value": 3 }
    });
    metric_card["content"]["options"] = json!([{ "id": "a", "title": "A" }]);
    let (st, created) = fx
        .request(Method::POST, "/api/bots/bot-dc4m-bot/genui", metric_card)
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(fx.summary("?surface=bot").await["cardCount"], 1);
}

#[tokio::test]
async fn t_met_api_route_rejects_invalid_queries_over_http() {
    let fx = Fx::start(&[]).await;
    for (query, code) in [
        ("?since=abc", "invalid_since"),
        ("?surface=pm", "invalid_surface"),
    ] {
        let (st, body) = fx
            .request(
                Method::GET,
                &format!("/api/decision-metrics/summary{query}"),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], code, "{body}");
    }
    let empty = fx.summary("?since=1").await;
    assert_eq!(empty["cardCount"], 0);
    assert_eq!(empty["codes"], json!({}));
}

struct ChildServer {
    child: std::process::Child,
    port: u16,
    root: PathBuf,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl ChildServer {
    async fn start(b_off: bool) -> Self {
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;
        let root =
            std::env::temp_dir().join(format!("af-dc4-metrics-child-{}", uuid::Uuid::new_v4()));
        for d in ["home", "lock", "data"] {
            fs::create_dir_all(root.join(d)).expect("mkdir");
        }
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TOKEN}\n")).expect("token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let stub = root.join("stub-provider.sh");
        fs::write(&stub, "#!/bin/sh\nexit 0\n").expect("stub");
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("chmod stub");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", root.join("home"))
        .env("AFDESK_TEST_PROVIDER_BIN", &stub)
        .env_remove("AF_B_OFF")
        .env_remove("AFDESK_B_OFF");
        if b_off {
            cmd.env("AFDESK_B_OFF", "1");
        }
        let spawned = cmd
            .args(["--host", "127.0.0.1", "--port", "0"])
            .args(["--token-file", token_path.to_str().expect("path")])
            .args(["--lock-home", root.join("lock").to_str().expect("path")])
            .args(["--data-dir", root.join("data").to_str().expect("path")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let child = match spawned {
            Ok(child) => child,
            Err(err) => {
                let _ = fs::remove_dir_all(&root);
                panic!("spawn: {err}");
            }
        };
        let mut server = Self {
            child,
            port: 0,
            root,
        };
        let mut reader = BufReader::new(server.child.stdout.take().expect("stdout"));
        let mut line = String::new();
        assert!(reader.read_line(&mut line).expect("ready") > 0);
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        server.port = ready["port"].as_u64().expect("port") as u16;
        std::thread::spawn(move || {
            let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
        });
        server
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let socket = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(conn);
        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(body.to_string())
        };
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(payload))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn post_card(&self) {
        let (st, bot) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({ "botId": "bot-child", "slug": "bot-child", "displayName": "C", "role": "coding", "agentHarness": "codex" }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
        let mut block = decision_block();
        block["blockId"] = json!("blk-child");
        let (st, created) = self
            .request(Method::POST, "/api/bots/bot-child/genui", block)
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    fn metric_rows(&self) -> i64 {
        let db = af_desk_db::DeskDb::open(
            &self.root.join("data").join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        db.with_conn(|conn| {
            Ok(
                conn.query_row("SELECT COUNT(*) FROM decision_card_metrics", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("count")
    }

    fn reverted_rows(&self) -> i64 {
        let db = af_desk_db::DeskDb::open(
            &self.root.join("data").join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM decision_card_metrics WHERE reverted_at IS NOT NULL",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("reverted count")
    }

    fn summary_reverted_count(&self) -> i64 {
        let db = af_desk_db::DeskDb::open(
            &self.root.join("data").join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        db.decision_metrics_summary(None, Some("session"))
            .expect("summary")
            .reverted_count
    }

    async fn request_with_auth(
        &self,
        method: Method,
        path: &str,
        auth: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let socket = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(conn);
        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(body.to_string())
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("content-type", "application/json");
        if let Some(value) = auth {
            builder = builder.header("authorization", value);
        }
        let req = builder.body(Full::new(payload)).expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn wait_session_settled(&self, sid: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let (st, snap) = self
                .request(
                    Method::GET,
                    &format!("/api/sessions/{sid}/snapshot"),
                    Value::Null,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{snap}");
            let settled = snap["turns"].as_array().is_some_and(|turns| {
                !turns.is_empty()
                    && turns
                        .iter()
                        .all(|t| matches!(t["status"].as_str(), Some("completed" | "failed")))
            });
            if settled {
                return;
            }
            assert!(Instant::now() < deadline, "session did not settle: {snap}");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn wait_checkpoint_count(&self, sid: &str, min_count: usize) {
        let deadline = Instant::now() + WAIT;
        loop {
            let (st, body) = self
                .request(
                    Method::GET,
                    &format!("/api/sessions/{sid}/checkpoints"),
                    Value::Null,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let count = body["checkpoints"].as_array().map_or(0, std::vec::Vec::len);
            if count >= min_count {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "checkpoints never reached {min_count}: {body}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    fn init_git_repo(&self) -> PathBuf {
        let repo = self.root.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.name", "Metrics Test"],
            vec!["config", "user.email", "metrics@example.test"],
        ] {
            let st = af_desk_server::git_env::git_std_command()
                .args(&args)
                .current_dir(&repo)
                .status()
                .expect("git");
            assert!(st.success(), "git {args:?} failed");
        }
        fs::write(repo.join("README.md"), "baseline\n").expect("write readme");
        for args in [
            vec!["add", "README.md"],
            vec![
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        ] {
            let st = af_desk_server::git_env::git_std_command()
                .args(&args)
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
                .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
                .status()
                .expect("git");
            assert!(st.success(), "git {args:?} failed");
        }
        repo
    }

    fn write_turn_provider(&self, reply_lines: &[String]) {
        let stub = self.root.join("stub-provider.sh");
        let body: String = reply_lines
            .iter()
            .map(|line| format!("printf '%s\\n' '{line}'\n"))
            .collect();
        fs::write(&stub, format!("#!/bin/sh\nset -eu\n{body}")).expect("stub");
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("chmod stub");
    }
}

#[tokio::test]
async fn t_met_off_child_process_with_class_b_off_writes_no_rows_and_api_is_404() {
    let on = ChildServer::start(false).await;
    on.post_card().await;
    assert_eq!(
        on.metric_rows(),
        1,
        "control: metrics are recorded when Class B is on"
    );
    let (st, summary) = on
        .request(Method::GET, "/api/decision-metrics/summary", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{summary}");
    assert_eq!(summary["cardCount"], 1);

    let off = ChildServer::start(true).await;
    off.post_card().await;
    assert_eq!(off.metric_rows(), 0);
    let (st, body) = off
        .request(Method::GET, "/api/decision-metrics/summary", Value::Null)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "decision_metrics_disabled", "{body}");
}

async fn run_session_select_and_restore(server: &ChildServer) -> (String, PathBuf) {
    let repo = server.init_git_repo();
    server.write_turn_provider(&card_reply_lines());
    let (st, proj) = server
        .request(
            Method::POST,
            "/api/projects",
            json!({ "name": "metrics-demo", "path": repo }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let (st, sess) = server
        .request(
            Method::POST,
            "/api/sessions",
            json!({
                "projectId": proj["project"]["id"],
                "role": "agent",
                "provider": "codex",
                "cwd": repo,
                "input": { "text": "선택지를 만들어 줘" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();
    server.wait_session_settled(&sid).await;
    server.wait_checkpoint_count(&sid, 2).await;

    server.write_turn_provider(&card_reply_lines());
    let (st, sent_b) = server
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            json!({ "text": "Option A" }),
        )
        .await;
    assert!(st.is_success(), "{sent_b}");
    server.wait_session_settled(&sid).await;
    server.wait_checkpoint_count(&sid, 3).await;

    server.write_turn_provider(&codex_reply_lines("적용했습니다"));
    let (st, sent_b_pick) = server
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            json!({ "text": "Option A" }),
        )
        .await;
    assert!(st.is_success(), "{sent_b_pick}");
    server.wait_session_settled(&sid).await;
    server.wait_checkpoint_count(&sid, 4).await;
    fs::write(repo.join("README.md"), "after-accept\n").expect("modify readme");
    (sid, repo)
}

#[tokio::test]
async fn t_met_wiring_checkpoint_restore_records_single_revert_and_class_b_off_records_none() {
    let on = ChildServer::start(false).await;
    let (sid, repo) = run_session_select_and_restore(&on).await;
    assert_eq!(on.metric_rows(), 2);
    assert_eq!(on.reverted_rows(), 0);
    assert_eq!(on.summary_reverted_count(), 0);

    let (unauth_st, _) = on
        .request_with_auth(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            None,
            json!({ "index": 0 }),
        )
        .await;
    assert_eq!(unauth_st, StatusCode::UNAUTHORIZED);
    assert_eq!(on.reverted_rows(), 0);

    let (bad_st, bad_body) = on
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            json!({}),
        )
        .await;
    assert_eq!(bad_st, StatusCode::BAD_REQUEST, "{bad_body}");
    assert_eq!(on.reverted_rows(), 0);

    let (cp_st, cp_body) = on
        .request(
            Method::GET,
            &format!("/api/sessions/{sid}/checkpoints"),
            Value::Null,
        )
        .await;
    assert_eq!(cp_st, StatusCode::OK, "{cp_body}");
    let latest_cp_idx = cp_body["checkpoints"]
        .as_array()
        .and_then(|arr| arr.last())
        .and_then(|c| c["index"].as_i64())
        .expect("latest cp index");
    let (later_st, later_body) = on
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            json!({ "index": latest_cp_idx }),
        )
        .await;
    assert_eq!(later_st, StatusCode::OK, "{later_body}");
    assert_eq!(
        on.reverted_rows(),
        0,
        "restoring to a checkpoint after selection must not record a revert"
    );
    assert_eq!(on.summary_reverted_count(), 0);

    fs::write(repo.join("README.md"), "after-accept-1\n").expect("modify readme 1");
    let (st, restored) = on
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            json!({ "index": 0 }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored}");
    assert_eq!(
        fs::read_to_string(repo.join("README.md")).expect("readme"),
        "baseline\n"
    );
    assert_eq!(on.reverted_rows(), 1);
    assert_eq!(on.summary_reverted_count(), 1);

    let (st_empty, restored_empty) = on
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            json!({ "index": 0 }),
        )
        .await;
    assert_eq!(st_empty, StatusCode::OK, "{restored_empty}");
    assert_eq!(on.reverted_rows(), 1);
    assert_eq!(on.summary_reverted_count(), 1);

    fs::write(repo.join("README.md"), "after-accept-2\n").expect("modify readme 2");
    let (st_dup, restored_dup) = on
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            json!({ "index": 0 }),
        )
        .await;
    assert_eq!(st_dup, StatusCode::OK, "{restored_dup}");
    assert_eq!(
        fs::read_to_string(repo.join("README.md")).expect("readme 2"),
        "baseline\n"
    );
    assert_eq!(
        on.reverted_rows(),
        1,
        "second restore after two selected cards must not fall back to earlier card"
    );
    assert_eq!(on.summary_reverted_count(), 1);

    let (sum_st, summary) = on
        .request(Method::GET, "/api/decision-metrics/summary", Value::Null)
        .await;
    assert_eq!(sum_st, StatusCode::OK, "{summary}");
    assert_eq!(summary["cardCount"], 2, "{summary}");
    assert_eq!(summary["selectedCount"], 2, "{summary}");
    let keys: std::collections::BTreeSet<&str> = summary
        .as_object()
        .expect("summary object")
        .keys()
        .map(String::as_str)
        .collect();
    assert!(
        keys.contains("cardCount") && !keys.contains("revertedCount"),
        "{summary}"
    );

    let off = ChildServer::start(true).await;
    let (off_sid, off_repo) = run_session_select_and_restore(&off).await;
    let (off_st, off_restored) = off
        .request(
            Method::POST,
            &format!("/api/sessions/{off_sid}/restore"),
            json!({ "index": 0 }),
        )
        .await;
    assert_eq!(off_st, StatusCode::OK, "{off_restored}");
    assert_eq!(
        fs::read_to_string(off_repo.join("README.md")).expect("off readme"),
        "baseline\n"
    );
    assert_eq!(off.metric_rows(), 0);
    assert_eq!(off.reverted_rows(), 0);
    assert_eq!(off.summary_reverted_count(), 0);
    let (off_sum_st, off_sum_body) = off
        .request(Method::GET, "/api/decision-metrics/summary", Value::Null)
        .await;
    assert_eq!(off_sum_st, StatusCode::NOT_FOUND, "{off_sum_body}");
    assert_eq!(
        off_sum_body["error"]["code"], "decision_metrics_disabled",
        "{off_sum_body}"
    );
}
