#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::{DbError, DeskDb, RecordTurnUsageInput, TurnInitiatorKind};
use af_desk_server::bot_chat_runner::turn_order::shared_turn_order_registry;
use af_desk_server::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, prepare_bot_chat_turn_with_registry, run_bot_turn_with_semaphore,
};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::room_runner::{
    RoomReplyTarget, RoomRunRequest, RoomRunnerRuntime, spawn_room_run,
};
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::schedule::dispatch_bot_routine_run;
use af_desk_server::session_runner::{SpawnTurnParams, spawn_session_turn};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

const TEST_TOKEN: &str = "subscription-owner-only-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(12);

struct ChildServerFixture {
    child: Child,
    port: u16,
    root: PathBuf,
    bin_dir: PathBuf,
    data_dir: PathBuf,
}

impl Drop for ChildServerFixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).expect("write executable script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

fn fake_agy_ok_script(log_path: &Path) -> String {
    format!(
        "#!/bin/sh\n\
         set -eu\n\
         printf 'AGY_HOME=%s ARGS=%s\\n' \"${{AGY_HOME:-}}\" \"$*\" >> '{}'\n\
         while IFS= read -r line; do\n\
           id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
           case \"$line\" in\n\
             *'\"method\":\"initialize\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"mcpCapabilities\":{{\"http\":true}},\"sessionCapabilities\":{{\"close\":{{}}}}}}}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/new\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"agy-owner-sess-1\",\"modes\":{{\"availableModes\":[{{\"id\":\"default\"}},{{\"id\":\"plan\"}}]}},\"models\":{{\"currentModelId\":\"gemini-4-neon\"}}}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/set_mode\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"modeId\":\"plan\"}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/set_config_option\"'*)\n\
               case \"$line\" in\n\
                 *'\"configId\":\"mode\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"configOptions\":[{{\"id\":\"mode\",\"currentValue\":\"plan\"}}]}}}}\\n' \"$id\" ;;\n\
                 *) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n\
               esac ;;\n\
             *'\"method\":\"session/set_model\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/prompt\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-owner-sess-1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"agy owner ok\"}}}}}}}}\\n'\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\",\"usage\":{{\"inputTokens\":220,\"outputTokens\":80,\"thoughtTokens\":20,\"cachedReadTokens\":40,\"cachedWriteTokens\":0}}}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/close\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\"\n\
               exit 0 ;;\n\
           esac\n\
         done\n",
        log_path.display()
    )
}

fn fake_agy_quota_error_script(log_path: &Path) -> String {
    format!(
        "#!/bin/sh\n\
         set -eu\n\
         printf '%s\\n' \"${{AGY_HOME:-host-default}}\" >> '{}'\n\
         while IFS= read -r line; do\n\
           id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
           case \"$line\" in\n\
             *'\"method\":\"initialize\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"mcpCapabilities\":{{\"http\":true}},\"sessionCapabilities\":{{\"close\":{{}}}}}}}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/new\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"agy-quota-1\",\"modes\":{{\"availableModes\":[{{\"id\":\"default\"}},{{\"id\":\"plan\"}}]}},\"models\":{{\"currentModelId\":\"gemini-4-neon\"}}}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/set_mode\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"modeId\":\"plan\"}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/set_config_option\"'*)\n\
               case \"$line\" in\n\
                 *'\"configId\":\"mode\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"configOptions\":[{{\"id\":\"mode\",\"currentValue\":\"plan\"}}]}}}}\\n' \"$id\" ;;\n\
                 *) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n\
               esac ;;\n\
             *'\"method\":\"session/set_model\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/prompt\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{{\"code\":-32000,\"message\":\"429 rate limit exceeded: quota exhausted\"}}}}\\n' \"$id\"\n\
               exit 0 ;;\n\
             *'\"method\":\"session/close\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\"\n\
               exit 0 ;;\n\
           esac\n\
         done\n",
        log_path.display()
    )
}

impl ChildServerFixture {
    async fn start(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sub-owner-{tag}-{}", uuid::Uuid::new_v4()));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&home_dir).expect("home dir");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&data_dir).expect("data dir");

        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

        let stderr_file = fs::File::create(root.join("server.stderr")).expect("stderr log");
        let mut child = Command::new(env!("CARGO_BIN_EXE_af-desk-server"))
            .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
            .env("HOME", &home_dir)
            .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
            .env_remove("AFDESK_TEST_PROVIDER_BIN")
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--token-file",
                token_path.to_str().expect("token path"),
                "--lock-home",
                lock_home.to_str().expect("lock path"),
                "--data-dir",
                data_dir.to_str().expect("data path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr_file))
            .spawn()
            .expect("spawn af-desk-server");

        let stdout = child.stdout.take().expect("stdout pipe");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read ready line");
        assert!(n > 0, "af-desk-server exited before ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
        let port = ready["port"].as_u64().expect("ready port") as u16;
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut reader, &mut sink);
        });

        let fixture = Self {
            child,
            port,
            root,
            bin_dir,
            data_dir,
        };
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            if let Ok((StatusCode::OK, _)) = fixture.request(Method::GET, "/api/health", None).await
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for health on port {port}"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        fixture
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .map_err(|e| format!("connect: {e}"))?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|e| format!("handshake: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = body
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TEST_TOKEN}"));
        if !bytes.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(bytes)))
            .map_err(|e| format!("build req: {e}"))?;
        let resp = sender
            .send_request(req)
            .await
            .map_err(|e| format!("send req: {e}"))?;
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| format!("read body: {e}"))?
            .to_bytes();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        Ok((status, parsed))
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.request(method, path, body).await.expect("api request")
    }

    async fn wait_bot_messages_terminal(&self, bot_id: &str, expected_substr: &str) -> Value {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        let path = format!("/api/bots/{bot_id}/messages");
        loop {
            let (st, body) = self.api(Method::GET, &path, None).await;
            if st == StatusCode::OK
                && let Some(msgs) = body["messages"].as_array()
                && let Some(last) = msgs.last()
                && last["role"] == "assistant"
                && matches!(last["phase"].as_str(), Some("done" | "failed"))
                && last["content"]
                    .as_str()
                    .is_some_and(|c| c.contains(expected_substr))
            {
                return body;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for bot {bot_id} message containing '{expected_substr}': {body}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn wait_session_idle(&self, session_id: &str) -> Value {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        let path = format!("/api/sessions/{session_id}/snapshot");
        loop {
            let (st, body) = self.api(Method::GET, &path, None).await;
            if st == StatusCode::OK && body["session"]["status"].as_str() == Some("idle") {
                return body;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for session {session_id} idle: {body}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
}

#[tokio::test]
async fn non_owner_channel_and_external_events_rejected_and_usage_ledger_records_initiator_kind() {
    let fx = ChildServerFixture::start("http-enforce").await;
    let agy_log = fx.root.join("agy-invocations.log");
    let codex_log = fx.root.join("codex-invocations.log");

    write_executable(&fx.bin_dir.join("agy"), &fake_agy_ok_script(&agy_log));
    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             printf 'CALLED\\n' >> '{}'\n\
             printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"codex-api-1\"}}'\n\
             printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"api key bot ok\"}}}}'\n\
             printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":100,\"cached_input_tokens\":0,\"output_tokens\":40,\"reasoning_output_tokens\":0}}}}'\n",
            codex_log.display()
        ),
    );
    fs::write(
        fx.data_dir.join("secrets.json"),
        serde_json::to_string(&json!({ "openai_api_key": "sk-test-api-key-only" }))
            .expect("encode secrets"),
    )
    .expect("write secrets");

    for acc in [
        json!({
            "id": "acc-agy-owner",
            "providerKind": "agy",
            "label": "AGY Owner",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-owner"
        }),
        json!({
            "id": "acc-codex-api",
            "providerKind": "codex",
            "label": "Codex API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:openai_api_key"
        }),
    ] {
        let (st, body) = fx
            .api(Method::POST, "/api/provider-accounts", Some(acc))
            .await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
    }

    let (st, bot_agy) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-sub",
                "slug": "bot-agy-sub",
                "displayName": "AGY 구독 봇",
                "agentHarness": "agy",
                "model": "gemini-4-neon",
                "accountId": "acc-agy-owner",
                "subagentConfig": { "mode": "off", "failoverOnLimit": false }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_agy}");

    let (st, bot_api) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-codex-api",
                "slug": "bot-codex-api",
                "displayName": "API 키 봇",
                "agentHarness": "codex",
                "model": "gpt-6.2",
                "accountId": "acc-codex-api",
                "subagentConfig": { "mode": "off", "failoverOnLimit": false }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_api}");

    let (st, room) = fx
        .api(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-agy-sub",
                "title": "AGY 방",
                "members": ["bot-agy-sub"],
                "autoRun": false
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");

    for (label, payload) in [
        (
            "non-owner channel message",
            json!({
                "content": "다른 사람이 보낸 슬랙 메시지",
                "channel": "slack",
                "senderIsOwner": false
            }),
        ),
        (
            "channel message without verified owner flag",
            json!({
                "content": "소유자 확인 없는 채널 메시지",
                "channel": "telegram"
            }),
        ),
        (
            "guest originClass message",
            json!({
                "content": "게스트 메시지",
                "originClass": "guest"
            }),
        ),
        (
            "unapproved external event",
            json!({
                "content": "승인 없는 외부 웹훅 이벤트",
                "originClass": "external",
                "externalEvent": true,
                "tainted": true
            }),
        ),
        (
            "unrecognized originClass third_party fails closed",
            json!({
                "content": "알 수 없는 originClass",
                "originClass": "third_party"
            }),
        ),
        (
            "originClass channel fails closed",
            json!({
                "content": "채널 originClass",
                "originClass": "channel"
            }),
        ),
        (
            "originClass automation fails closed",
            json!({
                "content": "자동화 originClass",
                "originClass": "automation"
            }),
        ),
        (
            "originClass bot fails closed",
            json!({
                "content": "봇 originClass",
                "originClass": "bot"
            }),
        ),
    ] {
        let (st, err_body) = fx
            .api(
                Method::POST,
                "/api/bots/bot-agy-sub/messages",
                Some(payload),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{label}: {err_body}");
        assert_eq!(
            err_body["error"]["code"], "subscription_owner_only_required",
            "{label}: {err_body}"
        );
    }

    let (st, sess_err) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "agy",
                "accountId": "acc-agy-owner",
                "model": "gemini-4-neon",
                "startedBy": { "kind": "webhook" },
                "cwd": fx.root.display().to_string(),
                "input": { "text": "외부 웹훅으로 agy 세션 시작 시도" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{sess_err}");
    assert_eq!(
        sess_err["error"]["code"],
        "subscription_owner_only_required"
    );

    for origin in ["guest", "external"] {
        let (st, room_err) = fx
            .api(
                Method::POST,
                "/api/rooms/room-agy-sub/messages",
                Some(json!({
                    "content": "비소유자 룸 트리거",
                    "originClass": origin
                })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "room {origin}: {room_err}");
        assert_eq!(
            room_err["error"]["code"],
            "subscription_owner_only_required"
        );
    }

    let (st, auto_room_err) = fx
        .api(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-agy-autorun-deny",
                "title": "AGY 자동실행 차단 방",
                "members": ["bot-agy-sub"],
                "autoRun": true,
                "starterPrompt": "비소유자 자동실행 시도",
                "originClass": "guest"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{auto_room_err}");
    assert_eq!(
        auto_room_err["error"]["code"],
        "subscription_owner_only_required"
    );

    let (st, adv_err) = fx
        .api(
            Method::POST,
            "/api/rooms/room-agy-sub/advance",
            Some(json!({
                "originClass": "external"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{adv_err}");
    assert_eq!(adv_err["error"]["code"], "subscription_owner_only_required");

    let (st, rt_created) = fx
        .api(
            Method::POST,
            "/api/bots/bot-agy-sub/routines",
            Some(json!({
                "routineId": "rt-owner-guard",
                "title": "AGY Routine Guard",
                "scheduleMode": "interval",
                "intervalMinutes": 60,
                "promptMd": "정기 점검"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{rt_created}");
    for (label, payload) in [
        (
            "routine run channel non-owner",
            json!({
                "prompt": "비소유자 루틴 우회 프롬프트",
                "channel": "slack",
                "senderIsOwner": false
            }),
        ),
        (
            "routine run external event",
            json!({
                "prompt": "외부 웹훅 루틴 우회",
                "originClass": "external",
                "externalEvent": true
            }),
        ),
    ] {
        let (st, rt_err) = fx
            .api(
                Method::POST,
                "/api/bots/bot-agy-sub/routines/rt-owner-guard/run",
                Some(payload),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{label}: {rt_err}");
        assert_eq!(
            rt_err["error"]["code"], "subscription_owner_only_required",
            "{label}: {rt_err}"
        );
    }

    let (st, api_sess) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "accountId": "acc-codex-api",
                "model": "gpt-6.2",
                "cwd": fx.root.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{api_sess}");
    let api_sid = api_sess["sessionId"]
        .as_str()
        .expect("api sessionId")
        .to_string();

    let (st, mention_err) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{api_sid}/messages"),
            Some(json!({
                "text": "@bot-agy-sub 비소유자 채널 멘션 우회 시도",
                "channel": "slack",
                "senderIsOwner": false
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mention_err}");
    assert_eq!(
        mention_err["error"]["code"],
        "subscription_owner_only_required"
    );

    assert!(
        !agy_log.exists(),
        "agy binary must never be launched for non-owner channel or unapproved external requests"
    );

    let (st, api_sess_msg) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{api_sid}/messages"),
            Some(json!({
                "text": "API 키 세션 비소유자 채널 요청 허용",
                "channel": "slack",
                "senderIsOwner": false
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{api_sess_msg}");
    let api_sess_snap = fx.wait_session_idle(&api_sid).await;
    assert_eq!(
        api_sess_snap["turns"][0]["status"], "completed",
        "{api_sess_snap}"
    );

    let (st, api_msg) = fx
        .api(
            Method::POST,
            "/api/bots/bot-codex-api/messages",
            Some(json!({
                "content": "API 키 봇은 외부 채널 발신자 허용",
                "channel": "slack",
                "senderIsOwner": false
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{api_msg}");
    fx.wait_bot_messages_terminal("bot-codex-api", "api key bot ok")
        .await;
    assert!(codex_log.exists(), "api_key bot must execute normally");

    let (st, owner_bot_msg) = fx
        .api(
            Method::POST,
            "/api/bots/bot-agy-sub/messages",
            Some(json!({ "content": "소유자 직접 봇 요청" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_bot_msg}");
    fx.wait_bot_messages_terminal("bot-agy-sub", "agy owner ok")
        .await;

    let (st, owner_sess) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "agy",
                "accountId": "acc-agy-owner",
                "model": "gemini-4-neon",
                "cwd": fx.root.display().to_string(),
                "input": { "text": "소유자 세션 요청" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_sess}");
    let agy_sid = owner_sess["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let sess_snap = fx.wait_session_idle(&agy_sid).await;
    assert_eq!(sess_snap["turns"][0]["status"], "completed", "{sess_snap}");
    assert!(agy_log.exists(), "owner-initiated agy turns must execute");

    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    let agy_rows: Vec<(String, String)> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT session_id, initiator_kind FROM usage_ledger WHERE provider = 'agy' ORDER BY rowid ASC",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("query agy usage_ledger rows");
    assert!(
        agy_rows.len() >= 2,
        "expected at least 2 agy usage rows (bot + session), got: {agy_rows:?}"
    );
    assert!(
        agy_rows.iter().all(|(_, kind)| kind == "owner"),
        "all owner agy turns must record initiator_kind='owner': {agy_rows:?}"
    );
    assert_eq!(
        db.count_non_owner_subscription_usage_rows("agy")
            .expect("count non-owner agy rows"),
        0
    );

    let codex_api_initiators: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT initiator_kind FROM usage_ledger WHERE provider = 'codex'")?;
            let rows = stmt
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("query codex api usage rows");
    assert_eq!(
        codex_api_initiators,
        vec![
            "channel_non_owner".to_string(),
            "channel_non_owner".to_string()
        ],
        "api_key non-owner session and bot turns must record initiator_kind='channel_non_owner'"
    );
    assert_eq!(
        db.count_non_owner_subscription_usage_rows("codex")
            .expect("count non-owner codex subscription rows"),
        0,
        "api_key rows must not count as non-owner subscription rows"
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE provider_accounts SET archived_at = 1796491999000 WHERE id = 'acc-codex-api'",
            [],
        )?;
        Ok(())
    })
    .expect("archive api_key account");
    assert_eq!(
        db.count_non_owner_subscription_usage_rows("codex")
            .expect("count non-owner codex subscription rows after archiving api_key"),
        0,
        "archiving an api_key account must not reclassify historical non-owner usage rows"
    );
}

#[tokio::test]
async fn runtime_guards_reject_non_owner_bot_session_and_room_turns_before_spawning_agy() {
    let root = std::env::temp_dir().join(format!("sub-owner-rt-{}", uuid::Uuid::new_v4()));
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let agy_marker = root.join("agy-must-not-spawn");
    let fake_agy = root.join("fake-agy");
    write_executable(
        &fake_agy,
        &format!("#!/bin/sh\ntouch '{}'\nexit 0\n", agy_marker.display()),
    );

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    let state = Arc::new(Batch3State::default());
    *state.test_provider_bin.lock().expect("lock") = Some(fake_agy);
    let realtime = Arc::new(Batch4State::default());

    db.create_provider_account(&json!({
        "id": "acc-agy-rt",
        "providerKind": "agy",
        "label": "AGY Runtime",
        "authMode": "subscription_cli",
        "profileIsolation": "isolated_dir",
        "profileDir": "profiles/agy-rt"
    }))
    .expect("create agy account");

    db.create_bot(&json!({
        "botId": "bot-agy-rt",
        "slug": "bot-agy-rt",
        "displayName": "AGY Runtime Bot",
        "agentHarness": "agy",
        "model": "gemini-4-neon",
        "accountId": "acc-agy-rt",
        "subagentConfig": { "mode": "off", "failoverOnLimit": false }
    }))
    .expect("create agy bot");

    let bot_runtime = BotChatRuntime {
        db: Arc::clone(&db),
        state: Arc::clone(&state),
        realtime: Arc::clone(&realtime),
        data_dir: data_dir.clone(),
    };
    let sem = Arc::new(Semaphore::new(2));

    for (label, body) in [
        (
            "direct channel non-owner",
            json!({
                "content": "외부 채널 메시지",
                "channel": "slack",
                "senderIsOwner": false
            }),
        ),
        (
            "direct unapproved external event",
            json!({
                "content": "외부 이벤트",
                "originClass": "external",
                "externalEvent": true
            }),
        ),
    ] {
        let (_, turn_opt) = prepare_bot_chat_turn_with_registry(
            &db,
            "bot-agy-rt",
            &body,
            BotChatOrigin::Direct,
            shared_turn_order_registry(),
        )
        .expect("prepare bot turn");
        let turn = turn_opt.expect("bot turn");
        let err = run_bot_turn_with_semaphore(&bot_runtime, &turn, None, Arc::clone(&sem))
            .await
            .expect_err("non-owner bot turn must be rejected at runtime");
        assert_eq!(
            err.0, "subscription_owner_only_required",
            "{label}: {err:?}"
        );
    }

    let (ext_sess, _) = db
        .create_session(&json!({
            "provider": "agy",
            "accountId": "acc-agy-rt",
            "model": "gemini-4-neon",
            "startedBy": { "kind": "external" },
            "cwd": root.display().to_string()
        }))
        .expect("create external session");
    let turn_val = db
        .append_session_turn_message(&ext_sess.id, "messages", &json!({ "text": "run external" }))
        .expect("append turn");
    let thread_id = turn_val["threadId"].as_str().expect("tid").to_string();
    let turn_id = turn_val["turnId"].as_str().expect("trid").to_string();
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&db),
        state: Arc::clone(&state),
        realtime: Arc::clone(&realtime),
        data_dir: data_dir.clone(),
        session: ext_sess.clone(),
        thread_id,
        turn_id: turn_id.clone(),
        prompt: "run external".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        initiator: None,
    });

    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let loaded = db.get_session(&ext_sess.id).expect("load session");
        if loaded.status == "idle" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for external session turn failure"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let items = db.list_items(&ext_sess.id).expect("session items");
    assert!(
        items.iter().any(|rec| {
            rec.item.get("errorCode").and_then(Value::as_str)
                == Some("subscription_owner_only_required")
                || rec.item.get("code").and_then(Value::as_str)
                    == Some("subscription_owner_only_required")
                || rec
                    .item
                    .get("error")
                    .and_then(|e| e.get("code"))
                    .and_then(Value::as_str)
                    == Some("subscription_owner_only_required")
        }),
        "expected subscription_owner_only_required error item in session items: {items:?}"
    );

    db.create_or_upsert_p4_room(&json!({
        "roomId": "room-agy-rt",
        "title": "AGY RT Room",
        "members": ["bot-agy-rt"]
    }))
    .expect("create room");
    let sent = db
        .send_p4_room_message("room-agy-rt", &json!({ "content": "trigger" }))
        .expect("send room msg");
    spawn_room_run(
        RoomRunnerRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: data_dir.clone(),
        },
        RoomRunRequest {
            room_id: "room-agy-rt".to_string(),
            chain_id: sent["activeChainId"].as_str().map(ToString::to_string),
            trigger_message_id: sent["message"]["messageId"]
                .as_str()
                .map(ToString::to_string),
            trigger_content: "trigger".to_string(),
            explicit_target_bot_id: Some("bot-agy-rt".to_string()),
            reply_target: RoomReplyTarget::Bot("bot-agy-rt".to_string()),
            deep_drill: false,
            attachments: Vec::new(),
            initiator: TurnInitiatorKind::ChannelNonOwner,
        },
    );
    let room_deadline = tokio::time::Instant::now() + TIMEOUT;
    let room_snap = loop {
        let snap = db
            .load_p4_room_execution_snapshot("room-agy-rt")
            .expect("room snap");
        if snap.messages.len() >= 2 {
            break snap;
        }
        assert!(
            tokio::time::Instant::now() < room_deadline,
            "timed out waiting for room runtime rejection: {snap:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let rejected_room_msg = room_snap.messages.last().expect("room rejection msg");
    assert_eq!(
        rejected_room_msg["status"].as_str(),
        Some("failed"),
        "room rejection must commit failed status: {rejected_room_msg:?}"
    );
    assert!(
        rejected_room_msg["content"].as_str().is_some_and(|c| {
            c.contains("구독 로그인 프로바이더는 소유자가 시작한 요청에서만 실행할 수 있습니다.")
        }),
        "room rejection must surface subscription_owner_only_required message: {rejected_room_msg:?}"
    );

    db.create_bot_routine(
        "bot-agy-rt",
        &json!({
            "routineId": "rt-agy-rt-guard",
            "title": "AGY RT Routine Guard",
            "scheduleMode": "interval",
            "intervalMinutes": 60,
            "promptMd": "점검"
        }),
    )
    .expect("create runtime routine");
    let routine_err = dispatch_bot_routine_run(
        BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: data_dir.clone(),
        },
        "bot-agy-rt".to_string(),
        "rt-agy-rt-guard".to_string(),
        Some("외부 이벤트 루틴 강제 실행".to_string()),
        TurnInitiatorKind::ExternalEvent,
    )
    .await
    .expect_err("non-owner routine dispatch must fail closed");
    assert!(
        matches!(
            routine_err,
            DbError::Forbidden {
                code: "subscription_owner_only_required",
                ..
            }
        ),
        "expected subscription_owner_only_required for routine dispatch, got: {routine_err:?}"
    );

    let (owner_api_sess, _) = db
        .create_session(&json!({
            "provider": "codex",
            "startedBy": { "kind": "user" },
            "cwd": root.display().to_string()
        }))
        .expect("create owner session for @bot handoff test");
    for (label, turn_body, explicit_init) in [
        (
            "persisted queued non-owner @bot handoff",
            json!({
                "text": "@bot-agy-rt 큐 복구 비소유자 멘션",
                "initiatorKind": "channel_non_owner"
            }),
            None,
        ),
        (
            "explicit external @bot handoff",
            json!({
                "text": "@bot-agy-rt 외부 이벤트 멘션"
            }),
            Some(TurnInitiatorKind::ExternalEvent),
        ),
    ] {
        let handoff_turn = db
            .append_session_turn_message(&owner_api_sess.id, "messages", &turn_body)
            .expect("append @bot handoff turn");
        let h_tid = handoff_turn["threadId"].as_str().expect("tid").to_string();
        let h_trid = handoff_turn["turnId"].as_str().expect("trid").to_string();
        let h_prompt = turn_body["text"].as_str().expect("text").to_string();
        spawn_session_turn(SpawnTurnParams {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: data_dir.clone(),
            session: owner_api_sess.clone(),
            thread_id: h_tid,
            turn_id: h_trid.clone(),
            prompt: h_prompt,
            attachments: Vec::new(),
            is_queued_recovery: false,
            initiator: explicit_init,
        });
        let handoff_deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let loaded = db.get_session(&owner_api_sess.id).expect("load session");
            if loaded.status == "idle" {
                break;
            }
            assert!(
                tokio::time::Instant::now() < handoff_deadline,
                "{label}: timed out waiting for @bot handoff rejection"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let handoff_items = db.list_items(&owner_api_sess.id).expect("handoff items");
        assert!(
            handoff_items.iter().any(|rec| {
                rec.turn_id == h_trid
                    && (rec.item.get("errorCode").and_then(Value::as_str)
                        == Some("subscription_owner_only_required")
                        || rec.item.get("code").and_then(Value::as_str)
                            == Some("subscription_owner_only_required")
                        || rec
                            .item
                            .get("error")
                            .and_then(|e| e.get("code"))
                            .and_then(Value::as_str)
                            == Some("subscription_owner_only_required"))
            }),
            "{label}: expected subscription_owner_only_required error for turn {h_trid}: {handoff_items:?}"
        );
    }

    assert!(
        !agy_marker.exists(),
        "agy binary must never be launched by any non-owner runtime path"
    );
    assert_eq!(
        db.count_non_owner_subscription_usage_rows("agy")
            .expect("count non-owner agy rows"),
        0
    );

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-agy-rt".to_string(),
        turn_id: "synth-sub-1".to_string(),
        thread_id: "bot:bot-agy-rt".to_string(),
        provider: "agy".to_string(),
        account_id: Some("acc-agy-rt".to_string()),
        model: "gemini-4-neon".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 10,
        output_tokens: 5,
        initiator_kind: Some("channel_non_owner".to_string()),
        ..Default::default()
    })
    .expect("record synthetic subscription non-owner row");
    assert_eq!(
        db.count_non_owner_subscription_usage_rows("agy")
            .expect("positive count for explicit subscription account"),
        1
    );
    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-agy-rt".to_string(),
        turn_id: "synth-default-2".to_string(),
        thread_id: "bot:bot-agy-rt".to_string(),
        provider: "agy".to_string(),
        account_id: None,
        model: "gemini-4-neon".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 10,
        output_tokens: 5,
        initiator_kind: Some("external_event".to_string()),
        ..Default::default()
    })
    .expect("record synthetic default-account non-owner row");
    assert_eq!(
        db.count_non_owner_subscription_usage_rows("agy")
            .expect("positive count includes null/default account rows"),
        2
    );

    drop(db);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn quota_error_never_auto_fails_over_to_another_account_of_same_provider() {
    let fx = ChildServerFixture::start("no-cross-acct-failover").await;
    let agy_calls_log = fx.root.join("agy-accounts-called.log");
    let claude_calls_log = fx.root.join("claude-accounts-called.log");

    write_executable(
        &fx.bin_dir.join("agy"),
        &fake_agy_quota_error_script(&agy_calls_log),
    );
    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             printf '%s\\n' \"${{CLAUDE_CONFIG_DIR:-host-default}}\" >> '{}'\n\
             printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 3am\"}}'\n\
             exit 0\n",
            claude_calls_log.display()
        ),
    );

    for acc in [
        json!({
            "id": "acc-agy-1",
            "providerKind": "agy",
            "label": "AGY One",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-1"
        }),
        json!({
            "id": "acc-agy-2",
            "providerKind": "agy",
            "label": "AGY Two",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-2"
        }),
    ] {
        let (st, created) = fx
            .api(Method::POST, "/api/provider-accounts", Some(acc))
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st, agy_bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-quota",
                "slug": "bot-agy-quota",
                "displayName": "AGY 한도 테스트 봇",
                "agentHarness": "agy",
                "model": "gemini-4-neon",
                "accountId": "acc-agy-1",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": true,
                    "subAgents": [
                        { "harness": "agy", "accountId": "acc-agy-2", "model": "gemini-4-neon" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{agy_bot}");

    let (st, sent_agy) = fx
        .api(
            Method::POST,
            "/api/bots/bot-agy-quota/messages",
            Some(json!({ "content": "쿼터 초과 테스트" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent_agy}");
    fx.wait_bot_messages_terminal("bot-agy-quota", "실행 실패")
        .await;

    let agy_calls = fs::read_to_string(&agy_calls_log).expect("read agy calls log");
    let agy_lines: Vec<&str> = agy_calls.lines().collect();
    assert_eq!(
        agy_lines.len(),
        1,
        "agy quota error must not retry with another agy account: {agy_lines:?}"
    );
    assert!(
        agy_lines[0].contains("profiles/agy-1"),
        "expected only acc-agy-1 to run: {agy_lines:?}"
    );
    assert!(
        !agy_calls.contains("profiles/agy-2"),
        "acc-agy-2 must never be invoked as auto-failover: {agy_calls}"
    );

    for acc in [
        json!({
            "id": "acc-claude-1",
            "providerKind": "claude",
            "label": "Claude One",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/claude-1"
        }),
        json!({
            "id": "acc-claude-2",
            "providerKind": "claude",
            "label": "Claude Two",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/claude-2"
        }),
    ] {
        let (st, created) = fx
            .api(Method::POST, "/api/provider-accounts", Some(acc))
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st, claude_bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-claude-quota",
                "slug": "bot-claude-quota",
                "displayName": "Claude 한도 테스트 봇",
                "agentHarness": "claude",
                "model": "claude-sonnet-5-5",
                "accountId": "acc-claude-1",
                "subagentConfig": {
                    "mode": "auto",
                    "maxConcurrency": 2,
                    "failoverOnLimit": true,
                    "subAgents": []
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{claude_bot}");

    let (st, sent_claude) = fx
        .api(
            Method::POST,
            "/api/bots/bot-claude-quota/messages",
            Some(json!({ "content": "클로드 쿼터 초과 테스트" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent_claude}");
    fx.wait_bot_messages_terminal("bot-claude-quota", "실행 실패")
        .await;

    let claude_calls = fs::read_to_string(&claude_calls_log).expect("read claude calls log");
    let claude_lines: Vec<&str> = claude_calls.lines().collect();
    assert_eq!(
        claude_lines.len(),
        1,
        "same-provider claude quota error must not failover to acc-claude-2: {claude_lines:?}"
    );
    assert!(
        claude_lines[0].contains("profiles/claude-1"),
        "expected only acc-claude-1 to run: {claude_lines:?}"
    );
    assert!(
        !claude_calls.contains("profiles/claude-2"),
        "acc-claude-2 must never be invoked as same-provider auto-failover: {claude_calls}"
    );
}
