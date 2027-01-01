use std::fs;
use std::path::Path;
use std::time::Duration;

use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::fake_provider::write_executable;
use super::sandbox_env::SandboxHarness;

const TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(30);

pub fn install(harness: &SandboxHarness, provider: SupportedProvider) {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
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
if [ "${1:-}" = "acp" ] || [ "${1:-}" = "--no-memory" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true}}}}\n' "$id" ;;
      *'"method":"_x.ai/hooks/list"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"result":{"hooks":[{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false},{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}]}}}\n' "$id" ;;
      *'"method":"session/new"'*|*'"method":"session/resume"'*)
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

pub fn calls(harness: &SandboxHarness) -> usize {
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

pub async fn send(harness: &SandboxHarness, sid: &str, text: &str) -> Value {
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

pub async fn snapshot(harness: &SandboxHarness, sid: &str) -> Value {
    let (status, snap) = harness
        .request(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{snap}");
    snap
}

pub async fn answers_when_idle(
    harness: &SandboxHarness,
    sid: &str,
) -> Vec<(String, String, String)> {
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

pub fn answer(text: &str, status: &str, reply: &str) -> (String, String, String) {
    (text.to_string(), status.to_string(), reply.to_string())
}

pub async fn start_held(harness: &SandboxHarness, provider: SupportedProvider) -> String {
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
