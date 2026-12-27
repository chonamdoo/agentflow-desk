#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_usage::{RecordTurnUsageInput, UsageInitiatorKind};
use af_desk_server::bot_chat_runner::turn_order::TurnOrderRegistry;
use af_desk_server::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, compact_bot_conversation_checkpoint,
    prepare_bot_chat_turn_with_registry, run_bot_turn_with_semaphore, should_reseed_bot_resume,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::server::{RunningServer, spawn_server};
use af_redact::RedactedText;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

const TOKEN: &str = "bot-compaction-e2e-token-0123456789abcdef";

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, script: &str) {
    fs::write(path, script).expect("write script");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

struct ServerFixture {
    server: RunningServer,
    db: Arc<DeskDb>,
    root: PathBuf,
}

impl ServerFixture {
    async fn start(prefix: &str, script: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock_home = root.join("home");
        fs::create_dir_all(&data_dir).expect("create data dir");
        fs::create_dir_all(&lock_home).expect("create lock home");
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
                migrations_dir: Some(migrations_dir()),
                version: "bot-compaction-e2e".to_string(),
                instance_id: "bot-compaction-e2e".to_string(),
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
        let cli = root.join("fake-provider.sh");
        write_executable(&cli, script);
        server.set_test_provider_bin(Some(cli));
        let db = Arc::new(
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
                .expect("open server db"),
        );
        Self { server, db, root }
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.server.port()))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let raw_body = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.server.port()))
            .header("authorization", format!("Bearer {TOKEN}"));
        if !raw_body.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder.body(Full::new(raw_body)).expect("build req");
        let resp = sender.send_request(req).await.expect("send req");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let parsed = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_for_final_assistant(&self, bot_id: &str, conv_id: &str, min_messages: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        let url = format!("/api/bots/{bot_id}/messages?conversationId={conv_id}");
        loop {
            let (st, payload) = self.request(Method::GET, &url, None).await;
            assert_eq!(st, StatusCode::OK, "{payload}");
            if let Some(msgs) = payload["messages"].as_array()
                && msgs.len() >= min_messages
                && msgs
                    .last()
                    .and_then(|m| m["isFinal"].as_bool())
                    .unwrap_or(false)
            {
                let phase = msgs.last().and_then(|m| m["phase"].as_str()).unwrap_or("");
                assert_eq!(phase, "done", "unexpected assistant phase: {payload}");
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {min_messages} messages in {conv_id}: {payload}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn fake_claude_script(log_dir: &Path) -> String {
    let dir = log_dir.display();
    format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
count_file="{dir}/count"
n=0
if [ -f "$count_file" ]; then
  n=$(cat "$count_file")
fi
n=$((n + 1))
printf '%s' "$n" > "$count_file"
payload=$(cat)
printf '%s' "$payload" > "{dir}/stdin-$n.txt"
printf '%s\n' "$@" > "{dir}/args-$n.txt"
all_input="$* $payload"
in_tok=1200
last_tok=$(printf '%s\n' "$all_input" | grep -oE 'TOKENS-[0-9]+' | tail -n 1)
case "$last_tok" in
  TOKENS-149999) in_tok=149999 ;;
  TOKENS-150000) in_tok=150000 ;;
esac
case "$all_input" in
  *EMIT-COMPACT-DUP*)
    printf '%s\n' '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":160000}}}}'
    printf '%s\n' '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":160000}}}}'
    ;;
  *EMIT-COMPACT*)
    printf '%s\n' '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":160000}}}}'
    ;;
esac
printf '{{"type":"result","subtype":"success","session_id":"fake-sess-%s","result":"ANSWER-%s","usage":{{"input_tokens":%s,"output_tokens":40}}}}\n' "$n" "$n" "$in_tok"
"#
    )
}

#[test]
fn protocol_isolated_bot_resume_parity_matches_all_supported_providers() {
    for provider in SupportedProvider::ALL {
        assert_eq!(
            af_protocol::usage::provider_supports_isolated_bot_resume(provider.id()),
            provider.supports_isolated_bot_resume(),
            "isolated bot resume mismatch for provider {}",
            provider.id()
        );
    }
    assert_eq!(
        af_protocol::usage::bot_compaction_token_threshold_for_window(200_000),
        150_000
    );
    assert!(!should_reseed_bot_resume(149_999, 200_000));
    assert!(should_reseed_bot_resume(150_000, 200_000));
}

#[tokio::test]
async fn bot_20_message_window_global_settings_and_cached_checkpoint_reuse_e2e() {
    let logs = std::env::temp_dir().join(format!("bot-c58-logs-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create log dir");
    let fx = ServerFixture::start("bot-c58-window", &fake_claude_script(&logs)).await;

    let (st, _) = fx
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": { "autoCompactThresholdPercent": 50, "idleCompactEnabled": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bot_res) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-c58",
                "slug": "bot-c58",
                "displayName": "Bot C58",
                "role": "assistant",
                "agentHarness": "claude",
                "model": "claude-sonnet-4-6"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_res}");

    let (st, codex_res) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-codex",
                "slug": "bot-codex",
                "displayName": "Codex Bot",
                "role": "assistant",
                "agentHarness": "codex",
                "model": "gpt-5.4"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{codex_res}");

    let (st, agy_res) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy",
                "slug": "bot-agy",
                "displayName": "Agy Bot",
                "role": "assistant",
                "agentHarness": "agy",
                "model": "claude-sonnet-4-6"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{agy_res}");

    let (st, reg_usage) = fx
        .request(Method::GET, "/api/usage/sessions/regular-sess-1", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{reg_usage}");
    assert_eq!(reg_usage["contextUsage"]["compaction"]["owner"], "user");
    assert_eq!(
        reg_usage["contextUsage"]["compaction"]["idle"]["source"],
        "user_idle_setting"
    );
    assert_eq!(
        reg_usage["contextUsage"]["compaction"]["source"],
        "user_setting"
    );
    assert_eq!(
        reg_usage["contextUsage"]["compaction"]["thresholdPercent"],
        50
    );
    assert_eq!(
        reg_usage["contextUsage"]["compaction"]["inheritedFrom"],
        "global"
    );

    let (st, codex_usage) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-codex?conversationId=conv-bot-codex",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{codex_usage}");
    assert_eq!(codex_usage["contextUsage"]["compaction"]["owner"], "desk");
    assert!(
        codex_usage["contextUsage"]["compaction"]
            .get("idle")
            .is_none()
    );
    assert_eq!(
        codex_usage["contextUsage"]["compaction"]["source"],
        "desk_bot_window"
    );
    assert!(codex_usage["contextUsage"]["compaction"]["thresholdPercent"].is_null());
    assert!(codex_usage["contextUsage"]["compaction"]["inheritedFrom"].is_null());
    assert_eq!(
        codex_usage["contextUsage"]["compaction"]["recentMessagesWindow"],
        20
    );

    let conv = "conv-window-1";
    for turn_idx in 1..=11usize {
        let marker = if turn_idx == 10 {
            "TOKENS-149999"
        } else if turn_idx == 11 {
            "TOKENS-150000"
        } else {
            "NORMAL"
        };
        let (st, posted) = fx
            .request(
                Method::POST,
                "/api/bots/bot-c58/messages",
                Some(json!({
                    "conversationId": conv,
                    "content": format!("Turn {turn_idx} {marker} detail-payload-{turn_idx}")
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{posted}");
        fx.wait_for_final_assistant("bot-c58", conv, turn_idx * 2)
            .await;
    }

    let (st, usage_at_11) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/bot:bot-c58?conversationId={conv}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_at_11}");
    assert_eq!(usage_at_11["contextUsage"]["usedTokens"], 150_000);
    let c11 = &usage_at_11["contextUsage"]["compaction"];
    assert!(c11.get("idle").is_none(), "{c11}");
    assert_eq!(c11["owner"], "desk");
    assert_eq!(c11["source"], "desk_bot_window");
    assert!(c11["inheritedFrom"].is_null());
    assert!(c11["thresholdPercent"].is_null());
    assert!(c11["thresholdTokens"].is_null());
    assert!(c11["wouldTrigger"].is_null());
    assert_eq!(c11["recentMessagesWindow"], 20);
    assert_eq!(c11["scope"], "conversation");
    assert_eq!(c11["conversationId"], conv);
    assert_eq!(c11["deskCompactCount"], 0);
    assert_eq!(c11["providerCompactCount"], 0);
    assert_eq!(c11["autoCompactCount"], 0);
    assert_eq!(c11["totalCompactCount"], 0);
    assert_eq!(c11["countStatus"], "exact");

    let (st, posted_12) = fx
        .request(
            Method::POST,
            "/api/bots/bot-c58/messages",
            Some(json!({
                "conversationId": conv,
                "content": "Turn 12 TOKENS-149999 triggers-first-desk-summary"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{posted_12}");
    fx.wait_for_final_assistant("bot-c58", conv, 24).await;

    let stdin_12 = fs::read_to_string(logs.join("stdin-12.txt")).unwrap_or_default();
    let args_12 = fs::read_to_string(logs.join("args-12.txt")).unwrap_or_default();
    assert!(
        stdin_12.contains("[Conversation Summary]") || args_12.contains("[Conversation Summary]"),
        "expected Desk summary handoff on turn 12"
    );

    let (st, usage_at_12) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/bot:bot-c58?conversationId={conv}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_at_12}");
    assert_eq!(usage_at_12["contextUsage"]["usedTokens"], 149_999);
    let c12 = &usage_at_12["contextUsage"]["compaction"];
    assert_eq!(c12["owner"], "desk");
    assert_eq!(c12["source"], "desk_bot_window");
    assert!(c12["thresholdPercent"].is_null());
    assert!(c12["inheritedFrom"].is_null());
    assert_eq!(c12["deskCompactCount"], 1);
    assert_eq!(c12["providerCompactCount"], 0);
    assert_eq!(c12["autoCompactCount"], 1);
    assert_eq!(c12["totalCompactCount"], 1);
    assert_eq!(c12["countStatus"], "exact");

    let cached_cp = compact_bot_conversation_checkpoint(&fx.db, "bot-c58", conv, 23, false)
        .expect("cached checkpoint reuse");
    assert!(cached_cp.is_some());
    let estop_cp = compact_bot_conversation_checkpoint(&fx.db, "bot-c58", conv, 25, true)
        .expect("estop readonly checkpoint");
    assert!(estop_cp.is_some());

    let (st, usage_after_cache) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/bot:bot-c58?conversationId={conv}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_after_cache}");
    assert_eq!(
        usage_after_cache["contextUsage"]["compaction"]["deskCompactCount"],
        1
    );

    let (st, _) = fx
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": { "autoCompactThresholdPercent": 90 } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, posted_13) = fx
        .request(
            Method::POST,
            "/api/bots/bot-c58/messages",
            Some(json!({
                "conversationId": conv,
                "content": "Turn 13 TOKENS-150000 after-global-90"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{posted_13}");
    fx.wait_for_final_assistant("bot-c58", conv, 26).await;

    let (st, usage_at_13) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/bot:bot-c58?conversationId={conv}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_at_13}");
    let c13 = &usage_at_13["contextUsage"]["compaction"];
    assert_eq!(c13["owner"], "desk");
    assert_eq!(c13["source"], "desk_bot_window");
    assert!(c13["thresholdPercent"].is_null());
    assert!(c13["inheritedFrom"].is_null());
    assert_eq!(c13["deskCompactCount"], 2);
    assert_eq!(c13["autoCompactCount"], 2);
    assert_eq!(c13["totalCompactCount"], 2);
    assert_eq!(c13["countStatus"], "exact");

    fx.db
        .record_turn_usage(RecordTurnUsageInput {
            session_id: "bot:bot-agy".to_string(),
            turn_id: "agy-turn-1".to_string(),
            thread_id: "conv-agy".to_string(),
            provider: "agy".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 149_999,
            output_tokens: 100,
            last_context_tokens: Some(149_999),
            usage_observed: true,
            initiator_kind: UsageInitiatorKind::Owner,
            ..Default::default()
        })
        .expect("record agy 149999");

    let (st, agy_below) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-agy?conversationId=conv-agy",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{agy_below}");
    let c_agy_below = &agy_below["contextUsage"]["compaction"];
    assert_eq!(c_agy_below["owner"], "desk");
    assert_eq!(c_agy_below["source"], "desk_bot_threshold");
    assert!(c_agy_below["inheritedFrom"].is_null());
    assert_eq!(c_agy_below["thresholdPercent"], 75);
    assert_eq!(c_agy_below["thresholdTokens"], 150_000);
    assert_eq!(c_agy_below["wouldTrigger"], false);
    assert_eq!(c_agy_below["recentMessagesWindow"], 20);

    fx.db
        .record_turn_usage(RecordTurnUsageInput {
            session_id: "bot:bot-agy".to_string(),
            turn_id: "agy-turn-2".to_string(),
            thread_id: "conv-agy".to_string(),
            provider: "agy".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 150_000,
            output_tokens: 100,
            last_context_tokens: Some(150_000),
            usage_observed: true,
            initiator_kind: UsageInitiatorKind::Owner,
            ..Default::default()
        })
        .expect("record agy 150000");

    let (st, agy_at) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-agy?conversationId=conv-agy",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{agy_at}");
    let c_agy_at = &agy_at["contextUsage"]["compaction"];
    assert_eq!(c_agy_at["owner"], "desk");
    assert_eq!(c_agy_at["source"], "desk_bot_threshold");
    assert_eq!(c_agy_at["thresholdPercent"], 75);
    assert_eq!(c_agy_at["thresholdTokens"], 150_000);
    assert_eq!(c_agy_at["wouldTrigger"], true);

    fx.shutdown().await;
    let _ = fs::remove_dir_all(&logs);
}

#[tokio::test]
async fn bot_provider_compact_boundary_dedup_multi_conversation_routine_and_history_e2e() {
    let logs = std::env::temp_dir().join(format!("bot-c58-iso-logs-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create log dir");
    let fx = ServerFixture::start("bot-c58-iso", &fake_claude_script(&logs)).await;

    for bot_id in ["bot-iso", "bot-other"] {
        let (st, res) = fx
            .request(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": bot_id,
                    "slug": bot_id,
                    "displayName": bot_id,
                    "role": "assistant",
                    "agentHarness": "claude",
                    "model": "claude-sonnet-4-6"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{res}");
    }

    let (st, posted_a) = fx
        .request(
            Method::POST,
            "/api/bots/bot-iso/messages",
            Some(json!({
                "conversationId": "conv-a",
                "content": "EMIT-COMPACT-DUP first turn in conv-a"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{posted_a}");
    fx.wait_for_final_assistant("bot-iso", "conv-a", 2).await;

    let msg_a_id = posted_a["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant messageId")
        .to_string();
    let (_, added_dup) = fx
        .db
        .record_bot_provider_compaction_event(
            "bot-iso",
            "conv-a",
            &msg_a_id,
            false,
            "compact_boundary",
            Some(1200),
        )
        .expect("dedup call");
    assert!(!added_dup, "duplicate turn_id must not increment again");

    let (st, posted_b) = fx
        .request(
            Method::POST,
            "/api/bots/bot-iso/messages",
            Some(json!({
                "conversationId": "conv-b",
                "content": "NORMAL turn in conv-b"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{posted_b}");
    fx.wait_for_final_assistant("bot-iso", "conv-b", 2).await;

    let routine_runtime = BotChatRuntime {
        db: Arc::clone(&fx.db),
        state: Arc::clone(&Batch3State::default().bot),
        realtime: Arc::new(Batch4State::default()),
        data_dir: fx.root.join("data"),
    };
    *routine_runtime
        .state
        .env
        .test_provider_bin
        .lock()
        .expect("lock test provider bin") = Some(fx.root.join("fake-provider.sh"));
    let registry = Arc::new(TurnOrderRegistry::new());
    let sem = Arc::new(Semaphore::new(2));
    let (_, routine_turn) = prepare_bot_chat_turn_with_registry(
        &fx.db,
        "bot-iso",
        &json!({
            "conversationId": "conv-a",
            "content": "EMIT-COMPACT scheduled routine on same bot"
        }),
        BotChatOrigin::Routine,
        Arc::clone(&registry),
    )
    .expect("prepare routine turn");
    let routine_turn = routine_turn.expect("routine turn");
    run_bot_turn_with_semaphore(&routine_runtime, &routine_turn, None, sem)
        .await
        .expect("routine turn ok");

    let (st, usage_a) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-iso?conversationId=conv-a",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_a}");
    let ca = &usage_a["contextUsage"]["compaction"];
    assert_eq!(ca["owner"], "desk");
    assert_eq!(ca["source"], "desk_bot_window");
    assert_eq!(ca["scope"], "conversation");
    assert_eq!(ca["conversationId"], "conv-a");
    assert_eq!(ca["deskCompactCount"], 0);
    assert_eq!(ca["providerCompactCount"], 1);
    assert_eq!(ca["autoCompactCount"], 1);
    assert_eq!(ca["totalCompactCount"], 1);
    assert_eq!(ca["countStatus"], "exact");

    let (st, usage_b) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-iso?conversationId=conv-b",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_b}");
    let cb = &usage_b["contextUsage"]["compaction"];
    assert_eq!(cb["scope"], "conversation");
    assert_eq!(cb["conversationId"], "conv-b");
    assert_eq!(cb["deskCompactCount"], 0);
    assert_eq!(cb["providerCompactCount"], 0);
    assert_eq!(cb["autoCompactCount"], 0);
    assert_eq!(cb["totalCompactCount"], 0);
    assert_eq!(cb["countStatus"], "exact");

    let (st, cross_bot) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-other?conversationId=conv-a",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{cross_bot}");

    let legacy_conv = "conv-legacy";
    let legacy_summary = RedactedText::redact("Prior summary before compaction tracking");
    let inserted = fx
        .db
        .upsert_prompt_checkpoint(
            "conversation",
            legacy_conv,
            6,
            "legacy-hash",
            1,
            &legacy_summary,
        )
        .expect("seed legacy checkpoint");
    assert!(inserted);

    let (st, hist_unknown) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/bot:bot-iso?conversationId={legacy_conv}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hist_unknown}");
    let ch_unknown = &hist_unknown["contextUsage"]["compaction"];
    assert_eq!(ch_unknown["deskCompactCount"], 0);
    assert_eq!(ch_unknown["autoCompactCount"], 0);
    assert_eq!(ch_unknown["totalCompactCount"], 0);
    assert_eq!(ch_unknown["countStatus"], "unknown");

    let advanced_summary = RedactedText::redact("Updated summary after tracking enabled");
    let advanced = fx
        .db
        .upsert_bot_conversation_checkpoint_with_count(
            legacy_conv,
            8,
            "new-hash",
            1,
            &advanced_summary,
            af_desk_db::history_paging::BotCheckpointCompactionMeta {
                bot_id: "bot-iso",
                reason: "desk_bot_window",
                threshold_tokens: None,
                context_tokens: Some(4000),
            },
        )
        .expect("advance checkpoint");
    assert!(advanced);

    let (st, hist_partial) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/bot:bot-iso?conversationId={legacy_conv}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hist_partial}");
    let ch_partial = &hist_partial["contextUsage"]["compaction"];
    assert_eq!(ch_partial["deskCompactCount"], 1);
    assert_eq!(ch_partial["autoCompactCount"], 1);
    assert_eq!(ch_partial["totalCompactCount"], 1);
    assert_eq!(ch_partial["countStatus"], "partial");

    let db: &DeskDb = &fx.db;
    let replayed = db
        .upsert_bot_conversation_checkpoint_with_count(
            legacy_conv,
            8,
            "dup-hash",
            1,
            &advanced_summary,
            af_desk_db::history_paging::BotCheckpointCompactionMeta {
                bot_id: "bot-iso",
                reason: "desk_bot_window",
                threshold_tokens: None,
                context_tokens: Some(4000),
            },
        )
        .expect("replay same through_seq");
    assert!(!replayed);

    let (st, hist_after_replay) = fx
        .request(
            Method::GET,
            &format!("/api/usage/sessions/bot:bot-iso?conversationId={legacy_conv}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hist_after_replay}");
    assert_eq!(
        hist_after_replay["contextUsage"]["compaction"]["deskCompactCount"],
        1
    );
    assert_eq!(
        hist_after_replay["contextUsage"]["compaction"]["countStatus"],
        "partial"
    );

    let (st, posted_phase_check) = fx
        .request(
            Method::GET,
            "/api/bots/bot-iso/messages?conversationId=conv-b",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{posted_phase_check}");
    assert_eq!(
        posted_phase_check["messages"]
            .as_array()
            .and_then(|arr| arr.last())
            .and_then(|m| m["phase"].as_str()),
        Some("done")
    );

    fx.shutdown().await;
    let _ = fs::remove_dir_all(&logs);
}

#[tokio::test]
async fn round2_pm_reseed_actor_legacy_session_status_omitted_conv_alignment_and_1m_bot_threshold()
{
    let logs = std::env::temp_dir().join(format!("bot-c58-r2-logs-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create log dir");
    let fx = ServerFixture::start("bot-c58-r2", &fake_claude_script(&logs)).await;

    fx.db
        .record_session_compaction_event(
            "pm-default-sess",
            false,
            "threshold_exceeded",
            "provider",
            Some(150_000),
            Some(155_000),
        )
        .expect("record pm desk reseed");
    let (st, pm_usage) = fx
        .request(Method::GET, "/api/usage/sessions/pm-default-sess", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{pm_usage}");
    let pm_c = &pm_usage["contextUsage"]["compaction"];
    assert_eq!(pm_c["deskCompactCount"], 1);
    assert_eq!(pm_c["providerCompactCount"], 0);
    assert_eq!(pm_c["autoCompactCount"], 1);
    assert_eq!(pm_c["countStatus"], "exact");

    fx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
                af_desk_db::rusqlite::params![
                    "session_compact_counts:legacy-reg-sess",
                    r#"{"autoCompactCount":2,"manualCompactCount":0}"#,
                    1000i64
                ],
            )?;
            Ok(())
        })
        .expect("seed legacy regular session counts");
    let (st, leg_unknown) = fx
        .request(Method::GET, "/api/usage/sessions/legacy-reg-sess", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{leg_unknown}");
    assert_eq!(
        leg_unknown["contextUsage"]["compaction"]["autoCompactCount"],
        2
    );
    assert_eq!(
        leg_unknown["contextUsage"]["compaction"]["deskCompactCount"],
        0
    );
    assert_eq!(
        leg_unknown["contextUsage"]["compaction"]["providerCompactCount"],
        0
    );
    assert_eq!(
        leg_unknown["contextUsage"]["compaction"]["countStatus"],
        "unknown"
    );

    fx.db
        .record_session_compaction_event(
            "legacy-reg-sess",
            false,
            "compact_boundary",
            "provider",
            None,
            Some(120_000),
        )
        .expect("record new provider event on legacy session");
    let (st, leg_partial) = fx
        .request(Method::GET, "/api/usage/sessions/legacy-reg-sess", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{leg_partial}");
    assert_eq!(
        leg_partial["contextUsage"]["compaction"]["autoCompactCount"],
        3
    );
    assert_eq!(
        leg_partial["contextUsage"]["compaction"]["providerCompactCount"],
        1
    );
    assert_eq!(
        leg_partial["contextUsage"]["compaction"]["countStatus"],
        "partial"
    );

    let (st, bot_res) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-omitted",
                "slug": "bot-omitted",
                "displayName": "Omitted Conv Bot",
                "role": "assistant",
                "agentHarness": "claude",
                "model": "claude-sonnet-4-6"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_res}");

    let (st, _) = fx
        .request(
            Method::POST,
            "/api/bots/bot-omitted/messages",
            Some(json!({
                "conversationId": "conv-old",
                "content": "TOKENS-149999 old conversation"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    fx.wait_for_final_assistant("bot-omitted", "conv-old", 2)
        .await;

    let (st, _) = fx
        .request(
            Method::POST,
            "/api/bots/bot-omitted/messages",
            Some(json!({
                "conversationId": "conv-latest",
                "content": "NORMAL latest conversation"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    fx.wait_for_final_assistant("bot-omitted", "conv-latest", 2)
        .await;

    fx.db
        .record_turn_usage(RecordTurnUsageInput {
            session_id: "bot:bot-omitted".to_string(),
            turn_id: "late-old-turn".to_string(),
            thread_id: "conv-old".to_string(),
            provider: "claude".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 149_999,
            output_tokens: 10,
            last_context_tokens: Some(149_999),
            usage_observed: true,
            initiator_kind: UsageInitiatorKind::Owner,
            ..Default::default()
        })
        .expect("write newer ledger row on older conv");

    let (st, omitted_usage) = fx
        .request(Method::GET, "/api/usage/sessions/bot:bot-omitted", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{omitted_usage}");
    assert_eq!(
        omitted_usage["contextUsage"]["compaction"]["conversationId"],
        "conv-latest"
    );
    assert_eq!(omitted_usage["contextUsage"]["usedTokens"], 1200);
    assert_eq!(omitted_usage["turns"], 3);

    let (st, agy_1m_res) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-1m",
                "slug": "bot-agy-1m",
                "displayName": "Agy 1M Bot",
                "role": "assistant",
                "agentHarness": "agy",
                "model": "claude-opus-4-6[1m]"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{agy_1m_res}");

    let (st, fresh_1m) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-agy-1m?conversationId=conv-1m",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fresh_1m}");
    assert_eq!(
        fresh_1m["contextUsage"]["compaction"]["source"],
        "desk_bot_threshold"
    );
    assert_eq!(
        fresh_1m["contextUsage"]["compaction"]["thresholdPercent"],
        75
    );
    assert_eq!(
        fresh_1m["contextUsage"]["compaction"]["thresholdTokens"],
        750_000
    );

    fx.db
        .record_turn_usage(RecordTurnUsageInput {
            session_id: "bot:bot-agy-1m".to_string(),
            turn_id: "agy-1m-160k".to_string(),
            thread_id: "conv-1m".to_string(),
            provider: "agy".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 160_000,
            output_tokens: 50,
            last_context_tokens: Some(160_000),
            usage_observed: true,
            initiator_kind: UsageInitiatorKind::Owner,
            ..Default::default()
        })
        .expect("record 160k turn on 1m-configured bot");

    let (st, switched_1m) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-agy-1m?conversationId=conv-1m",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{switched_1m}");
    assert_eq!(switched_1m["contextUsage"]["model"], "claude-sonnet-4-6");
    assert_eq!(switched_1m["contextUsage"]["contextWindowTokens"], 200_000);
    assert_eq!(
        switched_1m["contextUsage"]["compaction"]["thresholdTokens"],
        750_000
    );
    assert_eq!(
        switched_1m["contextUsage"]["compaction"]["wouldTrigger"],
        false
    );

    let (st, agy_cleared_res) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-cleared",
                "slug": "bot-agy-cleared",
                "displayName": "Agy Cleared Bot",
                "role": "assistant",
                "agentHarness": "agy",
                "model": "auto"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{agy_cleared_res}");

    fx.db
        .record_turn_usage(RecordTurnUsageInput {
            session_id: "bot:bot-agy-cleared".to_string(),
            turn_id: "agy-cleared-160k".to_string(),
            thread_id: "conv-cleared".to_string(),
            provider: "agy".to_string(),
            model: "gemini-2.5-pro".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 160_000,
            output_tokens: 50,
            last_context_tokens: Some(160_000),
            usage_observed: true,
            initiator_kind: UsageInitiatorKind::Owner,
            ..Default::default()
        })
        .expect("record 160k gemini turn on auto-model bot");

    let (st, cleared_usage) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-agy-cleared?conversationId=conv-cleared",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cleared_usage}");
    assert_eq!(cleared_usage["contextUsage"]["model"], "gemini-2.5-pro");
    assert_eq!(
        cleared_usage["contextUsage"]["contextWindowTokens"],
        1_000_000
    );
    assert_eq!(
        cleared_usage["contextUsage"]["compaction"]["thresholdTokens"],
        150_000
    );
    assert_eq!(
        cleared_usage["contextUsage"]["compaction"]["wouldTrigger"],
        true
    );

    let (st, settings_res) = fx
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "defaultModels": {
                        "agy": "gemini-2.5-pro"
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{settings_res}");

    let (st, agy_default_res) = fx
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-default",
                "slug": "bot-agy-default",
                "displayName": "Agy Provider Default Bot",
                "role": "assistant",
                "agentHarness": "agy"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{agy_default_res}");

    let (st, default_usage) = fx
        .request(
            Method::GET,
            "/api/usage/sessions/bot:bot-agy-default?conversationId=conv-default",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{default_usage}");
    assert!(default_usage["contextUsage"]["contextWindowTokens"].is_null());
    assert_eq!(
        default_usage["contextUsage"]["compaction"]["source"],
        "desk_bot_threshold"
    );
    assert_eq!(
        default_usage["contextUsage"]["compaction"]["thresholdTokens"],
        750_000
    );
    assert!(default_usage["contextUsage"]["compaction"]["wouldTrigger"].is_null());

    fx.shutdown().await;
    let _ = fs::remove_dir_all(&logs);
}
