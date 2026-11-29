#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "room-runner-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(8);
type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("room-runner-e2e-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create server lock directory");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(root.join("data")),
                web_dir: None,
                migrations_dir: Some(
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../../../app/apps/server/drizzle"),
                ),
                version: "room-runner-e2e".to_string(),
                instance_id: "room-runner-e2e".to_string(),
                headless_host: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("start server");
        let cli = root.join("fake-room-provider.sh");
        write_fake_room_provider(&cli);
        server.set_test_provider_bin(Some(cli));
        Self { server, root }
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
        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(body.to_string())
        };
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(payload))
            .expect("request");
        let response = sender.send_request(request).await.expect("HTTP response");
        let status = response.status();
        let raw = response
            .into_body()
            .collect()
            .await
            .expect("read response")
            .to_bytes();
        let value = serde_json::from_slice(&raw).expect("JSON response");
        (status, value)
    }

    async fn ws(&self) -> TestSocket {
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
        let hello_json: Value =
            serde_json::from_str(hello.to_text().expect("hello text")).expect("hello JSON");
        assert_eq!(hello_json["type"], "hello");
        ws
    }

    async fn create_two_bots(&self) {
        let (st_a, bot_a) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": "bot-a",
                    "slug": "bot-codex",
                    "displayName": "코덱스 설계봇",
                    "role": "architect",
                    "agentHarness": "codex",
                    "model": "codex-test-model",
                    "instructionsMd": "Propose clear cache architectures."
                }),
            )
            .await;
        assert_eq!(st_a, StatusCode::CREATED, "{bot_a}");

        let (st_b, bot_b) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": "bot-b",
                    "slug": "bot-claude",
                    "displayName": "클로드 리뷰봇",
                    "role": "reviewer",
                    "agentHarness": "claude",
                    "model": "claude-test-model",
                    "instructionsMd": "Critique proposals carefully."
                }),
            )
            .await;
        assert_eq!(st_b, StatusCode::CREATED, "{bot_b}");
    }

    async fn wait_for_room_state(&self, room_id: &str, expected_state: &str) -> Value {
        let mut last = Value::Null;
        let res = tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, room) = self
                    .request(Method::GET, &format!("/api/rooms/{room_id}"), Value::Null)
                    .await;
                assert_eq!(st, StatusCode::OK, "{room}");
                if room["state"].as_str() == Some(expected_state) {
                    return room;
                }
                last = room;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await;
        match res {
            Ok(room) => room,
            Err(_) => panic!(
                "room {room_id} did not reach expected state {expected_state}; last={last}"
            ),
        }
    }

    fn call_count(&self) -> u32 {
        fs::read_to_string(self.root.join("count"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0)
    }

    fn invocation(&self, number: u32, suffix: &str) -> String {
        fs::read_to_string(self.root.join(format!("call-{number}.{suffix}")))
            .expect("CLI invocation log")
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

fn write_fake_room_provider(path: &Path) {
    fs::write(
        path,
        r#"#!/bin/sh
set -eu
root=${0%/*}
count=0
if [ -f "$root/count" ]; then
    read -r count < "$root/count"
fi
count=$((count + 1))
printf '%s\n' "$count" > "$root/count"
printf '%s\n' "$@" > "$root/call-$count.argv"

provider="unknown"
prompt=""
prev=""
for arg in "$@"; do
    if [ "$arg" = "exec" ] && [ "$provider" = "unknown" ]; then
        provider="codex"
    fi
    if [ "$prev" = "-p" ]; then
        prompt="$arg"
    fi
    prev="$arg"
done
if [ "$provider" = "unknown" ]; then
    case "$*" in
        *"--tools"*) provider="claude" ;;
        *"--mode plan"*) provider="agy" ;;
        *) provider="codex" ;;
    esac
fi
if [ "$provider" = "codex" ]; then
    for arg do prompt="$arg"; done
fi
printf '%s' "$provider" > "$root/call-$count.provider"
printf '%s' "$prompt" > "$root/call-$count.prompt"

case "$prompt" in
    *"SLOW_TURN"*)
        printf '%s\n' "$$" > "$root/slow.pid"
        while true; do /bin/sleep 0.05; done
        ;;
    *"FAIL_RAW_JSON"*)
        printf '%s\n' '{"type":"error","error":{"code":"usage_limit_reached","message":"Quota exceeded","internal":"raw-leak-marker"}}'
        exit 1
        ;;
    *"LOOP_PING_PONG"*)
        if [ "$provider" = "codex" ]; then
            printf '%s\n' "{\"thread_id\":\"t-$count\",\"last_agent_message\":\"Codex pass $count <handoff to=\\\"bot-b\\\" brief=\\\"check step $count\\\"/>\"}"
        else
            printf '%s\n' "{\"session_id\":\"s-$count\",\"result\":\"Claude pass $count <handoff to=\\\"bot-a\\\" brief=\\\"recheck step $count\\\"/>\"}"
        fi
        exit 0
        ;;
    *"SECRET_LEAK_CHECK"*)
        printf '%s\n' '{"thread_id":"t-sec","last_agent_message":"Found key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF in sample."}'
        exit 0
        ;;
    *"COORDINATOR_DELEGATE"*)
        if [ "$provider" = "codex" ]; then
            printf '%s\n' "{\"thread_id\":\"t-coord-$count\",\"last_agent_message\":\"Coordinator delegating to reviewer. <handoff to=\\\"bot-b\\\" brief=\\\"Review coordinator brief\\\"/>\"}"
        else
            printf '%s\n' "{\"session_id\":\"s-coord-$count\",\"result\":\"COORDINATOR_DELEGATE_DONE: Reviewer finished delegated task.\"}"
        fi
        exit 0
        ;;
esac

if [ "$provider" = "codex" ]; then
    printf '%s\n' "{\"thread_id\":\"codex-thread-$count\",\"last_agent_message\":\"CODEX_PROPOSAL_V$count: Use bounded LRU cache.\n<handoff_summary>Codex proposed bounded LRU cache</handoff_summary>\"}"
elif [ "$provider" = "claude" ]; then
    case "$prompt" in
        *"CODEX_PROPOSAL_V"*)
            printf '%s\n' "{\"session_id\":\"claude-sess-$count\",\"result\":\"CLAUDE_REVIEW_V$count: Verified Codex proposal and added eviction bounds.\"}"
            ;;
        *)
            printf '%s\n' "{\"session_id\":\"claude-sess-$count\",\"result\":\"CLAUDE_DIRECT_V$count: Direct response from Claude bot.\"}"
            ;;
    esac
else
    printf '%s\n' "{\"conversation_id\":\"agy-conv-$count\",\"result\":\"AGY_REPLY_V$count\"}"
fi
"#,
    )
    .expect("write fake room provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("chmod fake room provider");
}

#[tokio::test]
async fn two_bot_sequential_relay_shared_history_wire_schema_and_ws_events() {
    let fixture = Fixture::start().await;
    fixture.create_two_bots().await;
    let mut ws = fixture.ws().await;

    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-relay-1",
                "name": "Cache Design Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-a", "bot-b"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["roomId"], "room-relay-1");

    let (st, sent) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-relay-1/messages",
            json!({ "content": "Design a local cache layer." }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    assert_eq!(sent["message"]["senderRole"], "user");
    assert!(sent["message"]["senderBotId"].is_null());
    assert_eq!(sent["message"]["content"], "Design a local cache layer.");
    assert!(
        sent["message"]["messageId"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );

    let mut saw_progress = false;
    let mut saw_room_message = 0usize;
    let mut saw_room_updated = false;
    let mut saw_room_completed = false;

    tokio::time::timeout(TIMEOUT, async {
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let data: Value = serde_json::from_str(&text).expect("WS JSON");
            for ev in data["events"].as_array().into_iter().flatten() {
                if ev["payload"]["roomId"].as_str() != Some("room-relay-1") {
                    continue;
                }
                match ev["type"].as_str() {
                    Some("room.progress") => saw_progress = true,
                    Some("room.message") => saw_room_message += 1,
                    Some("room.updated") => saw_room_updated = true,
                    Some("room.completed") => {
                        saw_room_completed = true;
                        return;
                    }
                    _ => {}
                }
            }
        }
    })
    .await
    .expect("WS received room.completed");

    assert!(saw_progress, "expected ephemeral room.progress WS event");
    assert!(saw_room_updated, "expected room.updated WS event");
    assert!(saw_room_completed, "expected room.completed WS event");
    assert!(
        saw_room_message >= 3,
        "expected user + 2 bot room.message events, got {saw_room_message}"
    );

    let final_room = fixture
        .wait_for_room_state("room-relay-1", "COMPLETED")
        .await;
    assert_eq!(fixture.call_count(), 2);
    assert_eq!(fixture.invocation(1, "provider"), "codex");
    assert!(fixture.invocation(1, "argv").contains("codex-test-model"));
    assert_eq!(fixture.invocation(2, "provider"), "claude");
    assert!(fixture.invocation(2, "argv").contains("claude-test-model"));
    assert!(
        fixture
            .invocation(2, "prompt")
            .contains("CODEX_PROPOSAL_V1"),
        "second bot must see first bot output in shared room history"
    );

    let msgs = final_room["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0]["senderRole"], "user");
    assert!(msgs[0]["senderBotId"].is_null());
    assert_eq!(msgs[0]["content"], "Design a local cache layer.");

    assert_eq!(msgs[1]["senderRole"], "assistant");
    assert_eq!(msgs[1]["senderBotId"], "bot-a");
    assert_eq!(msgs[1]["provider"], "codex");
    assert_eq!(msgs[1]["model"], "codex-test-model");
    assert_eq!(msgs[1]["handoffTo"], "bot-b");
    assert_eq!(msgs[1]["inRoomHandoff"], true);
    assert_eq!(
        msgs[1]["handoffSummary"],
        "Codex proposed bounded LRU cache"
    );
    assert!(
        msgs[1]["content"]
            .as_str()
            .is_some_and(|c| c.contains("CODEX_PROPOSAL_V1"))
    );

    assert_eq!(msgs[2]["senderRole"], "assistant");
    assert_eq!(msgs[2]["senderBotId"], "bot-b");
    assert_eq!(msgs[2]["provider"], "claude");
    assert_eq!(msgs[2]["model"], "claude-test-model");
    assert!(msgs[2]["handoffTo"].is_null());
    assert!(
        msgs[2]["content"]
            .as_str()
            .is_some_and(|c| c.contains("CLAUDE_REVIEW_V2"))
    );

    fixture.finish().await;
}

#[tokio::test]
async fn mention_routing_followup_after_completed_and_patch_room() {
    let fixture = Fixture::start().await;
    fixture.create_two_bots().await;

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-collab-2",
                "name": "Collab Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-a", "bot-b"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-collab-2/messages",
            json!({ "content": "@bot-claude Check eviction policy only." }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let after_mention = fixture
        .wait_for_room_state("room-collab-2", "COMPLETED")
        .await;
    assert_eq!(fixture.call_count(), 1);
    assert_eq!(fixture.invocation(1, "provider"), "claude");
    let first_chain_id = after_mention["activeChainId"]
        .as_str()
        .expect("first chain id")
        .to_string();
    let msgs_after_mention = after_mention["messages"].as_array().expect("messages");
    assert_eq!(msgs_after_mention.len(), 2);
    assert_eq!(msgs_after_mention[1]["senderBotId"], "bot-b");
    assert!(
        msgs_after_mention[1]["content"]
            .as_str()
            .is_some_and(|c| c.contains("CLAUDE_DIRECT_V1"))
    );

    let (st, followup_resp) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-collab-2/messages",
            json!({ "content": "Now run a full round two review." }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{followup_resp}");
    assert_ne!(
        followup_resp["activeChainId"].as_str(),
        Some(first_chain_id.as_str())
    );

    let after_followup = fixture
        .wait_for_room_state("room-collab-2", "COMPLETED")
        .await;
    assert_eq!(fixture.call_count(), 3);
    assert_eq!(fixture.invocation(2, "provider"), "codex");
    assert_eq!(fixture.invocation(3, "provider"), "claude");
    assert_eq!(
        after_followup["messages"].as_array().expect("msgs").len(),
        5
    );

    let (st, patched) = fixture
        .request(
            Method::PATCH,
            "/api/rooms/room-collab-2",
            json!({
                "title": "Standup Sync",
                "botIds": ["bot-b", "bot-a"],
                "mode": "standup",
                "maxHops": 4
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    assert_eq!(patched["name"], "Standup Sync");
    assert_eq!(patched["mode"], "standup");
    assert_eq!(patched["maxHops"], 4);
    assert_eq!(patched["members"], json!(["bot-b", "bot-a"]));

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-collab-2/messages",
            json!({ "content": "Share quick standup updates." }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let after_standup = fixture
        .wait_for_room_state("room-collab-2", "COMPLETED")
        .await;
    assert_eq!(fixture.call_count(), 5);
    assert_eq!(fixture.invocation(4, "provider"), "claude");
    assert_eq!(fixture.invocation(5, "provider"), "codex");
    let standup_msgs = after_standup["messages"].as_array().expect("msgs");
    assert_eq!(standup_msgs.len(), 8);
    assert_eq!(standup_msgs[6]["senderBotId"], "bot-b");
    assert_eq!(standup_msgs[7]["senderBotId"], "bot-a");

    fixture.finish().await;
}

#[tokio::test]
async fn stop_cancels_active_slow_cli_cleanly_and_blocks_second_bot() {
    let fixture = Fixture::start().await;
    fixture.create_two_bots().await;

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-stop-3",
                "name": "Cancellable Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-a", "bot-b"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-stop-3/messages",
            json!({ "content": "SLOW_TURN wait indefinitely" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let pid_file = fixture.root.join("slow.pid");
    tokio::time::timeout(TIMEOUT, async {
        while !pid_file.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("slow fake CLI started");

    let (st, stopped) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-stop-3/stop",
            json!({ "reason": "owner_clicked_stop" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["state"], "HALTED_LOOP");
    assert_eq!(stopped["haltReason"], "owner_clicked_stop");

    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        fixture.call_count(),
        1,
        "second bot must not start after stop"
    );
    let (st, after) = fixture
        .request(Method::GET, "/api/rooms/room-stop-3", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after["state"], "HALTED_LOOP");
    assert_eq!(after["haltReason"], "owner_clicked_stop");

    fixture.finish().await;
}

#[tokio::test]
async fn anti_loop_halts_cyclic_handoffs_and_sanitizes_errors_and_secrets() {
    let fixture = Fixture::start().await;
    fixture.create_two_bots().await;

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-loop-4",
                "name": "Anti-Loop Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-a", "bot-b"],
                "maxHops": 6
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-loop-4/messages",
            json!({ "content": "LOOP_PING_PONG keep handing off" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let halted = fixture
        .wait_for_room_state("room-loop-4", "HALTED_LOOP")
        .await;
    assert!(
        halted["haltReason"]
            .as_str()
            .is_some_and(|r| !r.is_empty()),
        "expected non-empty haltReason on anti-loop halt: {halted}"
    );
    assert!(
        fixture.call_count() <= 4,
        "anti-loop must halt bounded chain, calls={}",
        fixture.call_count()
    );

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-safe-5",
                "name": "Safety Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-a"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-safe-5/messages",
            json!({ "content": "FAIL_RAW_JSON trigger error" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let after_fail = fixture.wait_for_room_state("room-safe-5", "IDLE").await;
    let fail_msgs = after_fail["messages"].as_array().expect("messages");
    assert_eq!(fail_msgs.len(), 2);
    assert_eq!(fail_msgs[1]["status"], "failed");
    let fail_content = fail_msgs[1]["content"].as_str().expect("fail content");
    assert!(!fail_content.contains("raw-leak-marker"));
    assert!(!fail_content.contains('{'));

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-secret-6",
                "name": "Secret Redaction Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-a"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-secret-6/messages",
            json!({ "content": "SECRET_LEAK_CHECK inspect key" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let after_secret = fixture
        .wait_for_room_state("room-secret-6", "COMPLETED")
        .await;
    let sec_msgs = after_secret["messages"].as_array().expect("messages");
    let sec_content = sec_msgs
        .last()
        .and_then(|m| m["content"].as_str())
        .expect("secret checked content");
    assert!(!sec_content.contains("sk-ant-api03"));

    fixture.finish().await;
}

#[tokio::test]
async fn starter_prompt_and_coordinator_handoff_execute_end_to_end() {
    let fixture = Fixture::start().await;
    fixture.create_two_bots().await;

    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-starter-7",
                "name": "Starter Prompt Room",
                "mode": "coordinator",
                "coordinatorBotId": "bot-a",
                "memberBotIds": ["bot-a", "bot-b"],
                "starterPrompt": "COORDINATOR_DELEGATE review deployment checklist"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(
        created["starterPrompt"],
        "COORDINATOR_DELEGATE review deployment checklist"
    );

    let done = fixture
        .wait_for_room_state("room-starter-7", "COMPLETED")
        .await;
    assert_eq!(fixture.call_count(), 2);
    assert_eq!(fixture.invocation(1, "provider"), "codex");
    assert_eq!(fixture.invocation(2, "provider"), "claude");
    let msgs = done["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0]["senderRole"], "user");
    assert_eq!(
        msgs[0]["content"],
        "COORDINATOR_DELEGATE review deployment checklist"
    );
    assert_eq!(msgs[1]["senderBotId"], "bot-a");
    assert_eq!(msgs[1]["handoffTo"], "bot-b");
    assert_eq!(msgs[2]["senderBotId"], "bot-b");
    assert!(
        msgs[2]["content"]
            .as_str()
            .is_some_and(|c| c.contains("COORDINATOR_DELEGATE_DONE"))
    );

    fixture.finish().await;
}
