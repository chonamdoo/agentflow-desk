#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::policy_shadow::{
    TurnProvenance, park_queued_turn_provenance_db, peek_queued_turn_provenance_db,
};
use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

mod common;

use common::fake_provider::write_executable;
use common::sandbox_env::SandboxHarness;

const TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(30);

fn install(harness: &SandboxHarness, provider: SupportedProvider) {
    let script = r#"#!/bin/sh
set -eu
D="__DIR__"
take() {
  n=0
  if [ -f "$D/count" ]; then n=$(cat "$D/count"); fi
  n=$((n + 1))
  echo "$n" > "$D/count"
  if [ -f "$D/hold-$n" ]; then
    echo 1 > "$D/held-$n"
    while [ -f "$D/hold-$n" ]; do sleep 0.05; done
  fi
}
if [ "${1:-}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true}}}}\n' "$id" ;;
      *'"method":"session/new"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s-1"}}\n' "$id" ;;
      *'"method":"session/prompt"'*)
        take
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"reply-%s"}}}}\n' "$n"
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
      *'"method":"session/close"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
        exit 0 ;;
    esac
  done
  exit 0
fi
case " $* " in
  *" exec "*)
    take
    printf '{"type":"thread.started","thread_id":"t-1"}\n'
    printf '{"type":"item.completed","item":{"type":"agent_message","text":"reply-%s"}}\n' "$n"
    printf '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}\n' ;;
  *" -p "*)
    take
    if [ -f "$D/boundary-$n" ]; then
      printf '{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":118000}}\n'
    fi
    printf '{"type":"result","subtype":"success","session_id":"s-1","result":"reply-%s"}\n' "$n" ;;
esac
"#
    .replace("__DIR__", &harness.root.display().to_string());
    write_executable(
        &harness.bin_dir.join(provider.descriptor().binary_name),
        &script,
    );
}

fn calls(harness: &SandboxHarness) -> usize {
    fs::read_to_string(harness.root.join("count"))
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
        .unwrap_or(0)
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(TIMEOUT, async {
        while !ready() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out: {what}"));
}

async fn held(path: &Path) {
    until("the first answer starts", || path.exists()).await;
}

async fn send(harness: &SandboxHarness, sid: &str, text: &str) -> Value {
    let (status, sent) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": text })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    sent
}

async fn snapshot(harness: &SandboxHarness, sid: &str) -> Value {
    let (status, snap) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{snap}");
    snap
}

async fn answers_when_idle(harness: &SandboxHarness, sid: &str) -> Vec<(String, String, String)> {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let snap = loop {
        let snap = snapshot(harness, sid).await;
        if snap["session"]["status"] == "idle" && harness.server().active_turn_count() == 0 {
            break snap;
        }
        assert!(tokio::time::Instant::now() < deadline, "{snap:#}");
        tokio::time::sleep(POLL).await;
    };
    let items = snap["items"].as_array().expect("items");
    let text = |turn: &Value, kind: &str, path: &str| {
        items
            .iter()
            .find(|row| row["turnId"] == turn["id"] && row["item"]["kind"] == kind)
            .and_then(|row| row["item"].pointer(path))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    snap["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .map(|turn| {
            (
                text(turn, "user_message", "/input/text"),
                turn["status"].as_str().unwrap_or_default().to_string(),
                text(turn, "assistant_message", "/text"),
            )
        })
        .collect()
}

fn answer(text: &str, status: &str, reply: &str) -> (String, String, String) {
    (text.to_string(), status.to_string(), reply.to_string())
}

async fn start_held(harness: &SandboxHarness, provider: SupportedProvider) -> String {
    install(harness, provider);
    fs::write(harness.root.join("hold-1"), "1").expect("hold");
    let (status, created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "one",
                "cwd": harness.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    held(&harness.root.join("held-1")).await;
    for text in ["two", "three"] {
        assert_eq!(send(harness, &sid, text).await["status"], "queued");
    }
    sid
}

#[tokio::test]
async fn every_provider_sends_the_waiting_messages_after_a_manual_compaction() {
    for provider in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("compact-{}", provider.id())).await;
        let sid = start_held(&harness, provider).await;
        let (status, compacted) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/compact"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{compacted}");
        assert_eq!(compacted["status"], "queued", "{compacted}");
        assert_eq!(
            answers_when_idle(&harness, &sid).await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-2"),
                answer("three", "completed", "reply-3"),
            ],
            "{}",
            provider.id()
        );
        assert_eq!(calls(&harness), 3, "{}", provider.id());
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn stop_and_interrupt_still_drop_the_waiting_messages() {
    for action in ["stop", "interrupt"] {
        let harness = SandboxHarness::start(action).await;
        let provider = SupportedProvider::ALL[0];
        let sid = start_held(&harness, provider).await;
        let (status, stopped) = harness
            .request(
                Method::POST,
                &format!("/api/sessions/{sid}/{action}"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{stopped}");
        tokio::time::sleep(Duration::from_millis(700)).await;
        let snap = snapshot(&harness, &sid).await;
        assert!(
            snap["turns"]
                .as_array()
                .expect("turns")
                .iter()
                .all(|turn| turn["status"] == "interrupted"),
            "{action}: {snap:#}"
        );
        assert_eq!(calls(&harness), 1, "{action}");
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn an_automatic_compaction_keeps_the_waiting_messages() {
    let harness = SandboxHarness::start("auto").await;
    let provider = SupportedProvider::Claude;
    let sid = start_held(&harness, provider).await;
    fs::write(harness.root.join("boundary-1"), "1").expect("boundary");
    fs::remove_file(harness.root.join("hold-1")).expect("release");
    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("one", "completed", "reply-1"),
            answer("two", "completed", "reply-2"),
            answer("three", "completed", "reply-3"),
        ]
    );
    let snap = snapshot(&harness, &sid).await;
    assert_eq!(snap["session"]["status"], "idle", "{snap:#}");
    harness.shutdown().await;
}

#[tokio::test]
async fn compacting_a_resting_session_leaves_the_waiting_message_and_its_permission() {
    let harness = SandboxHarness::start("resting").await;
    install(&harness, SupportedProvider::ALL[0]);
    let (status, created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": SupportedProvider::ALL[0].id(),
                "cwd": harness.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let db = DeskDb::open(
        &harness.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let add = |text: &str| {
        db.append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": text }),
            TurnOrigin::Owner,
        )
        .expect("append")
    };
    let first = add("one");
    let waiting = add("two");
    db.complete_session_turn(
        &sid,
        first["threadId"].as_str().expect("thread"),
        first["turnId"].as_str().expect("turn"),
        "done",
        None,
        None,
    )
    .expect("complete");
    let waiting_id = waiting["turnId"].as_str().expect("turn");
    let sender = TurnProvenance::for_actor("mobile:standard");
    park_queued_turn_provenance_db(&db, &sid, waiting_id, sender).expect("park");

    let (status, compacted) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{compacted}");
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(calls(&harness), 0);
    let (_, queue) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert!(queue.to_string().contains(waiting_id), "{queue}");
    assert_eq!(
        peek_queued_turn_provenance_db(&db, &sid, waiting_id),
        Some(sender)
    );

    send(&harness, &sid, "three").await;
    assert_eq!(
        answers_when_idle(&harness, &sid).await,
        [
            answer("one", "completed", "done"),
            answer("two", "completed", "reply-1"),
            answer("three", "completed", "reply-2"),
        ]
    );
    harness.shutdown().await;
}
