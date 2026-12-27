#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::bot_chat_runner::DEEP_DRILL_PASS1_PROMPT;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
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

const TOKEN: &str = "deep-drill-test-token-0123456789abcdef";
const BOT: &str = "/api/bots/deep-drill";
const CHAT: &str = "/api/bots/deep-drill/messages";
const REWRITTEN: &str = "Validate source records exactly.";
const DELIVERABLE: &str = "Verified the source records.";
const TIMEOUT: Duration = Duration::from_secs(5);
type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("deep-drill-{}", uuid::Uuid::new_v4()));
        Self::open(root).await
    }

    async fn open(root: PathBuf) -> Self {
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create server lock directory");
        let server = spawn_server_with_isolated_discovery(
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
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "deep-drill-test".to_string(),
                instance_id: "deep-drill-test".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            root.join("home"),
            root.join("bin"),
            true,
        )
        .await
        .expect("start server");
        let cli = root.join("fake-provider.sh");
        write_fake_provider(&cli);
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
            .expect("read response")
            .to_bytes();
        let value = serde_json::from_slice(&body).expect("JSON response");
        (status, value)
    }

    async fn create_bot(&self) {
        let (status, body) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": "drill-id",
                    "slug": "deep-drill",
                    "displayName": "딥 드릴",
                    "executionMode": "rewrite_and_execute"
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["bot"]["executionMode"], "rewrite_and_execute");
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
        let hello: Value =
            serde_json::from_str(hello.to_text().expect("hello text")).expect("hello JSON");
        assert_eq!(hello["type"], "hello");
        ws
    }

    fn release_rewrite(&self) {
        fs::write(self.root.join("release-pass1"), "").expect("release the fake rewrite");
    }

    fn invocation(&self, number: u32, suffix: &str) -> String {
        fs::read_to_string(self.root.join(format!("call-{number}.{suffix}")))
            .expect("CLI invocation log")
    }

    async fn finish(self) {
        self.server.shutdown().await;
        fs::remove_dir_all(self.root).expect("cleanup");
    }

    async fn session_after_turn(&self, path: &str, turn_count: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (status, detail) = self.request(Method::GET, path, Value::Null).await;
                assert_eq!(status, StatusCode::OK);
                let assistants = detail["items"]
                    .as_array()
                    .expect("session timeline")
                    .iter()
                    .filter(|record| record["item"]["kind"] == "assistant_message")
                    .count();
                if detail["session"]["status"] == "idle" && assistants == turn_count {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("session turn completed")
    }
}

fn write_fake_provider(path: &Path) {
    fs::write(path, r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
root=${0%/*}
count=0
if [ -f "$root/count" ]; then
    read -r count < "$root/count"
fi
count=$((count + 1))
printf '%s\n' "$count" > "$root/count"
printf '%s\n' "$@" > "$root/call-$count.argv"
pwd -P > "$root/call-$count.cwd"
for arg do prompt=$arg; done
printf '%s' "$prompt" > "$root/call-$count.prompt"
case "$*" in
    *--output-format*stream-json*)
        printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"claude memory answer"}]}}'
        printf '%s\n' '{"type":"result","subtype":"success","result":"claude memory answer","session_id":"claude-mem-thread"}'
        exit 0
        ;;
esac
case "$prompt" in
    *"[협업 봇 @딥 드릴 분석 결과]"*)
        printf '%s\n' '{"thread_id":"market-research-thread","last_agent_message":"시장조사 최종 답변: 딥 드릴 분석을 반영한 AI 코딩 툴 시장 조사 결과입니다."}'
        ;;
    *"B2B SaaS 온보딩 시장 조사"*)
        printf '%s\n' '{"thread_id":"drill-auto-pass1","last_agent_message":"4-point onboarding frame.\n<rewritten_prompt>Analyze primary B2B SaaS onboarding benchmarks.</rewritten_prompt>"}'
        ;;
    *"Analyze primary B2B SaaS onboarding benchmarks.")
        printf '%s\n' '{"type":"thread.started","thread_id":"drill-auto-pass2"}'
        printf '%s\n' '{"type":"item.completed","item":{"id":"ws-onb","type":"web_search","query":"B2B SaaS onboarding benchmarks"}}'
        printf '%s\n' '{"type":"item.completed","item":{"id":"am-onb","type":"agent_message","text":"Deep Drill onboarding primary benchmarks."}}'
        ;;
    *"AI 코딩 툴 시장 조사"*)
        printf '%s\n' '{"thread_id":"drill-pass1-thread","last_agent_message":"4-point expert frame.\n<rewritten_prompt>Analyze primary AI coding tool market sources.</rewritten_prompt>"}'
        ;;
    *"Analyze primary AI coding tool market sources.")
        printf '%s\n' '{"type":"thread.started","thread_id":"drill-pass2-thread"}'
        printf '%s\n' '{"type":"item.completed","item":{"id":"ws-ai","type":"web_search","query":"AI coding tools market"}}'
        printf '%s\n' '{"type":"item.completed","item":{"id":"am-ai","type":"agent_message","text":"Deep Drill Pass 2 clean market research findings.</rewritten_prompt>"}}'
        ;;
    *"I want a deeper version of this task"*)
        while [ ! -f "$root/release-pass1" ]; do /bin/sleep 0.02; done
        printf '%s\n' '{"thread_id":"bot-only-thread","last_agent_message":"Professional analysis.\n<rewritten_prompt>Validate source records exactly.</rewritten_prompt>"}'
        ;;
    *"Validate source records exactly.")
        if [ -f "$root/rate-limit" ]; then
            printf '%s\n' '{"type":"error","error":{"code":"usage_limit_reached","message":"Daily quota exhausted","status":429,"internal":"raw-cli-marker"}}'
            exit 1
        fi
        printf '%s\n' '{"thread_id":"bot-only-thread","last_agent_message":"Verified the source records."}'
        ;;
    *"native question one"*)
        printf '%s\n' '{"thread_id":"native-thread","last_agent_message":"native answer one"}'
        ;;
    *"native question two"*)
        printf '%s\n' '{"thread_id":"native-thread","last_agent_message":"native answer two"}'
        ;;
    *"delegate memory check"*)
        printf '%s\n' '{"thread_id":"delegate-thread","last_agent_message":"colleague checked task cleanly"}'
        ;;
    *"[협업 봇 @동료 봇 분석 결과]"*)
        printf '%s\n' '{"thread_id":"host-after-delegate","last_agent_message":"host synthesized with owner memory"}'
        ;;
    *)
        echo 'Unexpected fake provider prompt' >&2
        exit 7
        ;;
esac
"#).expect("write fake provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake provider");
}

async fn read_chat_phases(ws: &mut TestSocket, message_id: &Value, terminal: &str) -> Vec<String> {
    tokio::time::timeout(TIMEOUT, async {
        let mut phases = Vec::new();
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let data: Value = serde_json::from_str(&text).expect("WS event JSON");
            for event in data["events"].as_array().into_iter().flatten() {
                let payload = &event["payload"];
                if event["type"] == "bot.chat.message" && &payload["messageId"] == message_id {
                    assert_eq!(payload["botId"], "drill-id");
                    assert_eq!(payload["conversationId"], "conv-drill-id");
                    let phase = payload["phase"].as_str().expect("assistant phase");
                    if phases.last().is_none_or(|prev| prev != phase) {
                        phases.push(phase.to_string());
                    }
                    if phase == terminal {
                        return phases;
                    }
                }
            }
        }
        panic!("WS closed before terminal chat phase");
    })
    .await
    .expect("WS chat events")
}

#[tokio::test]
async fn bot_configuration_is_persisted_and_validated() {
    let fixture = Fixture::start().await;
    let (status, created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "slug": "deep-drill",
                "instructionsMd": "# Rewrite with primary sources",
                "executionMode": "rewrite_and_execute",
                "agentHarness": "codex",
                "model": "test-model",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, before) = fixture.request(Method::GET, BOT, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(before["bot"]["botId"], created["bot"]["botId"]);
    assert_eq!(before["bot"]["executionMode"], "rewrite_and_execute");
    assert_eq!(before["executionMode"], "rewrite_and_execute");
    assert_eq!(before["instructionsMd"], "# Rewrite with primary sources");
    assert_eq!(
        before["providerPreference"],
        json!({"harness":"codex","model":"test-model","accountId":null})
    );

    let (status, _) = fixture
        .request(
            Method::PATCH,
            BOT,
            json!({
                "instructionsMd": "# Verify with direct observations",
                "executionMode": "single_pass",
                "agentHarness": null,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, after) = fixture.request(Method::GET, BOT, Value::Null).await;
    assert_eq!(after["executionMode"], "single_pass");
    assert_eq!(after["instructionsMd"], "# Verify with direct observations");
    assert_eq!(
        after["providerPreference"],
        json!({"harness":null,"model":"test-model","accountId":null})
    );
    let (_, list) = fixture.request(Method::GET, "/api/bots", Value::Null).await;
    assert_eq!(list["bots"][0]["executionMode"], "single_pass");

    for (method, path) in [(Method::POST, "/api/bots"), (Method::PATCH, BOT)] {
        let (status, error) = fixture
            .request(method, path, json!({"executionMode": "three_pass"}))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    }
    let (status, _) = fixture
        .request(
            Method::PATCH,
            BOT,
            json!({"instructionsMd": "", "model": null}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, cleared) = fixture.request(Method::GET, BOT, Value::Null).await;
    assert!(cleared["instructionsMd"].is_null());
    assert!(cleared["providerPreference"].is_null());
    fixture.finish().await;
}

#[tokio::test]
async fn direct_chat_returns_placeholder_then_runs_two_passes_and_publishes_phases() {
    let fixture = Fixture::start().await;
    fixture.create_bot().await;
    let mut ws = fixture.ws().await;
    let body =
        json!({"clientMessageId": "direct-1", "content": "Audit the original delivery ledger"});
    let (status, created) =
        tokio::time::timeout(TIMEOUT, fixture.request(Method::POST, CHAT, body.clone()))
            .await
            .expect("POST must return while the first fake CLI pass is blocked");
    assert_eq!(status, StatusCode::CREATED);
    let message_id = &created["assistantMessage"]["messageId"];
    assert_eq!(
        created["assistantMessage"]["content"],
        "1단계 심화 프롬프트 재작성 중…"
    );
    let (status, duplicate) = fixture.request(Method::POST, CHAT, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(duplicate["duplicate"], true);
    assert_eq!(duplicate["assistantMessage"]["messageId"], *message_id);

    fixture.release_rewrite();
    assert_eq!(
        read_chat_phases(&mut ws, message_id, "done").await,
        ["pass1", "pass2", "done"]
    );
    let (_, history) = fixture.request(Method::GET, CHAT, Value::Null).await;
    assert_eq!(
        history["messages"].as_array().expect("chat history").len(),
        2
    );
    assert_eq!(history["messages"][1]["messageId"], *message_id);
    let assistant = history["messages"][1]["content"]
        .as_str()
        .expect("assistant text");
    assert!(
        assistant.starts_with("### 1단계 · 심화 분석 및 재작성 프롬프트\nProfessional analysis.")
    );
    assert!(assistant.ends_with("### 2단계 · 자동 실행 결과\nVerified the source records."));

    let pass1 = fixture.invocation(1, "prompt");
    assert!(pass1.contains(DEEP_DRILL_PASS1_PROMPT));
    assert!(pass1.ends_with("Audit the original delivery ledger"));
    let pass2 = fixture.invocation(2, "prompt");
    assert_eq!(
        pass2
            .rsplit_once("[User Message]\n")
            .expect("user message")
            .1,
        REWRITTEN
    );
    for excluded in [
        "Audit the original delivery ledger",
        "Professional analysis.",
        "<rewritten_prompt>",
    ] {
        assert!(!pass2.contains(excluded), "{pass2}");
    }
    assert!(
        !fixture
            .invocation(2, "argv")
            .lines()
            .any(|arg| arg == "resume")
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("count"))
            .expect("invocations")
            .trim(),
        "2"
    );
    drop(ws);
    fixture.finish().await;
}

#[tokio::test]
async fn session_mention_uses_redacted_context_and_preserves_native_resume() {
    let fixture = Fixture::start().await;
    fixture.create_bot().await;
    fixture.release_rewrite();
    let cwd = fixture.root.join("workspace");
    fs::create_dir(&cwd).expect("session cwd");
    let (status, session) = fixture
        .request(
            Method::POST,
            "/api/sessions",
            json!({
                "provider": "codex",
                "cwd": cwd,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let path = format!(
        "/api/sessions/{}",
        session["sessionId"].as_str().expect("session id")
    );

    for (index, text) in [
        r#"native question one with {"token":"synthetic-handoff-secret"}"#,
        "native question two",
        "@deep-drill Check the handoff",
    ]
    .into_iter()
    .enumerate()
    {
        let (status, response) = fixture
            .request(
                Method::POST,
                &format!("{path}/messages"),
                json!({"text": text}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let detail = fixture.session_after_turn(&path, index + 1).await;
        assert_eq!(detail["session"]["resumeToken"], "native-thread");
        if index == 2 {
            let reply = detail["items"]
                .as_array()
                .expect("timeline")
                .iter()
                .find_map(|record| {
                    record["item"]["text"]
                        .as_str()
                        .filter(|text| text.starts_with("**[딥 드릴]**\n\n"))
                })
                .expect("bot result in session timeline");
            assert!(reply.contains(DELIVERABLE));
        }
    }

    for number in [3, 4] {
        let prompt = fixture.invocation(number, "prompt");
        for prior in [
            "native question one",
            "native answer one",
            "native question two",
            "native answer two",
        ] {
            assert!(prompt.contains(prior), "{prior}: {prompt}");
        }
        assert!(!prompt.contains("synthetic-handoff-secret"), "{prompt}");
        assert_eq!(
            fixture.invocation(number, "cwd").trim(),
            cwd.canonicalize().expect("canonical cwd").to_str().unwrap()
        );
        assert!(
            !fixture
                .invocation(number, "argv")
                .lines()
                .any(|arg| arg == "resume" || arg == "native-thread")
        );
    }
    assert!(
        fixture
            .invocation(3, "prompt")
            .ends_with("Check the handoff")
    );
    assert!(fixture.invocation(4, "prompt").ends_with(REWRITTEN));

    let (status, history) = fixture.request(Method::GET, CHAT, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        history["messages"].as_array().expect("bot history").len(),
        2
    );
    assert_eq!(history["messages"][0]["content"], "Check the handoff");
    assert!(
        history["messages"][1]["content"]
            .as_str()
            .expect("bot reply")
            .contains(DELIVERABLE)
    );
    fixture.finish().await;
}

#[tokio::test]
async fn pass_two_rate_limit_preserves_the_rewrite_without_leaking_cli_envelope() {
    let fixture = Fixture::start().await;
    fixture.create_bot().await;
    fixture.release_rewrite();
    fs::write(fixture.root.join("rate-limit"), "").expect("configure fake failure");
    let mut ws = fixture.ws().await;
    let (status, created) = fixture
        .request(Method::POST, CHAT, json!({"content":"Audit the sources"}))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let message_id = &created["assistantMessage"]["messageId"];
    assert_eq!(
        read_chat_phases(&mut ws, message_id, "failed").await,
        ["pass1", "pass2", "failed"]
    );
    let (_, history) = fixture.request(Method::GET, CHAT, Value::Null).await;
    let assistant = history["messages"][1]["content"]
        .as_str()
        .expect("assistant message");
    assert!(assistant.contains("Professional analysis."));
    assert!(assistant.contains(REWRITTEN));
    assert!(assistant.contains("Daily quota exhausted"), "{assistant}");
    assert!(assistant.contains("실행 실패"));
    assert!(!assistant.contains("raw-cli-marker"));
    assert!(!assistant.contains(r#""type":"error""#));
    assert!(!assistant.contains(r#""status":429"#));
    drop(ws);
    fixture.finish().await;
}

#[tokio::test]
async fn emergency_stop_blocks_bot_messages_and_session_mentions() {
    let fixture = Fixture::start().await;
    fixture.create_bot().await;
    let (status, _) = fixture
        .request(Method::POST, "/api/bots/estop", json!({"active":true}))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = fixture
        .request(Method::POST, CHAT, json!({"content":"Stopped task"}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, session) = fixture
        .request(Method::POST, "/api/sessions", json!({"provider":"codex"}))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = session["sessionId"].as_str().expect("session ID");
    let (status, failure) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({"text":"@deep-drill Stopped task"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{failure}");
    assert_eq!(failure["error"]["code"], "estop_active");
    let (status, detail) = fixture
        .request(
            Method::GET,
            &format!("/api/sessions/{session_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["turns"], json!([]));
    assert!(
        !fixture.root.join("count").exists(),
        "the test CLI must not run"
    );
    fixture.finish().await;
}

#[tokio::test]
async fn direct_chat_refuses_an_unsupported_read_only_colleague_before_spawning_or_saving() {
    let fixture = Fixture::start().await;
    fixture.create_bot().await;
    let (status, created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId":"publisher","slug":"publisher","displayName":"Publisher",
                "agentHarness":"agy","writeMode":"workspace_write"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    for _ in 0..2 {
        let (status, response) = fixture
            .request(
                Method::POST,
                "/api/bots/drill-id/messages",
                json!({"content":"@publisher check", "clientMessageId":"blocked"}),
            )
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{response}");
        assert_eq!(response["error"]["capability"], "providers.agy_read_only");
    }
    for id in ["publisher", "drill-id"] {
        let (status, history) = fixture
            .request(
                Method::GET,
                &format!("/api/bots/{id}/messages"),
                Value::Null,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(history["messages"], json!([]));
    }
    assert!(!fixture.root.join("count").exists());
    fixture.finish().await;
}

fn scoped_reply(detail: &str) -> bool {
    detail.contains("1회") && detail.contains("본문만 전달") && detail.contains("이 대화에만 회신")
}

#[tokio::test]
async fn direct_chat_mention_delegates_to_deep_drill_and_injects_clean_pass2_result() {
    let fixture = Fixture::start().await;
    fixture.release_rewrite();

    let (st_dd, dd_bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "drill-id",
                "slug": "deep-drill",
                "displayName": "딥 드릴",
                "executionMode": "rewrite_and_execute",
                "instructionsMd": "I want a deeper version of this task, not a bigger one.\nEmit <rewritten_prompt>...</rewritten_prompt>."
            }),
        )
        .await;
    assert_eq!(st_dd, StatusCode::CREATED, "{dd_bot}");

    let (st_mr, mr_bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "market-research-id",
                "slug": "market-research",
                "displayName": "시장조사 봇",
                "role": "researcher",
                "executionMode": "single_pass",
                "instructionsMd": "Synthesize market research reports concisely."
            }),
        )
        .await;
    assert_eq!(st_mr, StatusCode::CREATED, "{mr_bot}");

    let (status, other) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId":"other-id","slug":"other","displayName":"딥드릴"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{other}");
    let (status, collision) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({"botId":"shadow-id", "slug":"shadow", "displayName":"deep-drill"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{collision}");
    for (source, code) in [
        ("@{drill-id} @other private", "multiple_bot_mentions"),
        ("@other에게 @{drill-id} 부탁", "multiple_bot_mentions"),
        ("@딥드릴에게 private", "ambiguous_bot_mention"),
        ("@deep-drill private", "ambiguous_bot_mention"),
        ("@{unknown-id} private", "invalid_bot_mention"),
    ] {
        let (status, response) = fixture
            .request(
                Method::POST,
                "/api/bots/market-research/messages",
                json!({
                    "content":source,"clientMessageId":"deleg-1"
                }),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
        assert_eq!(response["error"]["code"], code);
        if code == "ambiguous_bot_mention" {
            assert!(
                response["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("@{drill-id}")
            );
        }
    }
    let (status, _) = fixture
        .request(Method::PATCH, "/api/bots/other", json!({"state":"paused"}))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, rejected) = fixture
        .request(
            Method::POST,
            "/api/bots/market-research/messages",
            json!({"content":"@other 확인"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "bot_unavailable");
    let (status, history) = fixture
        .request(
            Method::GET,
            "/api/bots/market-research/messages",
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["messages"], json!([]));
    assert!(!fixture.root.join("count").exists());
    for field in [
        "approvalId",
        "proposedAction",
        "challengeId",
        "authResponse",
    ] {
        let (status, denied) = fixture
            .request(
                Method::POST,
                "/api/bots/market-research/messages",
                json!({"content":"@{drill-id} confirm", (field):"control"}),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{denied}");
        assert_eq!(denied["error"]["code"], "delegation_control_message");
    }
    for field in [
        "originClass",
        "senderBotId",
        "authorBotId",
        "completionId",
        "parentInvocationId",
    ] {
        let (status, denied) = fixture
            .request(
                Method::POST,
                "/api/bots/market-research/messages",
                json!({"content":"@{drill-id} follow-up", (field):"bot"}),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
        assert_eq!(denied["error"]["code"], "delegation_origin");
    }
    let sensitive = format!("@drill-id Bearer {}{}", "sk-ant-", "a".repeat(48));
    let (status, denied) = fixture
        .request(
            Method::POST,
            "/api/bots/market-research/messages",
            json!({"content":sensitive}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(denied["error"]["code"], "secret_detected");
    assert!(!fixture.root.join("count").exists());
    let mut ws = fixture.ws().await;
    let (status, created) = fixture
        .request(
            Method::POST,
            "/api/bots/market-research/messages",
            json!({
                "clientMessageId": "deleg-1",
                "content": "@market-research `@other`\n> @shadow 인용\n@{drill-id}에게 AI 코딩 툴 시장 조사",
                "attachments":[{"name":"host-only.txt","mimeType":"text/plain","dataBase64":"aGVsbG8="}]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let message_id = created["assistantMessage"]["messageId"].clone();

    tokio::time::timeout(TIMEOUT, async {
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let data: Value = serde_json::from_str(&text).expect("WS event JSON");
            for event in data["events"].as_array().into_iter().flatten() {
                let payload = &event["payload"];
                if event["type"] == "bot.chat.message"
                    && payload["messageId"] == message_id
                    && payload["phase"] == "done"
                {
                    return;
                }
            }
        }
        panic!("WS closed before delegated direct chat completed");
    })
    .await
    .expect("delegated direct chat completed");
    drop(ws);
    fixture.server.shutdown().await;
    let fixture = Fixture::open(fixture.root).await;
    let (status, replay) = fixture
        .request(
            Method::POST,
            "/api/bots/market-research/messages",
            json!({
                "clientMessageId":"deleg-1","content":"@deep-drill @other private"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["assistantMessage"]["messageId"], message_id);
    assert_eq!(replay["duplicate"], true);

    assert_eq!(
        fs::read_to_string(fixture.root.join("count"))
            .expect("invocations")
            .trim(),
        "3"
    );

    let pass1_prompt = fixture.invocation(1, "prompt");
    assert!(pass1_prompt.contains("I want a deeper version of this task"));
    assert!(pass1_prompt.ends_with("AI 코딩 툴 시장 조사"));

    let pass2_prompt = fixture.invocation(2, "prompt");
    assert_eq!(
        pass2_prompt
            .rsplit_once("[User Message]\n")
            .expect("pass2 user message")
            .1,
        "Analyze primary AI coding tool market sources."
    );
    assert!(!pass2_prompt.contains("4-point expert frame."));
    assert!(!pass2_prompt.contains("<rewritten_prompt>"));

    let host_prompt = fixture.invocation(3, "prompt");
    let host_args = fixture.invocation(3, "argv");
    assert!(host_prompt.contains("host-only.txt"));
    let host_dir = host_args
        .lines()
        .find(|arg| arg.ends_with("/conv-market-research-id"))
        .expect("host file access");
    for (pass, prompt) in [(1, &pass1_prompt), (2, &pass2_prompt)] {
        let args = fixture.invocation(pass, "argv");
        for private in ["host-only.txt", host_dir, "hello", "aGVsbG8="] {
            assert!(!args.contains(private));
            assert!(!prompt.contains(private));
        }
    }
    assert!(
        host_prompt.contains(
            "[협업 봇 @딥 드릴 분석 결과]\nDeep Drill Pass 2 clean market research findings."
        ),
        "{host_prompt}"
    );
    assert!(!host_prompt.contains("4-point expert frame."));
    assert!(!host_prompt.contains("<rewritten_prompt>"));
    assert!(!host_prompt.contains("</rewritten_prompt>"));

    let (st_hist, history) = fixture
        .request(
            Method::GET,
            "/api/bots/market-research/messages",
            Value::Null,
        )
        .await;
    assert_eq!(st_hist, StatusCode::OK, "{history}");
    let msgs = history["messages"].as_array().expect("market history");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[1]["botId"], "market-research-id");
    assert_eq!(msgs[1]["messageId"], message_id);
    assert_eq!(msgs[1]["role"], "assistant");
    let final_reply = msgs[1]["content"].as_str().expect("final reply");
    assert_eq!(
        final_reply,
        "시장조사 최종 답변: 딥 드릴 분석을 반영한 AI 코딩 툴 시장 조사 결과입니다."
    );
    assert!(!final_reply.contains("<rewritten_prompt>"));
    assert!(!final_reply.contains("</rewritten_prompt>"));
    let tool_events = msgs[1]["toolEvents"].as_array().expect("toolEvents");
    assert!(
        tool_events.iter().any(|ev| ev["kind"] == "bot"
            && ev["name"] == "딥 드릴"
            && ev["detail"].as_str().is_some_and(scoped_reply)),
        "{tool_events:?}"
    );
    assert!(
        tool_events.iter().any(|ev| ev["kind"] == "tool"
            && ev["name"] == "web_search"
            && ev["detail"] == "AI coding tools market"),
        "{tool_events:?}"
    );

    let (st_dd_hist, dd_history) = fixture
        .request(Method::GET, "/api/bots/deep-drill/messages", Value::Null)
        .await;
    assert_eq!(st_dd_hist, StatusCode::OK, "{dd_history}");
    assert_eq!(
        dd_history["messages"]
            .as_array()
            .expect("deep-drill history")
            .len(),
        0
    );

    fixture.finish().await;
}

#[tokio::test]
async fn bot_instructions_mention_does_not_auto_delegate_and_explicit_korean_mention_delegates_with_tool_events()
 {
    let fixture = Fixture::start().await;
    fixture.release_rewrite();

    let (st_dd, dd_bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "drill-id",
                "slug": "deep-drill",
                "displayName": "딥 드릴",
                "executionMode": "rewrite_and_execute",
                "instructionsMd": "I want a deeper version of this task, not a bigger one.\nEmit <rewritten_prompt>...</rewritten_prompt>."
            }),
        )
        .await;
    assert_eq!(st_dd, StatusCode::CREATED, "{dd_bot}");

    let (st_mr, mr_bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "market-auto-id",
                "slug": "market-research-auto",
                "displayName": "시장조사 봇",
                "role": "researcher",
                "executionMode": "single_pass",
                "instructionsMd": "먼저 @딥드릴을 호출해 심화 분석한 뒤 시장 조사를 정리해 줘"
            }),
        )
        .await;
    assert_eq!(st_mr, StatusCode::CREATED, "{mr_bot}");

    let mut ws = fixture.ws().await;
    let (status, created) = fixture
        .request(
            Method::POST,
            "/api/bots/market-research-auto/messages",
            json!({
                "clientMessageId": "auto-deleg-1",
                "content": "B2B SaaS 온보딩 시장 조사"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let message_id = created["assistantMessage"]["messageId"].clone();

    tokio::time::timeout(TIMEOUT, async {
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let data: Value = serde_json::from_str(&text).expect("WS event JSON");
            for event in data["events"].as_array().into_iter().flatten() {
                let payload = &event["payload"];
                if event["type"] == "bot.chat.message"
                    && payload["messageId"] == message_id
                    && payload["phase"] == "done"
                {
                    return;
                }
            }
        }
        panic!("WS closed before instructions-only turn completed");
    })
    .await
    .expect("instructions-only turn completed");

    assert_eq!(
        fs::read_to_string(fixture.root.join("count"))
            .expect("invocations")
            .trim(),
        "1"
    );
    let direct_prompt = fixture.invocation(1, "prompt");
    assert!(
        direct_prompt.contains("B2B SaaS 온보딩 시장 조사"),
        "{direct_prompt}"
    );
    assert!(
        !direct_prompt.contains("[협업 봇 @딥 드릴 분석 결과]"),
        "{direct_prompt}"
    );
    let (st_dd_hist, dd_history) = fixture
        .request(Method::GET, "/api/bots/deep-drill/messages", Value::Null)
        .await;
    assert_eq!(st_dd_hist, StatusCode::OK, "{dd_history}");
    assert_eq!(
        dd_history["messages"]
            .as_array()
            .expect("deep-drill history")
            .len(),
        0
    );

    let (status2, created2) = fixture
        .request(
            Method::POST,
            "/api/bots/market-research-auto/messages",
            json!({
                "conversationId": "conv-explicit-korean-mention",
                "clientMessageId": "auto-deleg-2",
                "content": "@딥드릴을 B2B SaaS 온보딩 시장 조사"
            }),
        )
        .await;
    assert_eq!(status2, StatusCode::CREATED, "{created2}");
    let message_id2 = created2["assistantMessage"]["messageId"].clone();

    tokio::time::timeout(TIMEOUT, async {
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("WS frame") else {
                continue;
            };
            let data: Value = serde_json::from_str(&text).expect("WS event JSON");
            for event in data["events"].as_array().into_iter().flatten() {
                let payload = &event["payload"];
                if event["type"] == "bot.chat.message"
                    && payload["messageId"] == message_id2
                    && payload["phase"] == "done"
                {
                    return;
                }
            }
        }
        panic!("WS closed before explicit Korean mention delegation completed");
    })
    .await
    .expect("explicit Korean mention delegation completed");

    assert_eq!(
        fs::read_to_string(fixture.root.join("count"))
            .expect("invocations")
            .trim(),
        "4"
    );

    let pass1_prompt = fixture.invocation(2, "prompt");
    assert!(
        pass1_prompt.ends_with("B2B SaaS 온보딩 시장 조사"),
        "{pass1_prompt}"
    );

    let pass2_prompt = fixture.invocation(3, "prompt");
    assert_eq!(
        pass2_prompt
            .rsplit_once("[User Message]\n")
            .expect("pass2 user message")
            .1,
        "Analyze primary B2B SaaS onboarding benchmarks."
    );

    let host_prompt = fixture.invocation(4, "prompt");
    assert!(
        host_prompt
            .contains("[협업 봇 @딥 드릴 분석 결과]\nDeep Drill onboarding primary benchmarks."),
        "{host_prompt}"
    );
    assert!(!host_prompt.contains("<rewritten_prompt>"));

    let (st_hist, history) = fixture
        .request(
            Method::GET,
            "/api/bots/market-research-auto/messages?conversationId=conv-explicit-korean-mention",
            Value::Null,
        )
        .await;
    assert_eq!(st_hist, StatusCode::OK, "{history}");
    let msgs = history["messages"].as_array().expect("market history");
    assert_eq!(msgs.len(), 2);
    let final_reply = msgs[1]["content"].as_str().expect("final reply");
    assert!(!final_reply.contains("<rewritten_prompt>"));
    let tool_events = msgs[1]["toolEvents"].as_array().expect("toolEvents");
    assert!(
        tool_events.iter().any(|ev| ev["kind"] == "bot"
            && ev["name"] == "딥 드릴"
            && ev["tool"] == "딥 드릴"
            && ev["status"] == "done"
            && ev["detail"].as_str().is_some_and(scoped_reply)),
        "{tool_events:?}"
    );
    assert!(
        tool_events.iter().any(|ev| ev["kind"] == "tool"
            && ev["name"] == "web_search"
            && ev["detail"] == "B2B SaaS onboarding benchmarks"),
        "{tool_events:?}"
    );

    drop(ws);
    fixture.finish().await;
}

#[tokio::test]
async fn bot_settings_g13_g40_g42_g68_persisted_and_exec_host_enforced() {
    let fixture = Fixture::start().await;

    let (st_acct, acct) = fixture
        .request(
            Method::POST,
            "/api/provider-accounts",
            json!({
                "id": "acc-e2e-claude",
                "providerKind": "claude",
                "label": "E2E Claude",
                "authMode": "subscription_cli"
            }),
        )
        .await;
    assert_eq!(st_acct, StatusCode::CREATED, "{acct}");

    let (st_bad_host, bad_host_err) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "slug": "bad-host-bot",
                "displayName": "Bad Host",
                "execHostId": "nonexistent-host"
            }),
        )
        .await;
    assert_eq!(st_bad_host, StatusCode::BAD_REQUEST, "{bad_host_err}");
    assert_eq!(bad_host_err["error"]["code"], "host_unavailable");

    let (st_create, created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "slug": "g-settings-bot",
                "displayName": "Settings Bot",
                "approvalMode": "auto_review",
                "avatarSeed": "preset:3",
                "execHostId": "local",
                "accountId": "acc-e2e-claude"
            }),
        )
        .await;
    assert_eq!(st_create, StatusCode::CREATED, "{created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();
    assert_eq!(created["bot"]["autonomyLevel"], 1);
    assert_eq!(created["bot"]["approvalMode"], "auto_review");
    assert_eq!(created["bot"]["avatarSeed"], "preset:3");
    assert_eq!(created["bot"]["execHostId"], "local");
    assert_eq!(created["bot"]["providerPreference"]["harness"], "claude");
    assert_eq!(
        created["bot"]["providerPreference"]["accountId"],
        "acc-e2e-claude"
    );

    let (st_patch, patched) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}"),
            json!({
                "approvalMode": "ask_dangerous_only",
                "autonomyLevel": 3,
                "avatarSeed": "img:edited42.png"
            }),
        )
        .await;
    assert_eq!(st_patch, StatusCode::OK, "{patched}");
    assert_eq!(patched["bot"]["autonomyLevel"], 3);
    assert_eq!(patched["bot"]["approvalMode"], "ask_dangerous_only");
    assert_eq!(patched["bot"]["avatarSeed"], "img:edited42.png");

    let (st_detail, detail) = fixture
        .request(Method::GET, &format!("/api/bots/{bot_id}"), Value::Null)
        .await;
    assert_eq!(st_detail, StatusCode::OK, "{detail}");
    assert_eq!(detail["bot"]["approvalMode"], "ask_dangerous_only");
    assert_eq!(detail["bot"]["avatarSeed"], "img:edited42.png");
    assert_eq!(detail["bot"]["execHostId"], "local");
    assert_eq!(detail["providerPreference"]["accountId"], "acc-e2e-claude");

    let (st_host, _) = fixture
        .request(
            Method::POST,
            "/api/bots/hosts",
            json!({
                "hostId": "ssh-e2e",
                "kind": "ssh",
                "label": "SSH E2E",
                "address": "10.9.8.7"
            }),
        )
        .await;
    assert_eq!(st_host, StatusCode::CREATED);

    let (st_move, moved) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}"),
            json!({ "execHostId": "ssh-e2e" }),
        )
        .await;
    assert_eq!(st_move, StatusCode::OK, "{moved}");
    assert_eq!(moved["bot"]["execHostId"], "ssh-e2e");

    let (st_run, run_err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/runs"),
            json!({ "domain": "custom", "prompt": "blocked remote" }),
        )
        .await;
    assert_eq!(st_run, StatusCode::BAD_REQUEST, "{run_err}");
    assert_eq!(run_err["error"]["code"], "host_unavailable");

    let (st_chat, chat_err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            json!({ "content": "blocked remote chat" }),
        )
        .await;
    assert_eq!(st_chat, StatusCode::BAD_REQUEST, "{chat_err}");
    assert_eq!(chat_err["error"]["code"], "host_unavailable");

    fixture.finish().await;
}

#[tokio::test]
async fn structured_memory_dedup_config_preservation_and_delegation_isolation_across_clis() {
    let fixture = Fixture::start().await;
    let project_dir = fixture.root.join("bound-project");
    fs::create_dir_all(project_dir.join(".agent-flow")).expect("project instructions dir");

    let global_doc = "GLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n";
    let global_path = fixture.root.join("data/INSTRUCTIONS.md");
    fs::write(&global_path, global_doc).expect("write global instructions");

    let project_doc = "<!-- agentflow-desk:managed:start -->\nGLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n<!-- agentflow-desk:managed:end -->\n\nPROJECT54\ntimeout: 30s\n";
    let project_path = project_dir.join(".agent-flow/INSTRUCTIONS.md");
    fs::write(&project_path, project_doc).expect("write project instructions");

    let (st_proj, created_proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "name": "Bound Config Project",
                "path": project_dir.to_string_lossy()
            }),
        )
        .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{created_proj}");
    let bound_project_id = created_proj["project"]["id"]
        .as_str()
        .or_else(|| created_proj["id"].as_str())
        .expect("project id")
        .to_string();

    let bot_inst = "<!-- agentflow-desk:managed:start -->\nGLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n<!-- agentflow-desk:managed:end -->\n\nBOT_INST54";
    let (st_host, host_created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "drill-id",
                "slug": "deep-drill",
                "displayName": "딥 드릴",
                "executionMode": "single_pass",
                "agentHarness": "codex",
                "projectId": bound_project_id,
                "instructionsMd": bot_inst
            }),
        )
        .await;
    assert_eq!(st_host, StatusCode::CREATED, "{host_created}");

    let (st_colleague, colleague_created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "colleague-id",
                "slug": "colleague",
                "displayName": "동료 봇",
                "executionMode": "single_pass",
                "agentHarness": "codex"
            }),
        )
        .await;
    assert_eq!(st_colleague, StatusCode::CREATED, "{colleague_created}");

    let json_cfg = "{\n  \"config\": {\n    \"enabled\": true\n  }\n}";
    let fenced_cfg = "```\nstep one\nstep two\nstep one\n```";
    let notes = [
        (
            "colleague-id",
            "colleague-secret",
            "Colleague Private",
            "COLLEAGUE_PRIVATE54",
            None,
            None,
        ),
        (
            "drill-id",
            "global-copy",
            "Global Copy",
            "GLOBAL54\r\n\r\nPayment  \r\ntimeout: 30s\r\nretry: 3\r\n",
            Some("global:instructions"),
            None,
        ),
        (
            "drill-id",
            "mixed-own",
            "Personal Rule",
            "<!-- agentflow-desk:managed:start -->\nGLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n<!-- agentflow-desk:managed:end -->\n\nOWN54",
            None,
            None,
        ),
        (
            "drill-id",
            "own-dup",
            "Personal Rule",
            "<!-- agent-flow:start -->\nOWN54\n<!-- agent-flow:end -->",
            None,
            None,
        ),
        (
            "drill-id",
            "notif",
            "Notification",
            "timeout: 30s",
            None,
            None,
        ),
        ("drill-id", "json-cfg", "Config JSON", json_cfg, None, None),
        (
            "drill-id",
            "fenced-cfg",
            "Fenced Steps",
            fenced_cfg,
            None,
            None,
        ),
        (
            "drill-id",
            "nested-marker",
            "<!-- agent-flow:start -->",
            "<!-- agentflow-desk:managed:<!-- agent-flow:start -->start -->NESTED54<!-- agent-flow:end -->",
            None,
            None,
        ),
        (
            "drill-id",
            "bound-proj-mem",
            "Bound Project Memory",
            "BOUND_MEM54",
            Some("import:proj-doc"),
            Some(bound_project_id.as_str()),
        ),
        (
            "drill-id",
            "bound-proj-mem-dup",
            "Duplicate Source Ref",
            "BOUND_MEM54",
            Some("import:proj-doc"),
            Some(bound_project_id.as_str()),
        ),
        (
            "drill-id",
            "other-proj-mem",
            "Other Project Memory",
            "OTHER_SCOPE54",
            None,
            Some("proj-unbound-other"),
        ),
    ];

    for (bot, id, title, body, source_ref, scope_ref) in notes {
        let path = format!("/api/bots/{bot}/memory");
        let payload = json!({
            "noteId": id,
            "title": title,
            "body": body,
            "sourceRef": source_ref,
            "scopeRef": scope_ref,
        });
        let (st, stored) = fixture.request(Method::POST, &path, payload.clone()).await;
        assert_eq!(st, StatusCode::CREATED, "{id}: {stored}");
        assert_eq!(
            fixture.request(Method::POST, &path, payload).await.0,
            StatusCode::CONFLICT
        );
    }

    let (st_pack, scoped_pack) = fixture
        .request(
            Method::GET,
            &format!("/api/bots/drill-id/memory/pack?scopeRef={bound_project_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(st_pack, StatusCode::OK, "{scoped_pack}");
    let pack_rendered = scoped_pack["renderedText"].as_str().expect("renderedText");
    assert_eq!(pack_rendered.matches("OWN54").count(), 1);
    assert_eq!(pack_rendered.matches("BOUND_MEM54").count(), 1);
    assert!(pack_rendered.contains("title=\"Notification\">timeout: 30s</memory_note>"));
    assert!(pack_rendered.contains(json_cfg));
    assert!(pack_rendered.contains(fenced_cfg));
    assert!(!pack_rendered.contains("OTHER_SCOPE54"));
    assert!(!pack_rendered.contains("COLLEAGUE_PRIVATE54"));
    assert!(!pack_rendered.contains("agentflow-desk:managed:"));
    assert!(!pack_rendered.contains("agent-flow:"));

    let mut ws = fixture.ws().await;

    let (st_codex, codex_turn) = fixture
        .request(
            Method::POST,
            CHAT,
            json!({"content": "native question one", "clientMessageId": "mem-codex-1"}),
        )
        .await;
    assert_eq!(st_codex, StatusCode::CREATED, "{codex_turn}");
    read_chat_phases(
        &mut ws,
        &codex_turn["assistantMessage"]["messageId"],
        "done",
    )
    .await;
    let codex_argv = fixture.invocation(1, "argv");
    assert_eq!(codex_argv.matches("GLOBAL54").count(), 1);
    assert_eq!(codex_argv.matches("PROJECT54").count(), 1);
    assert_eq!(codex_argv.matches("BOT_INST54").count(), 1);
    assert_eq!(codex_argv.matches("OWN54").count(), 1);
    assert_eq!(codex_argv.matches("BOUND_MEM54").count(), 1);
    assert_eq!(codex_argv.matches("NESTED54").count(), 1);
    assert_eq!(codex_argv.matches("Notification").count(), 1);
    assert_eq!(codex_argv.matches("timeout: 30s").count(), 3);
    assert!(codex_argv.contains(json_cfg));
    assert!(codex_argv.contains(fenced_cfg));
    for forbidden in [
        "COLLEAGUE_PRIVATE54",
        "OTHER_SCOPE54",
        "agentflow-desk:managed:",
        "agent-flow:start",
        "agent-flow:end",
    ] {
        assert!(!codex_argv.contains(forbidden), "codex leaked {forbidden}");
    }

    assert_eq!(
        fs::read_to_string(&global_path).expect("read global"),
        global_doc
    );
    assert_eq!(
        fs::read_to_string(&project_path).expect("read project"),
        project_doc
    );

    let (st_patch_claude, patched_claude) = fixture
        .request(Method::PATCH, BOT, json!({"agentHarness": "claude"}))
        .await;
    assert_eq!(st_patch_claude, StatusCode::OK, "{patched_claude}");

    let (st_claude, claude_turn) = fixture
        .request(
            Method::POST,
            CHAT,
            json!({"content": "native question one", "clientMessageId": "mem-claude-1"}),
        )
        .await;
    assert_eq!(st_claude, StatusCode::CREATED, "{claude_turn}");
    read_chat_phases(
        &mut ws,
        &claude_turn["assistantMessage"]["messageId"],
        "done",
    )
    .await;
    let claude_argv = fixture.invocation(2, "argv");
    assert!(claude_argv.contains("--append-system-prompt"));
    assert_eq!(claude_argv.matches("GLOBAL54").count(), 1);
    assert_eq!(claude_argv.matches("PROJECT54").count(), 1);
    assert_eq!(claude_argv.matches("BOT_INST54").count(), 1);
    assert_eq!(claude_argv.matches("OWN54").count(), 1);
    assert_eq!(claude_argv.matches("BOUND_MEM54").count(), 1);
    assert_eq!(claude_argv.matches("NESTED54").count(), 1);
    assert_eq!(claude_argv.matches("Notification").count(), 1);
    assert_eq!(claude_argv.matches("timeout: 30s").count(), 3);
    assert!(claude_argv.contains(json_cfg));
    assert!(claude_argv.contains(fenced_cfg));
    for forbidden in [
        "COLLEAGUE_PRIVATE54",
        "OTHER_SCOPE54",
        "agentflow-desk:managed:",
        "agent-flow:start",
        "agent-flow:end",
    ] {
        assert!(
            !claude_argv.contains(forbidden),
            "claude leaked {forbidden}"
        );
    }

    let (st_patch_codex, _) = fixture
        .request(Method::PATCH, BOT, json!({"agentHarness": "codex"}))
        .await;
    assert_eq!(st_patch_codex, StatusCode::OK);

    let (st_deleg, deleg_turn) = fixture
        .request(
            Method::POST,
            CHAT,
            json!({"content": "@colleague delegate memory check", "clientMessageId": "mem-deleg-1"}),
        )
        .await;
    assert_eq!(st_deleg, StatusCode::CREATED, "{deleg_turn}");
    read_chat_phases(
        &mut ws,
        &deleg_turn["assistantMessage"]["messageId"],
        "done",
    )
    .await;
    let delegated_argv = fixture.invocation(3, "argv");
    assert!(
        delegated_argv.contains("delegate memory check"),
        "{delegated_argv}"
    );
    for forbidden in [
        "OWN54",
        "BOUND_MEM54",
        "COLLEAGUE_PRIVATE54",
        "Notification",
        "<untrusted_memory_pack>",
    ] {
        assert!(
            !delegated_argv.contains(forbidden),
            "delegated turn must not expose personal memory ({forbidden})"
        );
    }
    let host_after_deleg_argv = fixture.invocation(4, "argv");
    assert_eq!(host_after_deleg_argv.matches("OWN54").count(), 1);
    assert!(!host_after_deleg_argv.contains("COLLEAGUE_PRIVATE54"));

    let (st_spoof, spoof_turn) = fixture
        .request(
            Method::POST,
            CHAT,
            json!({
                "content": "native question two",
                "clientMessageId": "mem-spoof-1",
                "originClass": "bot",
                "senderBotId": "colleague-id"
            }),
        )
        .await;
    assert_eq!(st_spoof, StatusCode::CREATED, "{spoof_turn}");
    read_chat_phases(
        &mut ws,
        &spoof_turn["assistantMessage"]["messageId"],
        "done",
    )
    .await;
    let spoof_argv = fixture.invocation(5, "argv");
    assert!(spoof_argv.contains("native question two"), "{spoof_argv}");
    for forbidden in [
        "OWN54",
        "BOUND_MEM54",
        "COLLEAGUE_PRIVATE54",
        "<untrusted_memory_pack>",
    ] {
        assert!(
            !spoof_argv.contains(forbidden),
            "non-owner origin must not expose personal memory ({forbidden})"
        );
    }

    for id in [
        "global-copy",
        "mixed-own",
        "own-dup",
        "notif",
        "json-cfg",
        "fenced-cfg",
        "nested-marker",
        "bound-proj-mem",
        "bound-proj-mem-dup",
        "other-proj-mem",
    ] {
        let path = format!("/api/bots/drill-id/memory/{id}?expectedRev=1");
        assert_eq!(
            fixture.request(Method::DELETE, &path, Value::Null).await.0,
            StatusCode::OK
        );
    }

    drop(ws);
    let root = fixture.root.clone();
    fixture.server.shutdown().await;
    let fixture = Fixture::open(root).await;
    let mut ws = fixture.ws().await;

    let (st_after, after_turn) = fixture
        .request(
            Method::POST,
            CHAT,
            json!({"content": "native question two", "clientMessageId": "mem-after-restart"}),
        )
        .await;
    assert_eq!(st_after, StatusCode::CREATED, "{after_turn}");
    read_chat_phases(
        &mut ws,
        &after_turn["assistantMessage"]["messageId"],
        "done",
    )
    .await;
    let after_argv = fixture.invocation(6, "argv");
    assert_eq!(after_argv.matches("GLOBAL54").count(), 1);
    assert_eq!(after_argv.matches("PROJECT54").count(), 1);
    assert_eq!(after_argv.matches("BOT_INST54").count(), 1);
    for forbidden in [
        "OWN54",
        "BOUND_MEM54",
        "Notification",
        "NESTED54",
        "COLLEAGUE_PRIVATE54",
        "OTHER_SCOPE54",
        "<untrusted_memory_pack>",
    ] {
        assert!(
            !after_argv.contains(forbidden),
            "revoked memory must not survive restart ({forbidden})"
        );
    }
    fixture.finish().await;
}

#[tokio::test]
async fn bot_reply_language_follows_the_app_language() {
    for (language, expected, other) in [
        (
            "ko",
            "Answer in Korean unless the user asks otherwise.",
            "Answer in English unless",
        ),
        (
            "en",
            "Answer in English unless the user asks otherwise.",
            "Answer in Korean unless",
        ),
    ] {
        let fixture = Fixture::start().await;
        fixture.create_bot().await;
        if language == "en" {
            let (status, body) = fixture
                .request(
                    Method::PATCH,
                    "/api/settings",
                    json!({"appearance": {"language": "en"}}),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        let mut ws = fixture.ws().await;
        let (status, created) = fixture
            .request(
                Method::POST,
                CHAT,
                json!({"clientMessageId": "language-1", "content": "Audit the original delivery ledger"}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        fixture.release_rewrite();
        read_chat_phases(&mut ws, &created["assistantMessage"]["messageId"], "done").await;
        for number in [1, 2] {
            let sent = fixture.invocation(number, "argv");
            assert!(sent.contains(expected), "{language} pass{number}: {sent}");
            assert!(!sent.contains(other), "{language} pass{number}: {sent}");
        }
        drop(ws);
        fixture.finish().await;
    }
}
