#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::rusqlite::params;
use af_desk_db::{BotMessagePhase, DbError, DeskDb};
use af_desk_server::bot_chat_runner::turn_order::TurnOrderRegistry;
use af_desk_server::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, BotResumeBindingInput, BotResumeDecisionInput,
    compute_bot_resume_binding_hash, model_context_window_for_id,
    prepare_bot_chat_turn_with_registry, resolve_bot_resume_decision, run_bot_turn_with_semaphore,
    should_reseed_bot_resume, should_retry_bot_session_not_found,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::host_adopt::{OfflineBackupRestoreOptions, restore_backup_offline};
use af_desk_server::providers::claude::CLAUDE_SESSION_NOT_FOUND_SIGNATURES;
use af_desk_server::providers::codex::CODEX_SESSION_NOT_FOUND_SIGNATURES;
use af_desk_server::providers::drivers::{
    classify_one_shot_session_not_found_code, observe_stream_value_evidence,
};
use af_desk_server::providers::{
    IsolationScope, ProviderError, ResolvedPermission, StreamDialect, SupportedProvider,
    TurnExecutionEvidence,
};
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::{CliUsageSnapshot, ToolProfile};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "resume-e2e-test-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);
type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, script: &str) {
    fs::write(path, script).expect("write script");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

fn read_resume_slot(
    db: &DeskDb,
    bot_id: &str,
    conv_id: &str,
) -> (Option<String>, Option<String>, i64) {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT resume_token, resume_binding_hash, resume_epoch
             FROM bot_conversations
             WHERE bot_id = ?1 AND conversation_id = ?2",
            params![bot_id, conv_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(DbError::from)
    })
    .expect("read resume slot")
}

struct DirectHarness {
    root: PathBuf,
    db: Arc<DeskDb>,
    runtime: BotChatRuntime,
    registry: Arc<TurnOrderRegistry>,
    semaphore: Arc<Semaphore>,
}

impl DirectHarness {
    fn new(prefix: &str, provider: &str, script: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("create data dir");
        let db = Arc::new(af_desk_db::test_support::open_existing_install_in_memory());
        let cli = root.join("fake-provider.sh");
        write_executable(&cli, script);
        let state = Arc::new(Batch3State::default());
        *state
            .env
            .test_provider_bin
            .lock()
            .expect("lock provider bin") = Some(cli);
        let realtime = Arc::new(Batch4State::default());
        let runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state.bot),
            realtime,
            data_dir,
        };
        let write_mode = if provider == "agy" {
            "workspace_write"
        } else {
            "read_only"
        };
        db.create_bot(&json!({
            "botId": "bot-1",
            "slug": "bot-1",
            "displayName": "Resume Bot",
            "role": "researcher",
            "executionMode": "single_pass",
            "writeMode": write_mode
        }))
        .expect("create bot");
        db.update_bot("bot-1", &json!({ "agentHarness": provider }))
            .expect("set bot agent harness");
        Self {
            root,
            db,
            runtime,
            registry: Arc::new(TurnOrderRegistry::new()),
            semaphore: Arc::new(Semaphore::new(4)),
        }
    }

    fn set_script(&self, script: &str) {
        let cli = self.root.join("fake-provider.sh");
        write_executable(&cli, script);
    }

    fn cleanup(self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn claude_or_codex_logging_script(log_dir: &Path, session_prefix: &str) -> String {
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
printf '%s\n' "$@" > "{dir}/args-$n.txt"
printf '%s\n' '{{"type":"result","session_id":"{session_prefix}-'"$n"'","result":"reply-'"$n"'"}}'
"#
    )
}

fn mock_acp_script(
    log_dir: &Path,
    behavior: &str,
    session_prefix: &str,
    gate_prefix: Option<(&Path, &Path)>,
    usage_by_call: &[(usize, i64)],
) -> String {
    let started_base = gate_prefix
        .map(|(s, _)| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let release_base = gate_prefix
        .map(|(_, r)| r.to_string_lossy().into_owned())
        .unwrap_or_default();
    let usage_entries: Vec<String> = usage_by_call
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    let usage_map = format!("{{{}}}", usage_entries.join(", "));
    format!(
        r#"#!/usr/bin/env python3
import json, os, sys, time

log_dir = {log_dir:?}
behavior = {behavior:?}
session_prefix = {session_prefix:?}
started_base = {started_base:?}
release_base = {release_base:?}
usage_map = {usage_map}

count_path = os.path.join(log_dir, "count")
n = int(open(count_path).read()) + 1 if os.path.exists(count_path) else 1
open(count_path, "w").write(str(n))
log_path = os.path.join(log_dir, f"rpc-{{n}}.jsonl")
order_path = os.path.join(log_dir, "order.log")

def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def wait_gate(idx):
    if not started_base:
        return
    if behavior == "gate_first_only" and idx != 1:
        return
    open(f"{{started_base}}-{{idx}}", "w").write("1")
    rel = f"{{release_base}}-{{idx}}"
    for _ in range(300):
        if os.path.exists(rel):
            break
        time.sleep(0.02)

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    open(log_path, "a").write(raw + "\n")
    if "method" not in msg:
        continue
    mid = msg.get("id")
    method = msg["method"]
    if method == "initialize":
        emit({{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True,"sessionCapabilities":{{"resume":{{}},"close":{{}}}}}}}}}})
    elif method == "session/resume":
        sid = msg["params"].get("sessionId", "")
        if behavior == "snf_clean_then_ok":
            emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32002,"message":"session not found"}}}})
        elif behavior == "snf_with_tool_call":
            emit({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"tool_call","toolCallId":"tc-1","title":"hidden tool","kind":"read"}}}}}})
            emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32002,"message":"session not found"}}}})
        elif behavior == "snf_with_permission":
            emit({{"jsonrpc":"2.0","id":901,"method":"session/request_permission","params":{{"sessionId":sid,"toolCall":{{"toolCallId":"tc-perm","kind":"edit"}},"options":[{{"optionId":"no","kind":"reject_once"}}]}}}})
            _reply = sys.stdin.readline()
            emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32002,"message":"session not found"}}}})
        elif behavior == "snf_always_fail_second":
            emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32002,"message":"session not found"}}}})
        else:
            emit({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":f"{{session_prefix}}-{{n}}","modes":{{"currentModeId":"plan","availableModes":[{{"id":"default"}},{{"id":"plan"}}]}},"models":{{"currentModelId":"gemini-4-neon","availableModels":[{{"modelId":"gemini-4-neon"}}]}}}}}})
    elif method == "session/new":
        if behavior == "snf_always_fail_second" and n >= 2:
            emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32002,"message":"session not found"}}}})
        else:
            emit({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":f"{{session_prefix}}-{{n}}","modes":{{"currentModeId":"plan","availableModes":[{{"id":"default"}},{{"id":"plan"}}]}},"models":{{"currentModelId":"gemini-4-neon","availableModels":[{{"modelId":"gemini-4-neon"}}]}}}}}})
    elif method == "session/set_mode":
        mode_id = msg.get("params", {{}}).get("modeId")
        if mode_id in ("default", "plan"):
            emit({{"jsonrpc":"2.0","id":mid,"result":{{"currentModeId":mode_id}}}})
        else:
            emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32602,"message":"unsupported mode"}}}})
    elif method in ("session/set_config_option", "session/close"):
        emit({{"jsonrpc":"2.0","id":mid,"result":{{}}}})
    elif method == "session/prompt":
        sid = msg["params"].get("sessionId", f"{{session_prefix}}-{{n}}")
        prompt_text = msg["params"]["prompt"][0].get("text", "")
        open(order_path, "a").write(f"{{n}}:{{prompt_text.splitlines()[-1]}}\n")
        wait_gate(n)
        if behavior == "fail_prompt":
            emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32000,"message":"hard failure"}}}})
            continue
        if behavior == "hang_prompt":
            time.sleep(5)
            continue
        in_tok = usage_map.get(n, 12)
        emit({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":f"acp-reply-{{n}}"}}}}}}}})
        emit({{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":in_tok,"outputTokens":4}}}}}})
"#,
        log_dir = log_dir.to_string_lossy(),
        behavior = behavior,
        session_prefix = session_prefix,
        started_base = started_base,
        release_base = release_base,
        usage_map = usage_map,
    )
}

#[tokio::test]
async fn isolated_claude_and_codex_never_persist_unresumable_tokens_and_succeed_across_turns() {
    assert!(!SupportedProvider::Claude.supports_isolated_bot_resume());
    assert!(!SupportedProvider::Codex.supports_isolated_bot_resume());
    assert!(SupportedProvider::Agy.supports_isolated_bot_resume());

    for (provider, forbidden_flag) in [("claude", "--resume\n"), ("codex", "exec\nresume\n")] {
        let logs = std::env::temp_dir().join(format!("iso-{provider}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&logs).expect("create logs");
        let harness = DirectHarness::new(
            &format!("iso-{provider}"),
            provider,
            &claude_or_codex_logging_script(&logs, &format!("ephemeral-{provider}")),
        );

        for (idx, prompt) in ["turn 1", "turn 2"].iter().enumerate() {
            let (_, turn) = prepare_bot_chat_turn_with_registry(
                &harness.db,
                "bot-1",
                &json!({ "conversationId": "conv-iso", "content": prompt }),
                BotChatOrigin::Direct,
                Arc::clone(&harness.registry),
            )
            .expect("prepare");
            let reply = run_bot_turn_with_semaphore(
                &harness.runtime,
                &turn.expect("turn"),
                None,
                Arc::clone(&harness.semaphore),
            )
            .await
            .unwrap_or_else(|e| panic!("{provider} turn {} failed: {e:?}", idx + 1));
            assert_eq!(reply, format!("reply-{}", idx + 1));
            let (tok, hash, epoch) = read_resume_slot(&harness.db, "bot-1", "conv-iso");
            assert_eq!(
                tok, None,
                "{provider} must not persist unresumable isolated bot token"
            );
            assert_eq!(hash, None);
            assert_eq!(epoch, (idx + 1) as i64);
        }

        let args2 = fs::read_to_string(logs.join("args-2.txt")).expect("args 2");
        assert!(
            !args2.contains(forbidden_flag),
            "{provider} turn 2 must not invoke resume: {args2}"
        );
        assert!(
            args2.contains("[Previous Conversation Handoff]"),
            "{provider} turn 2 must use handoff context: {args2}"
        );
        if provider == "claude" {
            assert!(args2.contains("--no-session-persistence\n"));
        } else {
            assert!(args2.contains("--ephemeral\n"));
        }

        harness.cleanup();
        let _ = fs::remove_dir_all(&logs);
    }

    let switch_logs = std::env::temp_dir().join(format!("switch-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&switch_logs).expect("create switch logs");
    let harness = DirectHarness::new(
        "switch-agy-claude",
        "agy",
        &mock_acp_script(&switch_logs, "normal", "acp-switch", None, &[]),
    );
    let (_, t1) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-switch", "content": "turn 1 agy" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 1");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &t1.expect("t1"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("agy turn 1 ok");
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-switch")
            .0
            .as_deref(),
        Some("acp-switch-1")
    );

    harness
        .db
        .update_bot("bot-1", &json!({ "agentHarness": "claude" }))
        .expect("switch to claude");
    harness.set_script(&claude_or_codex_logging_script(
        &switch_logs,
        "claude-after-agy",
    ));
    let (_, t2) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-switch", "content": "turn 2 claude" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 2");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &t2.expect("t2"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("claude turn 2 ok");
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-switch"),
        (None, None, 2),
        "switching from agy to claude must pre-clear stale token and not persist unresumable token"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&switch_logs);
}

#[tokio::test]
async fn b01_b02_preclear_nulls_db_before_spawn_rotates_on_done_and_clears_on_fail_or_cancel() {
    let probe = std::env::temp_dir().join(format!("b01-b02-{}", uuid::Uuid::new_v4()));
    let logs = probe.join("logs");
    fs::create_dir_all(&logs).expect("create logs dir");
    let started_flag = probe.join("started");
    let release_flag = probe.join("release");

    let harness = DirectHarness::new(
        "b01-harness",
        "agy",
        &mock_acp_script(
            &logs,
            "normal",
            "sess-b01",
            Some((&started_flag, &release_flag)),
            &[],
        ),
    );

    let (_, turn1) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-1", "content": "first message" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare turn 1");
    let turn1 = turn1.expect("turn 1");

    let rt1 = harness.runtime.clone();
    let sem1 = Arc::clone(&harness.semaphore);
    let h1 =
        tokio::spawn(async move { run_bot_turn_with_semaphore(&rt1, &turn1, None, sem1).await });

    let s1 = PathBuf::from(format!("{}-1", started_flag.display()));
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !s1.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(s1.exists(), "provider 1 should have started");

    let (tok_during_1, hash_during_1, epoch_during_1) =
        read_resume_slot(&harness.db, "bot-1", "conv-1");
    assert_eq!(tok_during_1, None);
    assert_eq!(hash_during_1, None);
    assert_eq!(epoch_during_1, 1);

    fs::write(format!("{}-1", release_flag.display()), "").expect("release 1");
    let res1 = h1.await.expect("join 1").expect("turn 1 ok");
    assert_eq!(res1, "acp-reply-1");

    let (tok_after_1, hash_after_1, epoch_after_1) =
        read_resume_slot(&harness.db, "bot-1", "conv-1");
    assert_eq!(tok_after_1.as_deref(), Some("sess-b01-1"));
    assert!(hash_after_1.is_some());
    assert_eq!(epoch_after_1, 1);

    let (_, turn2) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-1", "content": "second message" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare turn 2");
    let turn2 = turn2.expect("turn 2");

    let rt2 = harness.runtime.clone();
    let sem2 = Arc::clone(&harness.semaphore);
    let h2 =
        tokio::spawn(async move { run_bot_turn_with_semaphore(&rt2, &turn2, None, sem2).await });

    let s2 = PathBuf::from(format!("{}-2", started_flag.display()));
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !s2.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(s2.exists(), "provider 2 should have started");

    let (tok_during_2, hash_during_2, epoch_during_2) =
        read_resume_slot(&harness.db, "bot-1", "conv-1");
    assert_eq!(tok_during_2, None, "Txn P must null token BEFORE spawn");
    assert_eq!(hash_during_2, None);
    assert_eq!(epoch_during_2, 2);

    fs::write(format!("{}-2", release_flag.display()), "").expect("release 2");
    let res2 = h2.await.expect("join 2").expect("turn 2 ok");
    assert_eq!(res2, "acp-reply-2");

    let rpc2 = fs::read_to_string(logs.join("rpc-2.jsonl")).expect("read rpc 2");
    assert!(
        rpc2.contains(r#""method":"session/resume""#)
            && rpc2.contains(r#""sessionId":"sess-b01-1""#),
        "turn 2 must resume turn 1 token: {rpc2}"
    );

    let (tok_after_2, _, epoch_after_2) = read_resume_slot(&harness.db, "bot-1", "conv-1");
    assert_eq!(tok_after_2.as_deref(), Some("sess-b01-2"));
    assert_eq!(epoch_after_2, 2);

    harness.set_script(&mock_acp_script(
        &logs,
        "fail_prompt",
        "sess-fail",
        None,
        &[],
    ));
    let (_, turn3) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-1", "content": "failing turn" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare turn 3");
    let turn3 = turn3.expect("turn 3");
    let err3 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &turn3,
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect_err("turn 3 must fail");
    assert_ne!(err3.0, "session_not_found");
    let (tok_after_fail, hash_after_fail, epoch_after_fail) =
        read_resume_slot(&harness.db, "bot-1", "conv-1");
    assert_eq!(tok_after_fail, None, "failed turn must leave token NULL");
    assert_eq!(hash_after_fail, None);
    assert_eq!(epoch_after_fail, 3);

    harness.set_script(&mock_acp_script(
        &logs,
        "normal",
        "sess-reseeded",
        None,
        &[],
    ));
    let (_, turn4) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-1", "content": "post-fail reseed" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare turn 4");
    let turn4 = turn4.expect("turn 4");
    let res4 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &turn4,
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("turn 4 ok");
    assert_eq!(res4, "acp-reply-4");
    let rpc4 = fs::read_to_string(logs.join("rpc-4.jsonl")).expect("read rpc 4");
    assert!(
        !rpc4.contains(r#""method":"session/resume""#),
        "reseed turn must use session/new, not session/resume: {rpc4}"
    );
    assert!(
        rpc4.contains("[Previous Conversation Handoff]"),
        "reseed turn must include handoff: {rpc4}"
    );
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-1")
            .0
            .as_deref(),
        Some("sess-reseeded-4")
    );

    harness.set_script(&mock_acp_script(
        &logs,
        "hang_prompt",
        "sess-cancel",
        None,
        &[],
    ));
    let (_, turn5) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-1", "content": "cancelled turn" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare turn 5");
    let turn5 = turn5.expect("turn 5");
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    let rt5 = harness.runtime.clone();
    let sem5 = Arc::clone(&harness.semaphore);
    let h5 = tokio::spawn(async move {
        run_bot_turn_with_semaphore(&rt5, &turn5, Some(&mut cancel_rx), sem5).await
    });
    tokio::time::sleep(Duration::from_millis(120)).await;
    let _ = cancel_tx.send(());
    let err5 = h5.await.expect("join 5").expect_err("turn 5 cancelled");
    assert_eq!(err5.0, "turn_cancelled");
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-1").0,
        None,
        "cancelled turn must leave token NULL"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&probe);
}

#[tokio::test]
async fn b03_done_conflict_prevents_resume_rotation_in_runner() {
    let probe = std::env::temp_dir().join(format!("b03-probe-{}", uuid::Uuid::new_v4()));
    let logs = probe.join("logs");
    fs::create_dir_all(&logs).expect("create logs");
    let started = probe.join("started");
    let release = probe.join("release");
    let harness = DirectHarness::new(
        "b03-harness",
        "agy",
        &mock_acp_script(
            &logs,
            "normal",
            "must-not-persist",
            Some((&started, &release)),
            &[],
        ),
    );
    let (prep, turn) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-b03", "content": "hello" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare");
    let assistant_id = prep["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant id")
        .to_string();
    let turn = turn.expect("turn");

    let rt = harness.runtime.clone();
    let sem = Arc::clone(&harness.semaphore);
    let handle =
        tokio::spawn(async move { run_bot_turn_with_semaphore(&rt, &turn, None, sem).await });

    let s1 = PathBuf::from(format!("{}-1", started.display()));
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !s1.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(s1.exists());

    harness
        .db
        .update_bot_chat_message_content_with_phase(
            &assistant_id,
            "실행 실패 · externally closed",
            BotMessagePhase::Failed,
        )
        .expect("mark failed externally");
    fs::write(format!("{}-1", release.display()), "").expect("release");

    let err = handle
        .await
        .expect("join")
        .expect_err("done must fail on phase conflict");
    assert_eq!(err.0, "bot_message_phase_conflict");
    let (tok, hash, epoch) = read_resume_slot(&harness.db, "bot-1", "conv-b03");
    assert_eq!(tok, None);
    assert_eq!(hash, None);
    assert_eq!(epoch, 1);

    harness.cleanup();
    let _ = fs::remove_dir_all(&probe);
}

#[test]
fn b05_all_ten_binding_fields_individually_change_hash() {
    let base_dir = Path::new("/tmp/af-binding-base");
    let alt_dir = Path::new("/tmp/af-binding-alt");
    let base_args: [&str; 2] = ["--flag-a", "--flag-b"];
    let alt_args: [&str; 2] = ["--flag-a", "--flag-c"];

    let base_att_dir = Path::new("/tmp/af-binding-att");
    let base = BotResumeBindingInput {
        provider: "claude",
        account: Some("acct-1"),
        model: Some("claude-sonnet-4-6"),
        effort: Some("high"),
        project_dir: base_dir,
        isolation: IsolationScope::Bot,
        isolation_args: &base_args,
        permission: ResolvedPermission::for_bot(ToolProfile::ReadOnlyExplorer),
        write_mode: af_desk_server::providers::BotWriteMode::ReadOnly,
        attachments_dir: None,
        afdesk_ro_enabled: false,
        instructions: Some("You are a concise researcher."),
        execution_mode: "single_pass",
        through_seq: 2,
    };
    let baseline = compute_bot_resume_binding_hash(&base);
    assert_eq!(baseline.len(), 64);

    let default_model_a = compute_bot_resume_binding_hash(&BotResumeBindingInput {
        model: None,
        ..base.clone()
    });
    let default_model_b = compute_bot_resume_binding_hash(&BotResumeBindingInput {
        model: Some("DEFAULT"),
        ..base.clone()
    });
    assert_eq!(default_model_a, default_model_b);

    let effort_upper = compute_bot_resume_binding_hash(&BotResumeBindingInput {
        effort: Some("HIGH"),
        ..base.clone()
    });
    assert_eq!(baseline, effort_upper);

    let mutations: [(&str, BotResumeBindingInput<'_>); 13] = [
        (
            "provider",
            BotResumeBindingInput {
                provider: "codex",
                ..base.clone()
            },
        ),
        (
            "account",
            BotResumeBindingInput {
                account: Some("acct-2"),
                ..base.clone()
            },
        ),
        (
            "model",
            BotResumeBindingInput {
                model: Some("claude-opus-4-6"),
                ..base.clone()
            },
        ),
        (
            "effort",
            BotResumeBindingInput {
                effort: Some("low"),
                ..base.clone()
            },
        ),
        (
            "project_dir",
            BotResumeBindingInput {
                project_dir: alt_dir,
                ..base.clone()
            },
        ),
        (
            "isolation",
            BotResumeBindingInput {
                isolation_args: &alt_args,
                ..base.clone()
            },
        ),
        (
            "permission",
            BotResumeBindingInput {
                permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
                ..base.clone()
            },
        ),
        (
            "instructions",
            BotResumeBindingInput {
                instructions: Some("You are a strict auditor."),
                ..base.clone()
            },
        ),
        (
            "execution_mode",
            BotResumeBindingInput {
                execution_mode: "rewrite_and_execute",
                ..base.clone()
            },
        ),
        (
            "through_seq",
            BotResumeBindingInput {
                through_seq: 4,
                ..base.clone()
            },
        ),
        (
            "write_mode",
            BotResumeBindingInput {
                write_mode: af_desk_server::providers::BotWriteMode::WorkspaceWrite,
                ..base.clone()
            },
        ),
        (
            "attachments_dir",
            BotResumeBindingInput {
                attachments_dir: Some(base_att_dir),
                ..base.clone()
            },
        ),
        (
            "afdesk_ro_enabled",
            BotResumeBindingInput {
                afdesk_ro_enabled: true,
                ..base.clone()
            },
        ),
    ];

    for (field, mutated) in mutations {
        let changed = compute_bot_resume_binding_hash(&mutated);
        assert_ne!(
            changed, baseline,
            "mutating binding field '{field}' must change resume_binding_hash"
        );
    }
}

#[tokio::test]
async fn b05_e2e_instruction_change_forces_clean_reseed() {
    let logs = std::env::temp_dir().join(format!("b05-e2e-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create logs");
    let harness = DirectHarness::new(
        "b05-harness",
        "agy",
        &mock_acp_script(&logs, "normal", "sess-b05", None, &[]),
    );

    let (_, turn1) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-b05", "content": "turn one" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare 1");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &turn1.expect("turn 1"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("turn 1 ok");
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-b05")
            .0
            .as_deref(),
        Some("sess-b05-1")
    );

    harness
        .db
        .update_bot(
            "bot-1",
            &json!({ "instructionsMd": "Updated strict role instructions." }),
        )
        .expect("update bot instructions");

    let (_, turn2) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-b05", "content": "turn two" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare 2");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &turn2.expect("turn 2"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("turn 2 ok");

    let rpc2 = fs::read_to_string(logs.join("rpc-2.jsonl")).expect("read rpc 2");
    assert!(
        !rpc2.contains(r#""method":"session/resume""#),
        "instruction change must drop resume token and reseed: {rpc2}"
    );
    assert!(
        rpc2.contains("[Previous Conversation Handoff]"),
        "reseeded turn must pass handoff context: {rpc2}"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&logs);
}

#[test]
fn b06_threshold_boundary_table_uses_gte_and_three_quarters_of_window() {
    let cases = [
        (200_000, 149_999, false),
        (200_000, 150_000, true),
        (180_000, 135_000, true),
        (128_000, 95_999, false),
        (128_000, 96_000, true),
        (1_000_000, 749_999, false),
        (1_000_000, 750_000, true),
        (
            model_context_window_for_id(Some("unknown-model")),
            150_000,
            true,
        ),
        (200_000, 0, false),
    ];
    assert_eq!(
        model_context_window_for_id(Some("claude-opus-5-5[1m]")),
        1_000_000
    );
    assert_eq!(
        model_context_window_for_id(Some("claude-sonnet-4-6-1m")),
        1_000_000
    );
    assert_eq!(
        model_context_window_for_id(Some("gemini-4-neon")),
        1_000_000
    );
    assert_eq!(
        model_context_window_for_id(Some("claude-opus-5-5")),
        200_000
    );
    assert_eq!(model_context_window_for_id(Some("unknown-model")), 200_000);
    for (window, tokens, expected_reseed) in cases {
        assert_eq!(
            should_reseed_bot_resume(tokens, window),
            expected_reseed,
            "window={window}, tokens={tokens}"
        );
    }

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-b06",
        "displayName": "Boundary Bot",
        "role": "researcher"
    }))
    .expect("create bot");
    let turn = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-b06",
            &json!({ "conversationId": "conv-b06", "content": "msg" }),
            Some("ok"),
        )
        .expect("turn");
    let before_seq = turn["assistantMessage"]["seq"].as_i64().expect("seq") + 1;

    let dec_below = resolve_bot_resume_decision(
        &db,
        &BotResumeDecisionInput {
            bot_id: "bot-b06",
            conversation_id: "conv-b06",
            before_seq,
            incoming_resume_token: Some("tok-1"),
            last_input_tokens: 149_999,
            model_context_window: 200_000,
            estop_active: false,
        },
    )
    .expect("decision below");
    assert_eq!(dec_below.effective_resume_token.as_deref(), Some("tok-1"));
    assert!(!dec_below.reseeded);

    let dec_at = resolve_bot_resume_decision(
        &db,
        &BotResumeDecisionInput {
            bot_id: "bot-b06",
            conversation_id: "conv-b06",
            before_seq,
            incoming_resume_token: Some("tok-1"),
            last_input_tokens: 150_000,
            model_context_window: 200_000,
            estop_active: false,
        },
    )
    .expect("decision at");
    assert_eq!(dec_at.effective_resume_token, None);
    assert!(dec_at.reseeded);
}

#[tokio::test]
async fn b06_e2e_threshold_at_exact_150k_drops_resume_and_reseeds() {
    let logs = std::env::temp_dir().join(format!("b06-e2e-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create logs");
    let harness = DirectHarness::new(
        "b06-harness",
        "agy",
        &mock_acp_script(
            &logs,
            "normal",
            "sess-150k",
            None,
            &[(1, 149_999), (2, 150_000), (3, 100)],
        ),
    );

    for (idx, prompt) in ["turn 1", "turn 2", "turn 3"].iter().enumerate() {
        let (_, turn) = prepare_bot_chat_turn_with_registry(
            &harness.db,
            "bot-1",
            &json!({ "conversationId": "conv-150k", "content": prompt }),
            BotChatOrigin::Direct,
            Arc::clone(&harness.registry),
        )
        .expect("prepare");
        run_bot_turn_with_semaphore(
            &harness.runtime,
            &turn.expect("turn"),
            None,
            Arc::clone(&harness.semaphore),
        )
        .await
        .unwrap_or_else(|e| panic!("turn {} failed: {e:?}", idx + 1));
    }

    let rpc2 = fs::read_to_string(logs.join("rpc-2.jsonl")).expect("rpc 2");
    assert!(
        rpc2.contains(r#""method":"session/resume""#)
            && rpc2.contains(r#""sessionId":"sess-150k-1""#),
        "149_999 tokens must resume: {rpc2}"
    );
    let rpc3 = fs::read_to_string(logs.join("rpc-3.jsonl")).expect("rpc 3");
    assert!(
        !rpc3.contains(r#""method":"session/resume""#),
        "150_000 tokens must trigger >= reseed: {rpc3}"
    );
    assert!(
        rpc3.contains("[Previous Conversation Handoff]"),
        "reseeded turn 3 must include handoff: {rpc3}"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&logs);
}

#[tokio::test]
async fn b07_concurrent_turns_execute_strictly_in_user_seq_order_and_chain_resume_token() {
    let probe = std::env::temp_dir().join(format!("b07-probe-{}", uuid::Uuid::new_v4()));
    let logs = probe.join("logs");
    fs::create_dir_all(&logs).expect("create logs");
    let started = probe.join("started");
    let release = probe.join("release");
    let harness = DirectHarness::new(
        "b07-harness",
        "agy",
        &mock_acp_script(
            &logs,
            "gate_first_only",
            "sess-ord",
            Some((&started, &release)),
            &[],
        ),
    );

    let (p1, t1) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-ord", "content": "FIRST_PROMPT" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare 1");
    let (p2, t2) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-ord", "content": "SECOND_PROMPT" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prepare 2");
    assert!(
        p1["userMessage"]["seq"].as_i64().expect("seq1")
            < p2["userMessage"]["seq"].as_i64().expect("seq2")
    );

    let rt1 = harness.runtime.clone();
    let sem1 = Arc::clone(&harness.semaphore);
    let t1 = t1.expect("t1");
    let h1 = tokio::spawn(async move { run_bot_turn_with_semaphore(&rt1, &t1, None, sem1).await });

    let s1 = PathBuf::from(format!("{}-1", started.display()));
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !s1.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(s1.exists());

    let rt2 = harness.runtime.clone();
    let sem2 = Arc::clone(&harness.semaphore);
    let t2 = t2.expect("t2");
    let h2 = tokio::spawn(async move { run_bot_turn_with_semaphore(&rt2, &t2, None, sem2).await });

    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        fs::read_to_string(logs.join("count")).expect("count"),
        "1",
        "turn 2 must wait behind turn 1 in TurnOrderRegistry"
    );

    fs::write(format!("{}-1", release.display()), "").expect("release 1");
    assert_eq!(h1.await.expect("join 1").expect("ok 1"), "acp-reply-1");
    assert_eq!(h2.await.expect("join 2").expect("ok 2"), "acp-reply-2");

    let lines: Vec<String> = fs::read_to_string(logs.join("order.log"))
        .expect("order log")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("FIRST_PROMPT"), "{lines:?}");
    assert!(lines[1].contains("SECOND_PROMPT"), "{lines:?}");

    let rpc2 = fs::read_to_string(logs.join("rpc-2.jsonl")).expect("rpc 2");
    assert!(
        rpc2.contains(r#""method":"session/resume""#)
            && rpc2.contains(r#""sessionId":"sess-ord-1""#),
        "serialized turn 2 must resume turn 1's rotated token: {rpc2}"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&probe);
}

#[test]
fn b08_b09_b10_b12_b14_evidence_side_effects_tokens_and_retry_gate_contract() {
    use af_desk_server::providers::codex::session_not_found_class_b;

    assert!(CLAUDE_SESSION_NOT_FOUND_SIGNATURES.is_empty());
    assert!(!CODEX_SESSION_NOT_FOUND_SIGNATURES.is_empty());

    assert_eq!(
        classify_one_shot_session_not_found_code(
            SupportedProvider::Claude,
            "cli_error",
            "",
            "failed to resume session abc",
            true,
            CLAUDE_SESSION_NOT_FOUND_SIGNATURES,
        ),
        None
    );
    assert_eq!(
        classify_one_shot_session_not_found_code(
            SupportedProvider::Codex,
            "cli_exit_nonzero",
            "",
            "failed to resume",
            true,
            CODEX_SESSION_NOT_FOUND_SIGNATURES,
        ),
        None
    );
    assert!(matches!(
        classify_one_shot_session_not_found_code(
            SupportedProvider::Codex,
            "cli_exit_nonzero",
            "",
            "Error: thread/resume: thread/resume failed: no rollout found for thread id 00000000-0000-7000-8000-000000000000 (code -32600)",
            true,
            CODEX_SESSION_NOT_FOUND_SIGNATURES,
        ),
        Some(ProviderError::SessionNotFound {
            provider: "codex",
            ..
        })
    ));
    assert!(!session_not_found_class_b::matches_with_class_b_flag(
        "",
        "Error: thread/resume: thread/resume failed: no rollout found for thread id 00000000-0000-7000-8000-000000000000 (code -32600)",
        CODEX_SESSION_NOT_FOUND_SIGNATURES,
        true,
    ));

    let exact_sig = ["EXACT_SESSION_MISSING_CODE"];
    assert_eq!(
        classify_one_shot_session_not_found_code(
            SupportedProvider::Claude,
            "cli_error",
            "",
            "prefix EXACT_SESSION_MISSING_CODE suffix",
            true,
            &exact_sig,
        ),
        None,
        "substring match must NEVER classify as SessionNotFound"
    );
    assert!(matches!(
        classify_one_shot_session_not_found_code(
            SupportedProvider::Claude,
            "cli_error",
            "",
            "EXACT_SESSION_MISSING_CODE",
            true,
            &exact_sig,
        ),
        Some(ProviderError::SessionNotFound {
            provider: "claude",
            ..
        })
    ));
    assert_eq!(
        classify_one_shot_session_not_found_code(
            SupportedProvider::Claude,
            "usage_limit_reached",
            "",
            "EXACT_SESSION_MISSING_CODE",
            true,
            &exact_sig,
        ),
        None,
        "rate limit must never become SessionNotFound"
    );
    assert_eq!(
        classify_one_shot_session_not_found_code(
            SupportedProvider::Claude,
            "cli_error",
            "",
            "EXACT_SESSION_MISSING_CODE",
            false,
            &exact_sig,
        ),
        None,
        "non-resume turn must never become SessionNotFound"
    );

    let snf = ProviderError::SessionNotFound {
        provider: "agy",
        detail: "session not found".to_string(),
    };
    let clean = TurnExecutionEvidence::for_turn(true);
    assert!(clean.is_side_effect_free());
    assert!(should_retry_bot_session_not_found(
        &clean, &snf, false, false, 0
    ));
    assert!(!should_retry_bot_session_not_found(
        &clean, &snf, false, false, 1
    ));
    assert!(!should_retry_bot_session_not_found(
        &clean, &snf, true, false, 0
    ));
    assert!(!should_retry_bot_session_not_found(
        &clean, &snf, false, true, 0
    ));
    assert!(!should_retry_bot_session_not_found(
        &TurnExecutionEvidence::for_turn(false),
        &snf,
        false,
        false,
        0
    ));
    assert!(!should_retry_bot_session_not_found(
        &clean,
        &ProviderError::Unsupported {
            raw: "other".to_string()
        },
        false,
        false,
        0
    ));

    let token_cases: [(&str, CliUsageSnapshot); 5] = [
        (
            "input_tokens",
            CliUsageSnapshot {
                input_tokens: 1,
                ..Default::default()
            },
        ),
        (
            "output_tokens",
            CliUsageSnapshot {
                output_tokens: 1,
                ..Default::default()
            },
        ),
        (
            "cache_read_tokens",
            CliUsageSnapshot {
                cache_read_tokens: 1,
                ..Default::default()
            },
        ),
        (
            "cache_write_tokens",
            CliUsageSnapshot {
                cache_write_tokens: 1,
                ..Default::default()
            },
        ),
        (
            "reasoning_tokens",
            CliUsageSnapshot {
                reasoning_tokens: 1,
                ..Default::default()
            },
        ),
    ];
    for (label, usage) in token_cases {
        let mut ev = TurnExecutionEvidence::for_turn(true);
        ev.absorb_usage(&usage);
        assert!(
            !ev.is_side_effect_free(),
            "non-zero {label} must mark evidence non-side-effect-free"
        );
        assert!(
            !should_retry_bot_session_not_found(&ev, &snf, false, false, 0),
            "non-zero {label} must block retry"
        );
    }

    let mut claude_unregistered = TurnExecutionEvidence::for_turn(true);
    observe_stream_value_evidence(
        StreamDialect::ClaudeStreamJson,
        &json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "t1",
                    "name": "mcp__unregistered_custom_tool",
                    "input": {}
                }]
            }
        }),
        &mut claude_unregistered,
    );
    assert_eq!(claude_unregistered.tool_use_count, 1);
    assert!(!claude_unregistered.is_side_effect_free());
    assert!(!should_retry_bot_session_not_found(
        &claude_unregistered,
        &snf,
        false,
        false,
        0
    ));

    let mut claude_unknown_block = TurnExecutionEvidence::for_turn(true);
    observe_stream_value_evidence(
        StreamDialect::ClaudeStreamJson,
        &json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "future_side_effect_block",
                    "payload": {}
                }]
            }
        }),
        &mut claude_unknown_block,
    );
    assert_eq!(claude_unknown_block.unknown_tool_or_block_count, 1);
    assert!(!claude_unknown_block.is_side_effect_free());

    let mut codex_unknown_item = TurnExecutionEvidence::for_turn(true);
    observe_stream_value_evidence(
        StreamDialect::CodexJsonl,
        &json!({
            "type": "item.completed",
            "item": {
                "type": "unrecognized_codex_tool_kind",
                "id": "i1"
            }
        }),
        &mut codex_unknown_item,
    );
    assert_eq!(codex_unknown_item.unknown_tool_or_block_count, 1);
    assert!(!codex_unknown_item.is_side_effect_free());
}

#[tokio::test]
async fn b08_b11_b14_acp_session_not_found_safe_retry_once_and_blocks_on_tool_or_permission() {
    let logs = std::env::temp_dir().join(format!("b08-acp-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create logs");
    let harness = DirectHarness::new(
        "b08-acp",
        "agy",
        &mock_acp_script(&logs, "normal", "acp-sess", None, &[]),
    );

    let (_, t1) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-acp", "content": "turn 1" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 1");
    let r1 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &t1.expect("t1"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("acp turn 1 ok");
    assert_eq!(r1, "acp-reply-1");
    let (tok1, _, epoch1) = read_resume_slot(&harness.db, "bot-1", "conv-acp");
    assert_eq!(tok1.as_deref(), Some("acp-sess-1"));
    assert_eq!(epoch1, 1);

    harness.set_script(&mock_acp_script(
        &logs,
        "snf_clean_then_ok",
        "acp-sess",
        None,
        &[],
    ));
    let (_, t2) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-acp", "content": "turn 2 snf retry" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 2");
    let r2 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &t2.expect("t2"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("clean snf must retry once and succeed");
    assert_eq!(r2, "acp-reply-3");
    assert_eq!(
        fs::read_to_string(logs.join("count")).expect("count"),
        "3",
        "attempt 0 (call 2) + single retry (call 3)"
    );
    let rpc3 = fs::read_to_string(logs.join("rpc-3.jsonl")).expect("rpc 3");
    assert!(
        rpc3.contains("[Previous Conversation Handoff]"),
        "retry must include handoff: {rpc3}"
    );
    let (tok2, _, epoch2) = read_resume_slot(&harness.db, "bot-1", "conv-acp");
    assert_eq!(tok2.as_deref(), Some("acp-sess-3"));
    assert_eq!(epoch2, 2);

    harness.set_script(&mock_acp_script(
        &logs,
        "snf_with_tool_call",
        "acp-sess",
        None,
        &[],
    ));
    let (_, t3) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-acp", "content": "turn 3 tool blocks retry" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 3");
    let err3 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &t3.expect("t3"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect_err("ACP tool_call evidence must block retry");
    assert_eq!(err3.0, "session_not_found");
    assert_eq!(
        fs::read_to_string(logs.join("count")).expect("count"),
        "4",
        "no retry spawn when tool_call occurred"
    );
    assert_eq!(read_resume_slot(&harness.db, "bot-1", "conv-acp").0, None);

    harness.set_script(&mock_acp_script(&logs, "normal", "acp-sess", None, &[]));
    let (_, t4) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-acp", "content": "turn 4 reseed" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 4");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &t4.expect("t4"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("turn 4 ok");

    harness.set_script(&mock_acp_script(
        &logs,
        "snf_with_permission",
        "acp-sess",
        None,
        &[],
    ));
    let (_, t5) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-acp", "content": "turn 5 perm blocks retry" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 5");
    let err5 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &t5.expect("t5"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect_err("ACP permission request evidence must block retry");
    assert_eq!(err5.0, "session_not_found");
    assert_eq!(
        fs::read_to_string(logs.join("count")).expect("count"),
        "6",
        "no retry spawn when session/request_permission occurred"
    );

    harness.set_script(&mock_acp_script(&logs, "normal", "acp-sess", None, &[]));
    let (_, t6) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-acp", "content": "turn 6 reseed" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 6");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &t6.expect("t6"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("turn 6 ok");

    harness.set_script(&mock_acp_script(
        &logs,
        "snf_always_fail_second",
        "acp-sess",
        None,
        &[],
    ));
    let (_, t7) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-acp", "content": "turn 7 cap retries at 1" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 7");
    let _err7 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &t7.expect("t7"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect_err("second attempt failure must not retry a second time");
    assert_eq!(
        fs::read_to_string(logs.join("count")).expect("count"),
        "9",
        "attempt 0 (call 8) + single retry (call 9), never a 3rd call"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&logs);
}

#[tokio::test]
async fn b13_e2e_estop_before_preclear_keeps_slot_untouched_and_never_spawns_provider() {
    let logs = std::env::temp_dir().join(format!("b13-e2e-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create logs");
    let harness = DirectHarness::new(
        "b13-harness",
        "agy",
        &mock_acp_script(&logs, "normal", "sess-b13", None, &[]),
    );

    let (_, t1) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-b13", "content": "turn 1" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 1");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &t1.expect("t1"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("turn 1 ok");
    let (tok_before, hash_before, epoch_before) =
        read_resume_slot(&harness.db, "bot-1", "conv-b13");
    assert_eq!(tok_before.as_deref(), Some("sess-b13-1"));
    assert_eq!(epoch_before, 1);

    let (_, t2) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-b13", "content": "turn 2 estopped" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 2");
    harness.db.set_estop(true).expect("enable estop");

    let err2 = run_bot_turn_with_semaphore(
        &harness.runtime,
        &t2.expect("t2"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect_err("estop must reject turn");
    assert_eq!(err2.0, "estop_active");
    assert_eq!(
        fs::read_to_string(logs.join("count")).expect("count"),
        "1",
        "provider must not be spawned when estop is active"
    );
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-b13"),
        (tok_before, hash_before, epoch_before),
        "estop before preclear must not clear resume_token or bump resume_epoch"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&logs);
}

#[tokio::test]
async fn b13_e2e_estop_after_preclear_blocks_retry_spawn_and_stderr_never_leaks_token() {
    let logs = std::env::temp_dir().join(format!("b13-retry-estop-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&logs).expect("create logs");
    let harness = DirectHarness::new(
        "b13-retry",
        "agy",
        &mock_acp_script(&logs, "normal", "acp-sess", None, &[]),
    );

    let (_, t1) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-b13-retry", "content": "turn 1" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 1");
    run_bot_turn_with_semaphore(
        &harness.runtime,
        &t1.expect("t1"),
        None,
        Arc::clone(&harness.semaphore),
    )
    .await
    .expect("turn 1 ok");
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-b13-retry")
            .0
            .as_deref(),
        Some("acp-sess-1")
    );

    let pause_flag = logs.join("resume-paused");
    let release_flag = logs.join("resume-release");
    let gated_snf = format!(
        r#"#!/usr/bin/env python3
import json, os, sys, time

log_dir = {log_dir:?}
pause_flag = {pause_flag:?}
release_flag = {release_flag:?}
count_path = os.path.join(log_dir, "count")
n = int(open(count_path).read()) + 1 if os.path.exists(count_path) else 1
open(count_path, "w").write(str(n))

def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    if "method" not in msg:
        continue
    mid = msg.get("id")
    method = msg["method"]
    if method == "initialize":
        emit({{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True,"sessionCapabilities":{{"resume":{{}},"close":{{}}}}}}}}}})
    elif method == "session/resume":
        open(pause_flag, "w").write("1")
        for _ in range(200):
            if os.path.exists(release_flag):
                break
            time.sleep(0.02)
        emit({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32002,"message":"session acp-sess-1 not found"}}}})
    elif method == "session/close":
        emit({{"jsonrpc":"2.0","id":mid,"result":{{}}}})
"#,
        log_dir = logs.to_string_lossy(),
        pause_flag = pause_flag.to_string_lossy(),
        release_flag = release_flag.to_string_lossy(),
    );
    harness.set_script(&gated_snf);

    let (_, t2) = prepare_bot_chat_turn_with_registry(
        &harness.db,
        "bot-1",
        &json!({ "conversationId": "conv-b13-retry", "content": "turn 2 estop mid-resume" }),
        BotChatOrigin::Direct,
        Arc::clone(&harness.registry),
    )
    .expect("prep 2");
    let t2 = t2.expect("t2");
    let rt2 = harness.runtime.clone();
    let sem2 = Arc::clone(&harness.semaphore);
    let h2 = tokio::spawn(async move { run_bot_turn_with_semaphore(&rt2, &t2, None, sem2).await });

    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !pause_flag.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(pause_flag.exists(), "attempt 0 should reach session/resume");

    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-b13-retry").0,
        None,
        "Txn P already cleared token before attempt 0"
    );
    harness
        .db
        .set_estop(true)
        .expect("enable estop before retry");
    fs::write(&release_flag, "").expect("release");

    let err2 = h2
        .await
        .expect("join 2")
        .expect_err("estop must block retry");
    assert!(
        matches!(err2.0.as_str(), "estop_active" | "session_not_found"),
        "unexpected error code: {err2:?}"
    );
    assert_eq!(
        fs::read_to_string(logs.join("count")).expect("count"),
        "2",
        "estop_blocks_spawn must refuse retry spawn (total 2 calls, not 3)"
    );
    assert_eq!(
        read_resume_slot(&harness.db, "bot-1", "conv-b13-retry").0,
        None
    );

    let saved_msgs = serde_json::to_string(
        &harness
            .db
            .list_bot_chat_messages("bot-1", Some("conv-b13-retry"))
            .expect("list messages"),
    )
    .expect("serialize");
    assert!(
        !saved_msgs.contains("acp-sess-1"),
        "stderr/rpc session token must never leak into saved messages: {saved_msgs}"
    );

    harness.cleanup();
    let _ = fs::remove_dir_all(&logs);
}

struct ServerFixture {
    server: RunningServer,
    root: PathBuf,
}

impl ServerFixture {
    async fn start_with_script(root: PathBuf, script: &str) -> Self {
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock home");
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
                data_dir: Some(data_dir),
                web_dir: None,
                migrations_dir: Some(migrations_dir()),
                version: "resume-e2e-test".to_string(),
                instance_id: "resume-e2e-test".to_string(),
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
        Self { server, root }
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value, String) {
        self.request_with_token(TOKEN, method, path, body).await
    }

    async fn request_with_token(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value, String) {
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
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if !token.is_empty() {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let req = builder.body(Full::new(payload)).expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let text = String::from_utf8_lossy(&raw).into_owned();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        (status, parsed, text)
    }

    async fn connect_ws(&self) -> TestSocket {
        let url = format!("ws://127.0.0.1:{}/ws", self.server.port());
        let mut req = url.into_client_request().expect("ws req");
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {TOKEN}").parse().expect("auth header"),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("connect ws");
        let _ = tokio::time::timeout(TIMEOUT, ws.next()).await;
        ws
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }

    async fn stop(self) -> PathBuf {
        let db = Arc::downgrade(self.server.state().db.as_ref().expect("server db"));
        self.server.shutdown().await;
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while db.strong_count() > 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "desk db handles still open after shutdown: {}",
                db.strong_count()
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        self.root
    }
}

#[tokio::test]
async fn g6a_e2e_http_and_ws_never_expose_resume_token_hash_or_epoch() {
    let root = std::env::temp_dir().join(format!("g6a-e2e-{}", uuid::Uuid::new_v4()));
    let logs = root.join("logs");
    fs::create_dir_all(&logs).expect("create logs");
    let sentinel = "secret-session-sentinel-xyz987654";
    let fixture = ServerFixture::start_with_script(
        root.clone(),
        &mock_acp_script(&logs, "normal", sentinel, None, &[]),
    )
    .await;

    let (st, created, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-g6a-e2e",
                "slug": "bot-g6a-e2e",
                "displayName": "Zero Exposure Bot",
                "role": "researcher",
                "executionMode": "single_pass",
                "writeMode": "workspace_write"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st_patch, patched, _) = fixture
        .request(
            Method::PATCH,
            "/api/bots/bot-g6a-e2e",
            json!({ "agentHarness": "agy" }),
        )
        .await;
    assert_eq!(st_patch, StatusCode::OK, "{patched}");

    let mut ws = fixture.connect_ws().await;
    let mut ws_frames = Vec::new();

    for prompt in ["hello 1", "hello 2"] {
        let (st, sent, raw_post) = fixture
            .request(
                Method::POST,
                "/api/bots/bot-g6a-e2e/messages",
                json!({ "conversationId": "conv-g6a", "content": prompt }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{sent}");
        let assistant_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant id")
            .to_string();
        assert_no_resume_leak(&raw_post, sentinel);

        let deadline = tokio::time::Instant::now() + TIMEOUT;
        let mut saw_done = false;
        while tokio::time::Instant::now() < deadline && !saw_done {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Ok(Some(Ok(Message::Text(text)))) =
                tokio::time::timeout(remaining, ws.next()).await
            else {
                break;
            };
            ws_frames.push(text.to_string());
            let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let events: Vec<&Value> = if frame["type"] == "events" {
                frame["events"]
                    .as_array()
                    .map(|a| a.iter().collect())
                    .unwrap_or_default()
            } else {
                vec![&frame]
            };
            for ev in events {
                let payload = if ev.get("payload").is_some() {
                    &ev["payload"]
                } else {
                    ev
                };
                if payload["messageId"].as_str() == Some(assistant_id.as_str())
                    && payload["phase"].as_str() == Some("done")
                {
                    saw_done = true;
                }
            }
        }
        assert!(saw_done, "turn must reach done over WS");
    }

    let rpc2 = fs::read_to_string(logs.join("rpc-2.jsonl")).expect("rpc 2");
    assert!(
        rpc2.contains(r#""method":"session/resume""#)
            && rpc2.contains(&format!(r#""sessionId":"{sentinel}-1""#)),
        "turn 2 must actually resume stored ACP token over full HTTP server flow: {rpc2}"
    );

    let (st_leg, _, raw_leg) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-g6a-e2e/messages?conversationId=conv-g6a",
            Value::Null,
        )
        .await;
    assert_eq!(st_leg, StatusCode::OK);
    let (st_page, _, raw_page) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-g6a-e2e/messages?conversationId=conv-g6a&limit=20",
            Value::Null,
        )
        .await;
    assert_eq!(st_page, StatusCode::OK);
    let (st_bot, _, raw_bot) = fixture
        .request(Method::GET, "/api/bots/bot-g6a-e2e", Value::Null)
        .await;
    assert_eq!(st_bot, StatusCode::OK);

    assert_no_resume_leak(&raw_leg, sentinel);
    assert_no_resume_leak(&raw_page, sentinel);
    assert_no_resume_leak(&raw_bot, sentinel);
    for frame in &ws_frames {
        assert_no_resume_leak(frame, sentinel);
    }

    let snf_ready = logs.join("snf-ready");
    let snf_release = logs.join("snf-release");
    let snf_script = mock_acp_script(&logs, "snf_clean_then_ok", sentinel, None, &[]).replace(
        r#"emit({"jsonrpc":"2.0","id":mid,"error":{"code":-32002,"message":"session not found"}})"#,
        &format!(
            "open({:?}, 'w').write('1')\n            while not os.path.exists({:?}): time.sleep(0.005)\n            emit({{\"jsonrpc\":\"2.0\",\"id\":mid,\"error\":{{\"code\":-32002,\"message\":\"session not found\"}}}})",
            snf_ready.to_string_lossy(),
            snf_release.to_string_lossy()
        ),
    );
    let snf_cli = root.join("fake-snf-provider.py");
    write_executable(&snf_cli, &snf_script);
    fixture.server.set_test_provider_bin(Some(snf_cli));

    let wait_cwd = af_desk_server::workspace_isolation::ensure_bot_workspace_dir(
        &fixture.root.join("data"),
        "bot-g6a-e2e",
    )
    .expect("ensure bot workspace");
    let (st_reseed, reseed_sent, _) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-g6a-e2e/messages",
            json!({ "conversationId": "conv-g6a", "content": "hello 3 reseed wait" }),
        )
        .await;
    assert_eq!(st_reseed, StatusCode::CREATED, "{reseed_sent}");
    let reseed_assistant_id = reseed_sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("reseed assistant id")
        .to_string();

    let ready_deadline = tokio::time::Instant::now() + TIMEOUT;
    while !snf_ready.exists() {
        assert!(
            tokio::time::Instant::now() < ready_deadline,
            "session/resume gate was not reached"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (lease_tx, lease_rx) = oneshot::channel();
    let grabber_cwd = wait_cwd.clone();
    tokio::spawn(async move {
        loop {
            if let Some(lease) =
                af_desk_server::workspace_isolation::try_acquire_workspace_write_lease(&grabber_cwd)
            {
                let _ = lease_tx.send(lease);
                break;
            }
            tokio::time::sleep(Duration::from_micros(500)).await;
        }
    });
    fs::write(&snf_release, "1").expect("release snf gate");
    let held_lease = tokio::time::timeout(TIMEOUT, lease_rx)
        .await
        .expect("lease grab timed out")
        .expect("lease grab channel closed");

    let mut wait_event: Option<(Option<String>, Option<String>)> = None;
    let wait_deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < wait_deadline && wait_event.is_none() {
        let remaining = wait_deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(remaining, ws.next()).await
        else {
            break;
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let events: Vec<&Value> = if frame["type"] == "events" {
            frame["events"]
                .as_array()
                .map(|a| a.iter().collect())
                .unwrap_or_default()
        } else {
            vec![&frame]
        };
        for ev in events {
            let payload = if ev.get("payload").is_some() {
                &ev["payload"]
            } else {
                ev
            };
            if payload["botId"].as_str() == Some("bot-g6a-e2e")
                && payload["phase"].as_str() == Some("waiting_workspace")
            {
                wait_event = Some((
                    payload["messageId"].as_str().map(str::to_string),
                    payload["conversationId"].as_str().map(str::to_string),
                ));
            }
        }
    }
    drop(held_lease);
    let wait_event = wait_event.expect("must emit waiting_workspace event on :reseed");
    let mut reseed_done = false;
    let done_deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < done_deadline && !reseed_done {
        let remaining = done_deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(remaining, ws.next()).await
        else {
            break;
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let events: Vec<&Value> = if frame["type"] == "events" {
            frame["events"]
                .as_array()
                .map(|a| a.iter().collect())
                .unwrap_or_default()
        } else {
            vec![&frame]
        };
        for ev in events {
            let payload = if ev.get("payload").is_some() {
                &ev["payload"]
            } else {
                ev
            };
            if payload["messageId"].as_str() == Some(reseed_assistant_id.as_str())
                && payload["phase"].as_str() == Some("done")
            {
                reseed_done = true;
            }
        }
    }
    fixture.finish().await;
    assert_eq!(
        wait_event,
        (
            Some(reseed_assistant_id.clone()),
            Some("conv-g6a".to_string())
        )
    );
    assert!(reseed_done, "reseed turn must finish with done over WS");
}

fn assert_no_resume_leak(surface: &str, sentinel: &str) {
    assert!(
        !surface.contains(sentinel),
        "leaked session token: {surface}"
    );
    assert!(
        !surface.contains("resume_token"),
        "leaked resume_token key: {surface}"
    );
    assert!(
        !surface.contains("resumeToken"),
        "leaked resumeToken key: {surface}"
    );
    assert!(
        !surface.contains("resume_binding_hash"),
        "leaked resume_binding_hash key: {surface}"
    );
    assert!(
        !surface.contains("resumeBindingHash"),
        "leaked resumeBindingHash key: {surface}"
    );
    assert!(
        !surface.contains("resume_epoch"),
        "leaked resume_epoch key: {surface}"
    );
    assert!(
        !surface.contains("resumeEpoch"),
        "leaked resumeEpoch key: {surface}"
    );
}

#[test]
fn repo_tree_demotion_changes_the_binding_hash_input() {
    use af_desk_server::providers::{BotTurnContext, BotTurnPermissionInput, BotWriteMode};
    use af_desk_server::workspace_isolation::BotCwdKind;

    let project_dir = Path::new("/tmp/af-binding-repo-kind");
    let hash_for = |cwd_kind| {
        let permission =
            af_desk_server::providers::resolve_bot_turn_permission(BotTurnPermissionInput {
                profile: ToolProfile::ReadOnlyExplorer,
                write_mode: BotWriteMode::WorkspaceWrite,
                context: BotTurnContext::Direct,
                cwd_kind,
            })
            .permission;
        compute_bot_resume_binding_hash(&BotResumeBindingInput {
            provider: "claude",
            account: None,
            model: Some("claude-sonnet-4-6"),
            effort: None,
            project_dir,
            isolation: IsolationScope::Bot,
            isolation_args: &["--flag-a"],
            permission,
            write_mode: BotWriteMode::WorkspaceWrite,
            attachments_dir: None,
            afdesk_ro_enabled: false,
            instructions: Some("You are a concise engineer."),
            execution_mode: "single_pass",
            through_seq: 2,
        })
    };
    let isolated = hash_for(BotCwdKind::Isolated);
    let repo = hash_for(BotCwdKind::RepoTree);
    assert_ne!(
        isolated, repo,
        "a write-enabled bot must rebind when its cwd turns out to be a repository"
    );
    assert_eq!(
        repo,
        hash_for(BotCwdKind::Unverified),
        "both closed kinds demote to the same read-only permission"
    );
}

#[tokio::test]
async fn agy_direct_memory_dedup_resume_and_revocation_reseed_e2e() {
    let root = std::env::temp_dir().join(format!("agy-mem-scope-e2e-{}", uuid::Uuid::new_v4()));
    let logs = root.join("acp-logs");
    fs::create_dir_all(&logs).expect("create acp logs");
    let sentinel = "AGY_MEM_SCOPE_SENTINEL_54";
    let fixture = ServerFixture::start_with_script(
        root.clone(),
        &mock_acp_script(&logs, "normal", sentinel, None, &[]),
    )
    .await;

    let global_doc = "GLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n";
    fs::write(root.join("data/INSTRUCTIONS.md"), global_doc).expect("write global instructions");

    let (st, created, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-agy-mem",
                "slug": "bot-agy-mem",
                "displayName": "Agy Memory Bot",
                "role": "researcher",
                "executionMode": "single_pass",
                "writeMode": "workspace_write",
                "instructionsMd": "<!-- agentflow-desk:managed:start -->\nGLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n<!-- agentflow-desk:managed:end -->\n\nBOT_INST54"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st_other, _, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-agy-other",
                "slug": "bot-agy-other",
                "displayName": "Other Bot",
                "role": "researcher",
                "executionMode": "single_pass"
            }),
        )
        .await;
    assert_eq!(st_other, StatusCode::CREATED);

    let (st_patch, patched, _) = fixture
        .request(
            Method::PATCH,
            "/api/bots/bot-agy-mem",
            json!({ "agentHarness": "agy" }),
        )
        .await;
    assert_eq!(st_patch, StatusCode::OK, "{patched}");

    for (bot, id, title, body, source_ref, scope_ref) in [
        (
            "bot-agy-other",
            "foreign",
            "Foreign",
            "FOREIGN54",
            None,
            None,
        ),
        (
            "bot-agy-mem",
            "global-dup",
            "Global Copy",
            "GLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3",
            Some("global:instructions"),
            None,
        ),
        (
            "bot-agy-mem",
            "own-mixed",
            "Personal",
            "<!-- agentflow-desk:managed:start -->\nGLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n<!-- agentflow-desk:managed:end -->\n\nOWN54",
            None,
            None,
        ),
        (
            "bot-agy-mem",
            "notif",
            "Notification",
            "timeout: 30s",
            None,
            None,
        ),
        (
            "bot-agy-mem",
            "unbound",
            "Other Scope",
            "UNBOUND54",
            None,
            Some("proj-other"),
        ),
    ] {
        let (st_n, body_n, _) = fixture
            .request(
                Method::POST,
                &format!("/api/bots/{bot}/memory"),
                json!({
                    "noteId": id,
                    "title": title,
                    "body": body,
                    "sourceRef": source_ref,
                    "scopeRef": scope_ref,
                }),
            )
            .await;
        assert_eq!(st_n, StatusCode::CREATED, "{id}: {body_n}");
    }

    async fn send_and_wait(
        fixture: &ServerFixture,
        ws: &mut WebSocketStream<MaybeTlsStream<TcpStream>>,
        content: &str,
    ) {
        let (st, sent, _) = fixture
            .request(
                Method::POST,
                "/api/bots/bot-agy-mem/messages",
                json!({ "conversationId": "conv-agy-mem", "content": content }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{sent}");
        let assistant_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant id")
            .to_string();
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        let mut saw_done = false;
        while tokio::time::Instant::now() < deadline && !saw_done {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Ok(Some(Ok(Message::Text(text)))) =
                tokio::time::timeout(remaining, ws.next()).await
            else {
                break;
            };
            let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let events: Vec<&Value> = if frame["type"] == "events" {
                frame["events"]
                    .as_array()
                    .map(|a| a.iter().collect())
                    .unwrap_or_default()
            } else {
                vec![&frame]
            };
            for ev in events {
                let payload = if ev.get("payload").is_some() {
                    &ev["payload"]
                } else {
                    ev
                };
                if payload["messageId"].as_str() == Some(assistant_id.as_str())
                    && payload["phase"].as_str() == Some("done")
                {
                    saw_done = true;
                }
            }
        }
        assert!(saw_done, "agy turn must reach done");
    }

    let mut ws = fixture.connect_ws().await;

    send_and_wait(&fixture, &mut ws, "agy turn 1").await;
    let rpc1 = fs::read_to_string(logs.join("rpc-1.jsonl")).expect("rpc 1");
    assert!(rpc1.contains(r#""method":"session/new""#));
    assert_eq!(rpc1.matches("GLOBAL54").count(), 1);
    assert_eq!(rpc1.matches("BOT_INST54").count(), 1);
    assert_eq!(rpc1.matches("OWN54").count(), 1);
    assert_eq!(rpc1.matches("Notification").count(), 1);
    assert_eq!(rpc1.matches("timeout: 30s").count(), 2);
    assert!(!rpc1.contains("FOREIGN54"));
    assert!(!rpc1.contains("UNBOUND54"));
    assert!(!rpc1.contains("agentflow-desk:managed:"));

    send_and_wait(&fixture, &mut ws, "agy turn 2").await;
    let rpc2 = fs::read_to_string(logs.join("rpc-2.jsonl")).expect("rpc 2");
    assert!(rpc2.contains(r#""method":"session/resume""#));
    assert_eq!(rpc2.matches("GLOBAL54").count(), 0);
    assert_eq!(rpc2.matches("OWN54").count(), 0);
    assert_eq!(rpc2.matches("<untrusted_memory_pack>").count(), 0);

    let (st_del, _, _) = fixture
        .request(
            Method::DELETE,
            "/api/bots/bot-agy-mem/memory/own-mixed?expectedRev=1",
            Value::Null,
        )
        .await;
    assert_eq!(st_del, StatusCode::OK);

    send_and_wait(&fixture, &mut ws, "agy turn 3").await;
    let rpc3 = fs::read_to_string(logs.join("rpc-3.jsonl")).expect("rpc 3");
    assert!(rpc3.contains(r#""method":"session/new""#));
    assert!(!rpc3.contains(r#""method":"session/resume""#));
    assert_eq!(rpc3.matches("GLOBAL54").count(), 1);
    assert_eq!(rpc3.matches("OWN54").count(), 0);
    assert_eq!(rpc3.matches("Notification").count(), 1);

    fixture.finish().await;
}

const C55_KEEP: &str = "C55_KEEP_SENTINEL_817";
const C55_REVOKED: &str = "C55_REVOKED_SENTINEL_817";
const C55_FOREIGN: &str = "C55_FOREIGN_SENTINEL_817";
const C55_UNBOUND: &str = "C55_UNBOUND_SENTINEL_817";
const C55_PACK_CLOSE: &str = "</untrusted_memory_pack>";

async fn wait_for_direct_bot_turns(fixture: &ServerFixture, bot_id: &str, expected: usize) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let (st, payload, _) = fixture
            .request(
                Method::GET,
                &format!("/api/bots/{bot_id}/messages"),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{payload}");
        let done = payload["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["role"] == "assistant" && m["isFinal"] == true && m["phase"] == "done")
            .count();
        if done >= expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{bot_id} turn {expected} did not reach done: {payload}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn send_direct_bot_turn(
    fixture: &ServerFixture,
    bot_id: &str,
    content: &str,
    expected_done: usize,
) {
    let (st, sent, _) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            json!({ "content": content }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    wait_for_direct_bot_turns(fixture, bot_id, expected_done).await;
}

async fn assert_memory_note_forgotten(fixture: &ServerFixture, bot_id: &str) {
    let (st, body, _) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/memory"),
            json!({ "noteId": "revoked", "title": "Revoked", "body": C55_REVOKED }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "note_forgotten");
}

async fn assert_memory_list_excludes_revoked(fixture: &ServerFixture, bot_id: &str) {
    for path in [
        format!("/api/bots/{bot_id}/memory"),
        format!("/api/bots/{bot_id}/memory/pack"),
    ] {
        let (st, _, raw) = fixture.request(Method::GET, &path, Value::Null).await;
        assert_eq!(st, StatusCode::OK, "{path}: {raw}");
        assert!(raw.contains(C55_KEEP), "{path}: {raw}");
        assert!(!raw.contains(C55_REVOKED), "{path}: {raw}");
    }
}

fn assert_c55_delivered_memory(provider: &str, label: &str, args: &str, expect_revoked: usize) {
    assert_eq!(
        args.matches(C55_KEEP).count(),
        1,
        "{provider} {label} must deliver the kept note once: {args}"
    );
    assert_eq!(
        args.matches(C55_REVOKED).count(),
        expect_revoked,
        "{provider} {label} revoked note count: {args}"
    );
    assert_eq!(
        args.matches(C55_PACK_CLOSE).count(),
        1,
        "{provider} {label} must carry exactly one memory pack: {args}"
    );
    assert!(!args.contains(C55_FOREIGN), "{provider} {label}: {args}");
    assert!(!args.contains(C55_UNBOUND), "{provider} {label}: {args}");
}

async fn assert_direct_memory_revocation_survives_offline_restore(
    provider: &str,
    forbidden_resume: &str,
) {
    let root = std::env::temp_dir().join(format!("c55-{provider}-{}", uuid::Uuid::new_v4()));
    let logs = root.join("cli-logs");
    fs::create_dir_all(&logs).expect("create cli logs");
    let session = format!("c55-{provider}");
    let script = match provider {
        "agy" => mock_acp_script(&logs, "normal", &session, None, &[]),
        "claude" | "codex" => claude_or_codex_logging_script(&logs, &session),
        _ => panic!("unknown test harness: {provider}"),
    };
    let capture = |turn: usize| {
        if provider == "agy" {
            let rpc =
                fs::read_to_string(logs.join(format!("rpc-{turn}.jsonl"))).expect("session log");
            assert!(rpc.contains(r#""method":"session/new""#));
            assert!(!rpc.contains(r#""method":"session/resume""#));
            rpc
        } else {
            fs::read_to_string(logs.join(format!("args-{turn}.txt"))).expect("turn args")
        }
    };
    let bot_id = format!("bot-c55-{provider}");
    let other_id = format!("bot-c55-{provider}-other");
    let fixture = ServerFixture::start_with_script(root.clone(), &script).await;
    fixture
        .server
        .set_test_disk_free_bytes(Some(4 * 1024 * 1024 * 1024));

    for (id, name) in [(&bot_id, "C55 Memory Bot"), (&other_id, "C55 Other Bot")] {
        let mut request = json!({
            "botId": id,
            "slug": id,
            "displayName": name,
            "role": "researcher",
            "executionMode": "single_pass"
        });
        if provider == "agy" && id == &bot_id {
            request["writeMode"] = json!("workspace_write");
        }
        let (st, created, _) = fixture.request(Method::POST, "/api/bots", request).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }
    let (st_patch, patched, _) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}"),
            json!({ "agentHarness": provider }),
        )
        .await;
    assert_eq!(st_patch, StatusCode::OK, "{patched}");

    for (bot, note_id, title, body, scope_ref) in [
        (&other_id, "foreign", "Foreign", C55_FOREIGN, None),
        (&bot_id, "kept", "Kept", C55_KEEP, None),
        (&bot_id, "revoked", "Revoked", C55_REVOKED, None),
        (
            &bot_id,
            "unbound",
            "Unbound",
            C55_UNBOUND,
            Some("proj-other"),
        ),
    ] {
        let (st, body_n, _) = fixture
            .request(
                Method::POST,
                &format!("/api/bots/{bot}/memory"),
                json!({
                    "noteId": note_id,
                    "title": title,
                    "body": body,
                    "scopeRef": scope_ref,
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{note_id}: {body_n}");
    }

    let (st_backup, backup, _) = fixture
        .request(Method::POST, "/api/bots/backups", json!({}))
        .await;
    assert_eq!(st_backup, StatusCode::CREATED, "{backup}");
    let file_name = backup["fileName"]
        .as_str()
        .expect("backup fileName")
        .to_string();

    send_direct_bot_turn(&fixture, &bot_id, "c55 turn 1", 1).await;
    let args1 = capture(1);
    assert_c55_delivered_memory(provider, "turn 1", &args1, 1);

    let (st_del, deleted, _) = fixture
        .request(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/memory/revoked?expectedRev=1"),
            Value::Null,
        )
        .await;
    assert_eq!(st_del, StatusCode::OK, "{deleted}");

    send_direct_bot_turn(&fixture, &bot_id, "c55 turn 2", 2).await;
    let args2 = capture(2);
    assert!(
        !args2.contains(forbidden_resume),
        "{provider} turn 2 must not resume: {args2}"
    );
    assert_c55_delivered_memory(provider, "turn 2", &args2, 0);
    assert_memory_note_forgotten(&fixture, &bot_id).await;
    assert_memory_list_excludes_revoked(&fixture, &bot_id).await;

    let (st_online, online, _) = fixture
        .request(
            Method::POST,
            "/api/bots/backups/restore",
            json!({ "fileName": file_name }),
        )
        .await;
    assert_eq!(st_online, StatusCode::CONFLICT, "{online}");
    assert_eq!(online["error"]["code"], "offline_restore_required");

    let root = fixture.stop().await;
    let data_dir = root.join("data");
    let mut restore_opts = OfflineBackupRestoreOptions::new(
        data_dir.clone(),
        data_dir.join("backups").join(&file_name),
    );
    restore_opts.lock_home = Some(root.join("lock"));
    restore_opts.migrations_dir = Some(migrations_dir());
    let restored = restore_backup_offline(restore_opts).expect("offline restore");
    assert!(restored.ok && restored.restored);
    assert!(
        restored.memory_tombstone_sanitization.preserved_tombstones >= 1,
        "{provider}: {restored:?}"
    );
    assert!(
        restored.memory_tombstone_sanitization.purged_memory_notes >= 1,
        "{provider}: {restored:?}"
    );

    let fixture = ServerFixture::start_with_script(root, &script).await;
    let (st_estop, estop, _) = fixture
        .request(Method::POST, "/api/bots/estop", json!({ "active": false }))
        .await;
    assert_eq!(st_estop, StatusCode::OK, "{estop}");
    assert_memory_list_excludes_revoked(&fixture, &bot_id).await;
    assert_memory_note_forgotten(&fixture, &bot_id).await;

    send_direct_bot_turn(&fixture, &bot_id, "c55 turn after restore", 1).await;
    let args3 = capture(3);
    assert_c55_delivered_memory(provider, "post-restore turn", &args3, 0);

    fixture.finish().await;
}

#[tokio::test]
async fn claude_direct_memory_injection_revocation_and_offline_restore_parity_e2e() {
    assert_direct_memory_revocation_survives_offline_restore("claude", "--resume\n").await;
}

#[tokio::test]
async fn codex_direct_memory_injection_revocation_and_offline_restore_parity_e2e() {
    assert_direct_memory_revocation_survives_offline_restore("codex", "exec\nresume\n").await;
}

#[tokio::test]
async fn agy_direct_memory_injection_revocation_and_offline_restore_parity_e2e() {
    assert_direct_memory_revocation_survives_offline_restore("agy", "session/resume").await;
}

const R1420_KEEP: &str = "R1420_KEEP_SENTINEL";
const R1420_PICK: &str = "R1420_PICK_SENTINEL";
const R1420_STAY: &str = "R1420_STAY_SENTINEL";
const R1420_PREVIEW: &str = "/api/bots/backups/memory-restore/preview";
const R1420_UNFORGET: &str = "/api/bots/backups/memory-restore/unforget";

async fn pair_fixture_mobile_token(fixture: &ServerFixture, scope: &str, device: &str) -> String {
    let (st, issued, _) = fixture
        .request(
            Method::POST,
            "/api/network/mobile-pair",
            json!({ "allowLoopback": true, "scope": scope }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let (st, exchanged, _) = fixture
        .request_with_token(
            "",
            Method::POST,
            "/api/auth/pair/exchange",
            json!({
                "code": issued["code"],
                "deviceName": device,
                "platform": "android",
                "env": issued["environmentId"],
                "scope": scope
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

async fn assert_r1420_memory(fixture: &ServerFixture, bot_id: &str, expect_pick: bool) {
    for path in [
        format!("/api/bots/{bot_id}/memory"),
        format!("/api/bots/{bot_id}/memory/pack"),
    ] {
        let (st, _, raw) = fixture.request(Method::GET, &path, Value::Null).await;
        assert_eq!(st, StatusCode::OK, "{path}: {raw}");
        assert!(raw.contains(R1420_KEEP), "{path}: {raw}");
        assert_eq!(raw.contains(R1420_PICK), expect_pick, "{path}: {raw}");
        assert!(!raw.contains(R1420_STAY), "{path}: {raw}");
    }
    let (st, body, _) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/memory"),
            json!({ "noteId": "stay", "title": "Stay", "body": R1420_STAY }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "note_forgotten");
}

#[tokio::test]
async fn owner_explicit_unforget_restores_only_selected_memory_behind_capability_and_owner_gate() {
    let root = std::env::temp_dir().join(format!("r1420-{}", uuid::Uuid::new_v4()));
    let logs = root.join("cli-logs");
    fs::create_dir_all(&logs).expect("create cli logs");
    let script = claude_or_codex_logging_script(&logs, "r1420");
    let bot_id = "bot-r1420";
    let fixture = ServerFixture::start_with_script(root.clone(), &script).await;
    fixture
        .server
        .set_test_disk_free_bytes(Some(4 * 1024 * 1024 * 1024));

    let (st, created, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "R1420 Bot",
                "role": "researcher",
                "executionMode": "single_pass"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st, patched, _) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}"),
            json!({ "agentHarness": "claude" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    for (note_id, body) in [
        ("keep", R1420_KEEP),
        ("pick", R1420_PICK),
        ("stay", R1420_STAY),
    ] {
        let (st, out, _) = fixture
            .request(
                Method::POST,
                &format!("/api/bots/{bot_id}/memory"),
                json!({ "noteId": note_id, "title": note_id, "body": body }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{note_id}: {out}");
    }
    let (st, backup, _) = fixture
        .request(Method::POST, "/api/bots/backups", json!({}))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{backup}");
    let file_name = backup["fileName"].as_str().expect("fileName").to_string();
    for note_id in ["pick", "stay"] {
        let (st, out, _) = fixture
            .request(
                Method::DELETE,
                &format!("/api/bots/{bot_id}/memory/{note_id}?expectedRev=1"),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{out}");
    }
    let unforget_pick = json!({
        "fileName": file_name,
        "items": [{ "botId": bot_id, "noteId": "pick" }]
    });

    for (path, body) in [
        (R1420_PREVIEW, json!({ "fileName": file_name })),
        (R1420_UNFORGET, unforget_pick.clone()),
    ] {
        let (st, out, _) = fixture.request(Method::POST, path, body).await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{path}: {out}");
        assert_eq!(out["error"]["code"], "capability_unavailable");
        assert_eq!(out["error"]["capability"], "bots.memory_restore_review");
        assert_eq!(out["error"]["reason"], "disabled");
    }
    assert_r1420_memory(&fixture, bot_id, false).await;

    let (st, bad_setting, _) = fixture
        .request(
            Method::PATCH,
            "/api/settings",
            json!({ "bots": { "memoryRestoreReview": "true" } }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_setting}");
    assert_eq!(bad_setting["error"]["code"], "invalid_settings_patch");

    let ro_token = pair_fixture_mobile_token(&fixture, "mobile:readonly", "R1420-RO").await;
    let std_token = pair_fixture_mobile_token(&fixture, "mobile:standard", "R1420-Std").await;
    for (token, expected_code) in [(&ro_token, "forbidden"), (&std_token, "owner_required")] {
        let (st, out, _) = fixture
            .request_with_token(
                token,
                Method::PATCH,
                "/api/settings",
                json!({ "bots": { "memoryRestoreReview": true } }),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{out}");
        assert_eq!(out["error"]["code"], expected_code);
    }
    let (st, enabled, _) = fixture
        .request(
            Method::PATCH,
            "/api/settings",
            json!({ "bots": { "memoryRestoreReview": true } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{enabled}");
    assert_eq!(enabled["bots"]["memoryRestoreReview"], json!(true));
    for token in [&ro_token, &std_token] {
        for (path, body) in [
            (R1420_PREVIEW, json!({ "fileName": file_name })),
            (R1420_UNFORGET, unforget_pick.clone()),
        ] {
            let (st, out, _) = fixture
                .request_with_token(token, Method::POST, path, body)
                .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {out}");
        }
    }
    let (st, revoked, _) = fixture
        .request_with_token(
            &std_token,
            Method::DELETE,
            "/api/mobile/devices/current",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{revoked}");
    let (st, out, _) = fixture
        .request_with_token(
            &std_token,
            Method::POST,
            R1420_UNFORGET,
            unforget_pick.clone(),
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{out}");
    assert_r1420_memory(&fixture, bot_id, false).await;

    let (st, out, _) = fixture
        .request(
            Method::POST,
            R1420_UNFORGET,
            json!({
                "fileName": file_name,
                "items": [{ "botId": bot_id, "noteId": "pick", "status": "active" }]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{out}");
    assert_eq!(out["error"]["code"], "invalid_unforget_request");
    assert_r1420_memory(&fixture, bot_id, false).await;

    let (st, preview, raw_preview) = fixture
        .request(
            Method::POST,
            R1420_PREVIEW,
            json!({ "fileName": file_name }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{raw_preview}");
    assert_eq!(preview["defaultAction"], "keep_forgotten");
    let listed: Vec<&str> = preview["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["noteId"].as_str())
        .collect();
    assert_eq!(listed, vec!["pick", "stay"], "{raw_preview}");
    assert!(!raw_preview.contains(R1420_KEEP), "{raw_preview}");
    assert_r1420_memory(&fixture, bot_id, false).await;

    let (st, restored, raw_restored) = fixture
        .request(Method::POST, R1420_UNFORGET, unforget_pick.clone())
        .await;
    assert_eq!(st, StatusCode::OK, "{raw_restored}");
    assert_eq!(restored["restored"].as_array().map(Vec::len), Some(1));
    assert_eq!(restored["restored"][0]["noteId"], "pick");
    assert_eq!(restored["keptForgotten"], 1);
    assert_r1420_memory(&fixture, bot_id, true).await;

    let (st, again, _) = fixture
        .request(Method::POST, R1420_UNFORGET, unforget_pick)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{again}");
    assert_eq!(again["error"]["code"], "unforget_not_eligible");

    send_direct_bot_turn(&fixture, bot_id, "r1420 turn 1", 1).await;
    let args1 = fs::read_to_string(logs.join("args-1.txt")).expect("args 1");
    assert!(args1.contains(R1420_PICK), "{args1}");
    assert!(args1.contains(R1420_KEEP), "{args1}");
    assert!(!args1.contains(R1420_STAY), "{args1}");

    let root = fixture.stop().await;
    let fixture = ServerFixture::start_with_script(root, &script).await;
    assert_r1420_memory(&fixture, bot_id, true).await;
    send_direct_bot_turn(&fixture, bot_id, "r1420 turn after restart", 2).await;
    let args2 = fs::read_to_string(logs.join("args-2.txt")).expect("args 2");
    assert!(args2.contains(R1420_PICK), "{args2}");
    assert!(!args2.contains(R1420_STAY), "{args2}");

    let (st, disabled, _) = fixture
        .request(
            Method::PATCH,
            "/api/settings",
            json!({ "bots": { "memoryRestoreReview": false } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{disabled}");
    assert_eq!(disabled["bots"]["memoryRestoreReview"], json!(false));
    for (path, body) in [
        (R1420_PREVIEW, json!({ "fileName": file_name })),
        (
            R1420_UNFORGET,
            json!({
                "fileName": file_name,
                "items": [{ "botId": bot_id, "noteId": "stay" }]
            }),
        ),
    ] {
        let (st, out, _) = fixture.request(Method::POST, path, body).await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{path}: {out}");
        assert_eq!(out["error"]["code"], "capability_unavailable");
        assert_eq!(out["error"]["capability"], "bots.memory_restore_review");
        assert_eq!(out["error"]["reason"], "disabled");
    }
    fixture.finish().await;
}

#[tokio::test]
async fn patch_memory_note_preserves_omitted_clears_null_and_rejects_wrong_types() {
    let root = std::env::temp_dir().join(format!("mem-patch-{}", uuid::Uuid::new_v4()));
    let logs = root.join("cli-logs");
    fs::create_dir_all(&logs).expect("create cli logs");
    let script = claude_or_codex_logging_script(&logs, "mem-patch");
    let bot_id = "bot-mem-patch";
    let note_id = "note-patch";
    let fixture = ServerFixture::start_with_script(root, &script).await;

    let (st, created_bot, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "Memory Patch Bot",
                "role": "researcher",
                "executionMode": "single_pass"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");

    let expires_at: i64 = 4_102_444_800_000;
    let (st, created_note, _) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/memory"),
            json!({
                "noteId": note_id,
                "title": "Initial Title",
                "body": "Initial Body",
                "pinned": true,
                "priority": 7,
                "expiresAt": expires_at,
                "sourceRef": "https://docs.example.com/source",
                "scopeRef": "proj-alpha"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_note}");
    assert_eq!(created_note["note"]["rev"], 1);
    assert_eq!(created_note["note"]["pinned"], true);
    assert_eq!(created_note["note"]["priority"], 7);
    assert_eq!(created_note["note"]["expiresAt"], expires_at);
    assert_eq!(
        created_note["note"]["sourceRef"],
        "https://docs.example.com/source"
    );
    assert_eq!(created_note["note"]["scopeRef"], "proj-alpha");

    let (st, kept, _) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/memory/{note_id}"),
            json!({
                "expectedRev": 1,
                "title": "Updated Title",
                "body": "Updated Body"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{kept}");
    assert_eq!(kept["note"]["rev"], 2);
    assert_eq!(kept["note"]["title"], "Updated Title");
    assert_eq!(kept["note"]["body"], "Updated Body");
    assert_eq!(kept["note"]["pinned"], true);
    assert_eq!(kept["note"]["priority"], 7);
    assert_eq!(kept["note"]["expiresAt"], expires_at);
    assert_eq!(kept["note"]["sourceRef"], "https://docs.example.com/source");
    assert_eq!(kept["note"]["scopeRef"], "proj-alpha");

    let (st, bad, _) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/memory/{note_id}"),
            json!({
                "expectedRev": 2,
                "title": "Should Not Apply",
                "body": "Should Not Apply",
                "priority": "high"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}");
    assert_eq!(bad["error"]["code"], "invalid_request");

    let (st, listed_after_bad, _) = fixture
        .request(
            Method::GET,
            &format!("/api/bots/{bot_id}/memory"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{listed_after_bad}");
    let note_after_bad = listed_after_bad["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .find(|n| n["noteId"] == note_id)
        .expect("note exists");
    assert_eq!(note_after_bad["rev"], 2);
    assert_eq!(note_after_bad["title"], "Updated Title");
    assert_eq!(note_after_bad["body"], "Updated Body");
    assert_eq!(note_after_bad["pinned"], true);
    assert_eq!(note_after_bad["priority"], 7);
    assert_eq!(note_after_bad["expiresAt"], expires_at);
    assert_eq!(
        note_after_bad["sourceRef"],
        "https://docs.example.com/source"
    );
    assert_eq!(note_after_bad["scopeRef"], "proj-alpha");

    let (st, cleared, _) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/memory/{note_id}"),
            json!({
                "expectedRev": 2,
                "title": "Cleared Title",
                "body": "Cleared Body",
                "pinned": null,
                "priority": null,
                "expiresAt": null,
                "sourceRef": null,
                "scopeRef": null
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["note"]["rev"], 3);
    assert_eq!(cleared["note"]["title"], "Cleared Title");
    assert_eq!(cleared["note"]["body"], "Cleared Body");
    assert_eq!(cleared["note"]["pinned"], false);
    assert_eq!(cleared["note"]["priority"], 0);
    assert_eq!(cleared["note"]["expiresAt"], Value::Null);
    assert_eq!(cleared["note"]["sourceRef"], Value::Null);
    assert_eq!(cleared["note"]["scopeRef"], Value::Null);

    let (st, expired, _) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/memory/{note_id}"),
            json!({
                "expectedRev": 3,
                "title": "Expired Title",
                "body": "Expired Body",
                "expiresAt": 1_000
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{expired}");
    let paths = [
        format!("/api/bots/{bot_id}/memory"),
        format!("/api/bots/{bot_id}/memory/pack"),
    ];
    for path in &paths {
        let (st, _, raw) = fixture.request(Method::GET, path, Value::Null).await;
        assert_eq!(st, StatusCode::OK, "{path}: {raw}");
        assert!(!raw.contains("Expired Body"), "{path}: {raw}");
    }

    let (st, revived, _) = fixture
        .request(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/memory/{note_id}"),
            json!({
                "expectedRev": 4,
                "title": "Revived Title",
                "body": "Revived Body"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{revived}");
    assert_eq!(revived["note"]["expiresAt"], Value::Null);
    for path in &paths {
        let (st, _, raw) = fixture.request(Method::GET, path, Value::Null).await;
        assert_eq!(st, StatusCode::OK, "{path}: {raw}");
        assert!(raw.contains("Revived Body"), "{path}: {raw}");
    }

    fixture.finish().await;
}
