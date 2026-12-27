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

const TOKEN: &str = "dc3-grounding-wiring-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(20);

struct Fx {
    server: RunningServer,
    root: PathBuf,
    repo: PathBuf,
}

impl Fx {
    async fn start(provider_lines: &[String]) -> Self {
        let root = std::env::temp_dir().join(format!("af-dc3-wiring-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let repo = root.join("repo");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(repo.join("src")).expect("repo dir");
        fs::write(repo.join("src/lib.rs"), "fn a() {}\nfn b() {}\n").expect("write lib");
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
                version: "dc3-wiring".to_string(),
                instance_id: "dc3-wiring".to_string(),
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
        let fx = Self { server, root, repo };
        fx.set_provider_lines(provider_lines);
        fx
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

    async fn create_project_bound_bot(&self, bot_id: &str, slug: &str) -> String {
        let (st, project) = self
            .request(
                Method::POST,
                "/api/projects",
                json!({ "name": "Wiring", "path": self.repo }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{project}");
        let project_id = project["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        let (st, bot) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": bot_id,
                    "slug": slug,
                    "displayName": "Wiring Bot",
                    "role": "coding",
                    "agentHarness": "codex",
                    "projectId": project_id
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
        project_id
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.root.join("data-workspaces"));
        let _ = fs::remove_dir_all(&self.root);
    }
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
                    "impact": [{ "text": "real line", "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": 2 }] }],
                    "pros": [{ "text": "ghost file", "evidence": [{ "kind": "file_line", "path": "src/ghost.rs", "line": 1 }] }]
                },
                { "id": "b", "title": "Option B" }
            ]
        }
    })
}

fn codex_reply_lines(text: &str) -> Vec<String> {
    vec![
        json!({ "type": "thread.started", "thread_id": "t-dc3" }).to_string(),
        json!({ "type": "item.completed", "item": { "id": "m1", "type": "agent_message", "text": text } })
            .to_string(),
        json!({ "type": "turn.completed", "usage": { "input_tokens": 1, "output_tokens": 1 } })
            .to_string(),
    ]
}

fn assert_grounded(unverified: &Value, kept: &Value) {
    let list = unverified.as_array().expect("unverified list");
    assert_eq!(list.len(), 1, "{unverified}");
    assert_eq!(list[0]["text"], "ghost file");
    assert_eq!(list[0]["code"], "file_not_found");
    assert_eq!(kept[0]["text"], "real line");
}

#[tokio::test]
async fn t8_bot_genui_http_grounds_against_project_dir_and_canonical_bot_id() {
    let fx = Fx::start(&[]).await;
    fx.create_project_bound_bot("bot-dc3-http", "slug-dc3-http")
        .await;

    let (st, created) = fx
        .request(
            Method::POST,
            "/api/bots/slug-dc3-http/genui",
            decision_block(),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["botId"], "bot-dc3-http");
    assert_grounded(
        &created["content"]["unverified"],
        &created["content"]["options"][0]["impact"],
    );

    let (st, missing) = fx
        .request(
            Method::POST,
            "/api/bots/no-such-bot/genui",
            decision_block(),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing}");
}

#[tokio::test]
async fn t8_session_bot_handoff_turn_grounds_against_session_read_root() {
    let mut rejected = decision_block();
    rejected["content"]["options"][0]["title"] = json!("<script>");
    let reply = format!(
        "고르세요\n```a2ui\n{}\n```\n```a2ui\n{rejected}\n```",
        decision_block()
    );
    let fx = Fx::start(&codex_reply_lines(&reply)).await;
    let project_id = fx
        .create_project_bound_bot("bot-dc3-handoff", "dc3-handoff")
        .await;

    let (st, sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            json!({
                "projectId": project_id,
                "provider": "codex",
                "cwd": fx.repo,
                "input": { "text": "@dc3-handoff 선택지를 만들어 줘" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    let deadline = Instant::now() + WAIT;
    let snap = loop {
        let (st, snap) = fx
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
            break snap;
        }
        assert!(Instant::now() < deadline, "session did not settle: {snap}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    let item = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| &i["item"])
        .find(|i| i["kind"] == "assistant_message")
        .unwrap_or_else(|| panic!("no assistant item: {snap}"));
    let entry = &item["genuiBlocks"][0];
    assert_grounded(
        &entry["block"]["content"]["unverified"],
        &entry["block"]["content"]["options"][0]["impact"],
    );
    assert_eq!(entry["block"]["kind"], "choice_list");
    let surface = &entry["a2ui"];
    assert_eq!(surface["dataModel"]["unverifiedText"], "ghost file");
    let nodes = surface["components"].as_array().expect("choice nodes");
    let node = |id: &str| nodes.iter().find(|n| n["id"] == id).expect("node");
    assert_eq!(node("list")["children"], json!(["a", "b"]));
    assert_eq!(node("cl_a_impact_0")["text"], "영향 범위: real line");
    assert_eq!(node("confirm")["action"]["event"]["name"], "choice.submit");
    let fallback = &item["genuiBlocks"][1];
    assert_eq!(
        fallback["block"]["content"]["options"][0]["title"],
        "<script>"
    );
    assert!(fallback.get("a2ui").is_none());
}

#[tokio::test]
async fn t8_room_mcp_proposal_is_grounded_before_card_is_stored() {
    let fx = Fx::start(&[]).await;
    let project_id = fx
        .create_project_bound_bot("bot-dc3-room", "dc3-room")
        .await;
    let proposal = json!({
        "reason": "고르세요",
        "options": [{
            "optionId": "a",
            "actionKind": "dismiss",
            "label": "Option A",
            "params": { "projectId": project_id },
            "impact": [{ "text": "real line", "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": 2 }] }],
            "pros": [{ "text": "ghost file", "evidence": [{ "kind": "file_line", "path": "src/ghost.rs", "line": 1 }] }]
        }]
    });
    room_proposal_provider::install(&fx.root, &proposal);

    let (st, created) = fx
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-dc3",
                "name": "DC3",
                "mode": "coordinator",
                "coordinatorBotId": "bot-dc3-room",
                "members": ["bot-dc3-room"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st, sent) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-dc3/messages",
            json!({ "content": "선택지를 제안해 줘", "replyTarget": { "mode": "bot", "botId": "bot-dc3-room" } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");

    let deadline = Instant::now() + WAIT;
    let room = loop {
        let (st, room) = fx
            .request(Method::GET, "/api/bots/rooms/room-dc3", Value::Null)
            .await;
        assert_eq!(st, StatusCode::OK, "{room}");
        if room["state"] == "COMPLETED"
            && room["ownerCards"]
                .as_array()
                .is_some_and(|cards| !cards.is_empty())
        {
            break room;
        }
        assert!(Instant::now() < deadline, "room did not complete: {room}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    };
    let card = &room["ownerCards"][0];
    let evidence: Value =
        serde_json::from_str(card["evidenceJson"].as_str().expect("evidenceJson"))
            .expect("evidence json");
    let options: Value = serde_json::from_str(card["optionsJson"].as_str().expect("optionsJson"))
        .expect("options json");
    assert_grounded(&evidence["unverified"], &options[0]["impact"]);
}

fn conversation_block(quote: &str, forged: &str) -> Value {
    json!({
        "kind": "choice_list",
        "title": "Pick",
        "content": {
            "options": [
                {
                    "id": "a",
                    "title": "Option A",
                    "pros": [{ "text": "owner said so", "evidence": [{ "kind": "conversation_ref", "quote": quote }] }],
                    "cons": [{ "text": "forged owner words", "evidence": [{ "kind": "conversation_ref", "quote": forged }] }]
                },
                { "id": "b", "title": "Option B" }
            ]
        }
    })
}

fn assert_conversation_grounded(content: &Value, message_id: &str) {
    let ev = &content["options"][0]["pros"][0]["evidence"][0];
    assert_eq!(ev["kind"], "conversation_ref", "{content}");
    assert_eq!(ev["messageId"], message_id, "{content}");
    assert!(content["options"][0].get("cons").is_none(), "{content}");
    let list = content["unverified"].as_array().expect("unverified list");
    assert_eq!(list.len(), 1, "{content}");
    assert_eq!(list[0]["text"], "forged owner words");
    assert_eq!(list[0]["code"], "quote_not_found");
}

#[tokio::test]
async fn t_ref_wiring_bot_genui_http_resolves_conversation_scope_and_fails_closed_without_it() {
    let fx = Fx::start(&[]).await;
    fx.create_project_bound_bot("bot-ref-http", "slug-ref-http")
        .await;
    let db = af_desk_db::DeskDb::open(
        &fx.root.join("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-ref', 'bot-ref-http', 'Ref', 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at)
             VALUES ('bm-ref-1', 'conv-ref', 'bot-ref-http', 1, 'user', '이번 분기 예산은 월 5만원을 넘으면 안 돼요', 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed conversation");

    for conversation_id in ["conv-ref", "  conv-ref  "] {
        let mut block = conversation_block(
            "월 5만원을 넘으면 안 돼요",
            "월 50만원까지 써도 돼요 라고 했습니다",
        );
        block["conversationId"] = json!(conversation_id);
        let (st, created) = fx
            .request(Method::POST, "/api/bots/slug-ref-http/genui", block)
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        assert_conversation_grounded(&created["content"], "bm-ref-1");
    }

    let only_real = json!({
        "kind": "choice_list",
        "title": "Pick",
        "conversationId": "conv-ref",
        "content": { "options": [{
            "id": "a",
            "title": "Option A",
            "pros": [{ "text": "owner said so", "evidence": [{ "kind": "conversation_ref", "quote": "월 5만원을 넘으면 안 돼요" }] }]
        }] }
    });
    let (st, created) = fx
        .request(Method::POST, "/api/bots/slug-ref-http/genui", only_real)
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(
        created["content"]["options"][0]["pros"][0]["evidence"][0]["messageId"],
        "bm-ref-1"
    );
    assert!(created["content"].get("unverified").is_none(), "{created}");

    let unscoped = conversation_block(
        "월 5만원을 넘으면 안 돼요",
        "월 50만원까지 써도 돼요 라고 했습니다",
    );
    let (st, created) = fx
        .request(Method::POST, "/api/bots/slug-ref-http/genui", unscoped)
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert!(
        created["content"]["options"][0].get("pros").is_none(),
        "{created}"
    );
    assert_eq!(
        created["content"]["unverified"][0]["code"],
        "quote_not_found"
    );
}

#[tokio::test]
async fn t_ref_wiring_session_turn_fills_message_id_from_the_owner_message() {
    let reply = format!(
        "고르세요\n```a2ui\n{}\n```",
        conversation_block(
            "월 5만원을 넘으면 안 돼요",
            "월 50만원까지 써도 돼요 라고 했습니다"
        )
    );
    let fx = Fx::start(&codex_reply_lines(&reply)).await;
    let project_id = fx
        .create_project_bound_bot("bot-ref-sess", "ref-sess")
        .await;
    let (st, sess) = fx
        .request(
            Method::POST,
            "/api/sessions",
            json!({
                "projectId": project_id,
                "provider": "codex",
                "cwd": fx.repo,
                "input": { "text": "@ref-sess 이번 분기 예산은 월 5만원을 넘으면 안 돼요 선택지를 만들어 줘" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();
    let deadline = Instant::now() + WAIT;
    let snap = loop {
        let (st, snap) = fx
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
            break snap;
        }
        assert!(Instant::now() < deadline, "session did not settle: {snap}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    let items = snap["items"].as_array().expect("items");
    let user_id = items
        .iter()
        .map(|i| &i["item"])
        .find(|i| i["kind"] == "user_message")
        .and_then(|i| i["id"].as_str())
        .expect("user item id")
        .to_string();
    let entry = items
        .iter()
        .map(|i| &i["item"])
        .find(|i| i["kind"] == "assistant_message")
        .map(|i| &i["genuiBlocks"][0])
        .unwrap_or_else(|| panic!("no assistant item: {snap}"));
    assert_conversation_grounded(&entry["block"]["content"], &user_id);
}

#[tokio::test]
async fn t_ref_wiring_room_mcp_card_stores_filled_message_id_and_host_moved_forgery() {
    let fx = Fx::start(&[]).await;
    let project_id = fx
        .create_project_bound_bot("bot-ref-room", "ref-room")
        .await;
    let proposal = json!({
        "reason": "고르세요",
        "options": [{
            "optionId": "a",
            "actionKind": "dismiss",
            "label": "Option A",
            "params": { "projectId": project_id },
            "pros": [{ "text": "owner said so", "evidence": [{ "kind": "conversation_ref", "quote": "모바일 먼저 출시합니다" }] }],
            "cons": [{ "text": "forged owner words", "evidence": [{ "kind": "conversation_ref", "quote": "웹은 다음 분기에 출시합니다" }] }]
        }]
    });
    room_proposal_provider::install(&fx.root, &proposal);
    let (st, created) = fx
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-ref",
                "name": "Ref",
                "mode": "coordinator",
                "coordinatorBotId": "bot-ref-room",
                "members": ["bot-ref-room"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st, sent) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-ref/messages",
            json!({ "content": "모바일 먼저 출시합니다 선택지를 제안해 줘", "replyTarget": { "mode": "bot", "botId": "bot-ref-room" } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let message_id = sent["message"]["messageId"]
        .as_str()
        .expect("message id")
        .to_string();
    let deadline = Instant::now() + WAIT;
    let room = loop {
        let (st, room) = fx
            .request(Method::GET, "/api/bots/rooms/room-ref", Value::Null)
            .await;
        assert_eq!(st, StatusCode::OK, "{room}");
        if room["state"] == "COMPLETED"
            && room["ownerCards"]
                .as_array()
                .is_some_and(|cards| !cards.is_empty())
        {
            break room;
        }
        assert!(Instant::now() < deadline, "room did not complete: {room}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    };
    let card = &room["ownerCards"][0];
    let evidence: Value =
        serde_json::from_str(card["evidenceJson"].as_str().expect("evidenceJson"))
            .expect("evidence json");
    let options: Value = serde_json::from_str(card["optionsJson"].as_str().expect("optionsJson"))
        .expect("options json");
    assert_eq!(
        options[0]["pros"][0]["evidence"][0]["messageId"],
        message_id.as_str()
    );
    assert_eq!(evidence["unverified"][0]["code"], "quote_not_found");
}
