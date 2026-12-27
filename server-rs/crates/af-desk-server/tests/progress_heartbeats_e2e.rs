#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "progress-heartbeat-test-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);
const SECRET_MARKER: &str = "SYNTHETIC_SECRET_TOKEN_DO_NOT_LEAK";
type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Fixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-progress-e2e-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        fs::create_dir_all(&data_dir).expect("create data dir");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "progress-test".to_string(),
                instance_id: "progress-test".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("start server");
        let cli = root.join("slow-mock-provider.sh");
        write_slow_mock_provider(&cli);
        server.set_test_provider_bin(Some(cli));
        server.set_progress_heartbeat_interval(Some(Duration::from_millis(35)));
        Self {
            server,
            root,
            data_dir,
        }
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let port = self.server.port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("HTTP handshake");
        tokio::spawn(conn);
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(Bytes::from(body.to_string())))
            .expect("request");
        let response = sender.send_request(request).await.expect("HTTP response");
        let status = response.status();
        let body = response
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        let value = serde_json::from_slice(&body).expect("JSON response");
        (status, value)
    }

    async fn ws(&self) -> (TestSocket, i64) {
        let url = self.server.url().replacen("http", "ws", 1);
        let mut req = format!("{url}/ws")
            .into_client_request()
            .expect("WS request");
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {TOKEN}").parse().expect("auth header"),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("WS connect");
        let hello = ws.next().await.expect("hello").expect("WS frame");
        let hello: Value =
            serde_json::from_str(hello.to_text().expect("hello text")).expect("hello JSON");
        assert_eq!(hello["type"], "hello");
        let seq = hello["seq"].as_i64().expect("hello seq");
        (ws, seq)
    }

    fn count_persisted_events(&self, event_type: &str) -> i64 {
        let db = DeskDb::open(&self.data_dir.join("agentflow.db"), None).expect("open db");
        db.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = ?1",
                [event_type],
                |r| r.get(0),
            )?;
            Ok(count)
        })
        .expect("count events")
    }

    async fn finish(self) {
        self.server.shutdown().await;
        fs::remove_dir_all(self.root).expect("cleanup");
    }
}

fn write_slow_mock_provider(path: &Path) {
    fs::write(
        path,
        format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
for arg do prompt=$arg; done
/bin/sleep 0.11
case "$prompt" in
    *"I want a deeper version of this task"*)
        printf '%s\n' '{{"type":"debug","secret":"{SECRET_MARKER}"}}'
        /bin/sleep 0.05
        printf '%s\n' '{{"thread_id":"drill-p1","last_agent_message":"4항목 분석 완료.\n<rewritten_prompt>Deliver the self-contained AgentFlow blueprint.</rewritten_prompt>"}}'
        ;;
    *"Deliver the self-contained AgentFlow blueprint.")
        printf '%s\n' '{{"type":"debug","secret":"{SECRET_MARKER}"}}'
        /bin/sleep 0.05
        printf '%s\n' '{{"thread_id":"drill-p2","last_agent_message":"AgentFlow 블루프린트 완료."}}'
        ;;
    *"single-bot-prompt"*)
        printf '%s\n' '{{"type":"debug","secret":"{SECRET_MARKER}"}}'
        printf '%s\n' '{{"thread_id":"single-bot-thread","last_agent_message":"단일 패스 답변 완료."}}'
        ;;
    *)
        printf '%s\n' '{{"type":"debug","secret":"{SECRET_MARKER}"}}'
        printf '%s\n' '{{"thread_id":"normal-thread","last_agent_message":"일반 턴 응답 완료."}}'
        ;;
esac
"#
        ),
    )
    .expect("write slow mock provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod mock provider");
}

fn assert_no_secret_or_json_leak(label: &str) {
    assert!(
        !label.contains(SECRET_MARKER),
        "secret leaked into label: {label}"
    );
    assert!(!label.contains('{'), "raw JSON leaked into label: {label}");
    assert!(
        !label.contains("thread_id"),
        "raw CLI field leaked into label: {label}"
    );
}

#[tokio::test]
async fn normal_session_turn_emits_ephemeral_turn_progress_with_monotonic_seq() {
    let fixture = Fixture::start().await;
    let (status, session) = fixture
        .request(
            Method::POST,
            "/api/sessions",
            json!({ "provider": "codex" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let session_id = session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (mut ws, mut last_seq) = fixture.ws().await;
    let (status, turn_resp) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({ "text": "Slow normal turn" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{turn_resp}");
    let turn_id = turn_resp["turnId"].as_str().expect("turnId").to_string();

    let (progress_events, progress_seq, completed_seq) = tokio::time::timeout(TIMEOUT, async {
        let mut collected = Vec::new();
        let mut last_progress_seq = None;
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let body: Value = serde_json::from_str(&text).expect("WS JSON");
            for event in body["events"].as_array().into_iter().flatten() {
                let seq = event["seq"].as_i64().expect("event seq");
                assert!(seq >= last_seq, "seq regressed: {seq} < {last_seq}");
                last_seq = seq;

                if event["type"] == "agent.turn.progress" {
                    assert_eq!(event["sessionId"], session_id);
                    last_progress_seq = Some(seq);
                    collected.push(event["payload"].clone());
                } else if event["type"] == "agent.turn.completed"
                    && event["sessionId"] == session_id
                {
                    return (
                        collected,
                        last_progress_seq.expect("at least one progress seq"),
                        seq,
                    );
                }
            }
        }
        panic!("WS closed before agent.turn.completed");
    })
    .await
    .expect("normal turn completed");

    assert!(
        progress_events.len() >= 2,
        "expected start + periodic heartbeat agent.turn.progress events, got {}",
        progress_events.len()
    );
    assert!(
        completed_seq > progress_seq,
        "ephemeral progress seq ({progress_seq}) must not overtake persisted completion seq ({completed_seq})"
    );
    for payload in &progress_events {
        assert_eq!(payload["sessionId"], session_id);
        assert_eq!(payload["turnId"], turn_id);
        assert_eq!(payload["phase"], "running");
        assert_eq!(payload["label"], "응답 생성 중…");
        assert!(payload["heartbeat"].is_boolean());
        assert!(payload["hasOutput"].is_boolean());
        assert_no_secret_or_json_leak(payload["label"].as_str().expect("label"));
    }
    assert!(
        progress_events
            .iter()
            .any(|p| p["heartbeat"] == true && p["hasOutput"] == false),
        "expected alive-only heartbeat while CLI is silent: {progress_events:?}"
    );
    assert_eq!(fixture.count_persisted_events("agent.turn.progress"), 0);

    let trailing = tokio::time::timeout(Duration::from_millis(100), async {
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let body: Value = serde_json::from_str(&text).expect("WS JSON");
            for event in body["events"].as_array().into_iter().flatten() {
                if event["type"] == "agent.turn.progress" && event["payload"]["turnId"] == turn_id {
                    return Some(event.clone());
                }
            }
        }
        None
    })
    .await;
    assert!(
        matches!(trailing, Err(_) | Ok(None)),
        "no trailing agent.turn.progress may arrive after completion: {trailing:?}"
    );

    let (status, next_turn) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({ "text": "Second turn" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{next_turn}");
    let next_id = next_turn["turnId"].as_str().unwrap();
    assert_ne!(next_id, turn_id);
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let frame = ws.next().await.unwrap().unwrap();
            let body: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            for event in body["events"].as_array().into_iter().flatten() {
                if event["type"] == "agent.turn.progress" && event["sessionId"] == session_id {
                    assert_eq!(event["payload"]["turnId"], next_id);
                    return;
                }
            }
        }
    })
    .await
    .expect("second turn progress");

    let (mut catchup_ws, _) = fixture.ws().await;
    catchup_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "fromSeq": progress_seq })
                .to_string()
                .into(),
        ))
        .await
        .expect("send catchup subscribe");
    let replayed_completed = tokio::time::timeout(TIMEOUT, async {
        let frame = catchup_ws
            .next()
            .await
            .expect("catchup frame")
            .expect("ws ok");
        let body: Value = serde_json::from_str(frame.to_text().expect("text")).expect("json");
        body["events"].as_array().into_iter().flatten().any(|ev| {
            ev["type"] == "agent.turn.completed"
                && ev["sessionId"] == session_id
                && ev["payload"]["turnId"] == turn_id
                && ev["seq"] == completed_seq
        })
    })
    .await
    .expect("catchup replay");
    assert!(
        replayed_completed,
        "reconnecting with fromSeq={progress_seq} must still replay agent.turn.completed"
    );

    drop(catchup_ws);
    drop(ws);
    fixture.finish().await;
}

#[tokio::test]
async fn deep_drill_session_handoff_emits_both_turn_and_bot_progress_without_db_bloat() {
    let fixture = Fixture::start().await;
    let (status, created_bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "drill-progress-id",
                "slug": "deep-drill",
                "displayName": "딥 드릴",
                "executionMode": "rewrite_and_execute"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created_bot}");

    let (status, session) = fixture
        .request(
            Method::POST,
            "/api/sessions",
            json!({ "provider": "codex" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let session_id = session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (mut ws, mut last_seq) = fixture.ws().await;
    let (status, turn_resp) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({ "text": "@deep-drill 설계 검토" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{turn_resp}");
    let turn_id = turn_resp["turnId"].as_str().expect("turnId").to_string();

    let (turn_progress, bot_progress) = tokio::time::timeout(TIMEOUT, async {
        let mut turn_ev = Vec::new();
        let mut bot_ev = Vec::new();
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let body: Value = serde_json::from_str(&text).expect("WS JSON");
            for event in body["events"].as_array().into_iter().flatten() {
                let seq = event["seq"].as_i64().expect("event seq");
                assert!(seq >= last_seq, "seq regressed: {seq} < {last_seq}");
                last_seq = seq;

                match event["type"].as_str() {
                    Some("agent.turn.progress") => {
                        assert_eq!(event["sessionId"], session_id);
                        turn_ev.push(event["payload"].clone());
                    }
                    Some("bot.chat.progress") => {
                        bot_ev.push(event["payload"].clone());
                    }
                    Some("agent.turn.completed") if event["sessionId"] == session_id => {
                        return (turn_ev, bot_ev);
                    }
                    _ => {}
                }
            }
        }
        panic!("WS closed before agent.turn.completed");
    })
    .await
    .expect("deep-drill session handoff completed");

    let turn_pass1: Vec<_> = turn_progress
        .iter()
        .filter(|p| p["phase"] == "pass1")
        .collect();
    let turn_pass2: Vec<_> = turn_progress
        .iter()
        .filter(|p| p["phase"] == "pass2")
        .collect();
    assert!(
        turn_pass1.len() >= 2,
        "expected pass1 heartbeats on turn progress"
    );
    assert!(
        turn_pass2.len() >= 2,
        "expected pass2 heartbeats on turn progress"
    );
    for payload in &turn_pass1 {
        assert_eq!(payload["sessionId"], session_id);
        assert_eq!(payload["turnId"], turn_id);
        assert_eq!(
            payload["label"],
            "딥 드릴 · 1단계: 4항목 분석 및 프롬프트 심화 중…"
        );
        assert_no_secret_or_json_leak(payload["label"].as_str().expect("label"));
    }
    for payload in &turn_pass2 {
        assert_eq!(payload["sessionId"], session_id);
        assert_eq!(payload["turnId"], turn_id);
        assert_eq!(
            payload["label"],
            "딥 드릴 · 2단계: 재작성된 프롬프트 자동 실행 중…"
        );
        assert_no_secret_or_json_leak(payload["label"].as_str().expect("label"));
    }

    let bot_pass1: Vec<_> = bot_progress
        .iter()
        .filter(|p| p["phase"] == "pass1")
        .collect();
    let bot_pass2: Vec<_> = bot_progress
        .iter()
        .filter(|p| p["phase"] == "pass2")
        .collect();
    assert!(
        bot_pass1.len() >= 2,
        "expected pass1 heartbeats on bot progress"
    );
    assert!(
        bot_pass2.len() >= 2,
        "expected pass2 heartbeats on bot progress"
    );
    for payload in &bot_pass1 {
        assert_eq!(payload["botId"], "drill-progress-id");
        assert_eq!(payload["conversationId"], "conv-drill-progress-id");
        assert!(payload["messageId"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(
            payload["label"],
            "딥 드릴 · 1단계: 4항목 분석 및 프롬프트 심화 중…"
        );
        assert_no_secret_or_json_leak(payload["label"].as_str().expect("label"));
    }
    for payload in &bot_pass2 {
        assert_eq!(payload["botId"], "drill-progress-id");
        assert_eq!(payload["conversationId"], "conv-drill-progress-id");
        assert!(payload["messageId"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(
            payload["label"],
            "딥 드릴 · 2단계: 재작성된 프롬프트 자동 실행 중…"
        );
        assert_no_secret_or_json_leak(payload["label"].as_str().expect("label"));
    }

    assert_eq!(fixture.count_persisted_events("agent.turn.progress"), 0);
    assert_eq!(fixture.count_persisted_events("bot.chat.progress"), 0);

    drop(ws);
    fixture.finish().await;
}

#[tokio::test]
async fn single_pass_bot_direct_and_session_handoff_emit_single_progress_events() {
    let fixture = Fixture::start().await;
    let (status, created_bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "single-bot-id",
                "slug": "single-bot",
                "displayName": "단일 봇",
                "executionMode": "single_pass"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created_bot}");

    let (mut ws, mut last_seq) = fixture.ws().await;
    let (status, direct_created) = fixture
        .request(
            Method::POST,
            "/api/bots/single-bot/messages",
            json!({ "content": "single-bot-prompt direct" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{direct_created}");
    let direct_msg_id = direct_created["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant messageId")
        .to_string();

    let direct_progress = tokio::time::timeout(TIMEOUT, async {
        let mut collected = Vec::new();
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let body: Value = serde_json::from_str(&text).expect("WS JSON");
            for event in body["events"].as_array().into_iter().flatten() {
                let seq = event["seq"].as_i64().expect("event seq");
                assert!(seq >= last_seq, "seq regressed: {seq} < {last_seq}");
                last_seq = seq;

                if event["type"] == "bot.chat.progress"
                    && event["payload"]["messageId"] == direct_msg_id
                {
                    collected.push(event["payload"].clone());
                } else if event["type"] == "bot.chat.message"
                    && event["payload"]["messageId"] == direct_msg_id
                    && event["payload"]["phase"] == "done"
                {
                    return collected;
                }
            }
        }
        panic!("WS closed before single-pass direct done");
    })
    .await
    .expect("direct single-pass completed");

    assert!(direct_progress.len() >= 2);
    for payload in &direct_progress {
        assert_eq!(payload["botId"], "single-bot-id");
        assert_eq!(payload["conversationId"], "conv-single-bot-id");
        assert_eq!(payload["messageId"], direct_msg_id);
        assert_eq!(payload["phase"], "single");
        assert_eq!(payload["label"], "단일 봇 응답 생성 중…");
        assert_no_secret_or_json_leak(payload["label"].as_str().expect("label"));
    }

    let (status, session) = fixture
        .request(
            Method::POST,
            "/api/sessions",
            json!({ "provider": "codex" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let session_id = session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let (status, turn_resp) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({ "text": "@single-bot single-bot-prompt handoff" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{turn_resp}");
    let turn_id = turn_resp["turnId"].as_str().expect("turnId").to_string();

    let session_progress = tokio::time::timeout(TIMEOUT, async {
        let mut collected = Vec::new();
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let body: Value = serde_json::from_str(&text).expect("WS JSON");
            for event in body["events"].as_array().into_iter().flatten() {
                let seq = event["seq"].as_i64().expect("event seq");
                assert!(seq >= last_seq, "seq regressed: {seq} < {last_seq}");
                last_seq = seq;

                if event["type"] == "agent.turn.progress" && event["payload"]["turnId"] == turn_id {
                    collected.push(event["payload"].clone());
                } else if event["type"] == "agent.turn.completed"
                    && event["sessionId"] == session_id
                {
                    return collected;
                }
            }
        }
        panic!("WS closed before single-pass handoff completed");
    })
    .await
    .expect("single-pass handoff completed");

    assert!(session_progress.len() >= 2);
    for payload in &session_progress {
        assert_eq!(payload["sessionId"], session_id);
        assert_eq!(payload["turnId"], turn_id);
        assert_eq!(payload["phase"], "single");
        assert_eq!(payload["label"], "단일 봇 응답 생성 중…");
        assert_no_secret_or_json_leak(payload["label"].as_str().expect("label"));
    }

    assert_eq!(fixture.count_persisted_events("agent.turn.progress"), 0);
    assert_eq!(fixture.count_persisted_events("bot.chat.progress"), 0);

    drop(ws);
    fixture.finish().await;
}

#[tokio::test]
async fn duplicate_bots_auto_number_and_route_mentions_to_the_numbered_bot() {
    let fixture = Fixture::start().await;

    let (st1, bot1) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "slug": "deep-drill",
                "displayName": "딥 드릴",
                "executionMode": "single_pass"
            }),
        )
        .await;
    assert_eq!(st1, StatusCode::CREATED, "{bot1}");
    assert_eq!(bot1["bot"]["displayName"], "딥 드릴");
    assert_eq!(bot1["bot"]["slug"], "deep-drill");

    let (st2, bot2) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "slug": "deep-drill",
                "displayName": "딥 드릴",
                "executionMode": "single_pass"
            }),
        )
        .await;
    assert_eq!(st2, StatusCode::CREATED, "{bot2}");
    assert_eq!(bot2["bot"]["displayName"], "딥 드릴 2");
    assert_eq!(bot2["bot"]["slug"], "deep-drill-2");
    let bot2_id = bot2["bot"]["botId"].as_str().expect("bot2 id").to_string();

    let (st3, bot3) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "slug": "deep-drill",
                "displayName": "딥 드릴",
                "executionMode": "single_pass"
            }),
        )
        .await;
    assert_eq!(st3, StatusCode::CREATED, "{bot3}");
    assert_eq!(bot3["bot"]["displayName"], "딥 드릴 3");
    assert_eq!(bot3["bot"]["slug"], "deep-drill-3");

    let (st_sess, session) = fixture
        .request(
            Method::POST,
            "/api/sessions",
            json!({ "provider": "codex" }),
        )
        .await;
    assert_eq!(st_sess, StatusCode::CREATED, "{session}");
    let session_id = session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (mut ws, _) = fixture.ws().await;
    let (st_msg, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({ "text": "@딥 드릴 2 single-bot-prompt" }),
        )
        .await;
    assert_eq!(st_msg, StatusCode::OK);

    let matched_bot_id = tokio::time::timeout(TIMEOUT, async {
        let mut seen_bot_id = None;
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let body: Value = serde_json::from_str(&text).expect("WS JSON");
            for event in body["events"].as_array().into_iter().flatten() {
                if event["type"] == "bot.chat.progress" {
                    seen_bot_id = event["payload"]["botId"].as_str().map(str::to_string);
                    assert_eq!(event["payload"]["label"], "딥 드릴 2 응답 생성 중…");
                }
                if event["type"] == "agent.turn.completed" && event["sessionId"] == session_id {
                    return seen_bot_id;
                }
            }
        }
        panic!("WS closed before numbered bot handoff completed");
    })
    .await
    .expect("numbered bot handoff completed");

    assert_eq!(matched_bot_id.as_deref(), Some(bot2_id.as_str()));

    drop(ws);
    fixture.finish().await;
}
