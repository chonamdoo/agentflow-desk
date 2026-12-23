use af_desk_server::providers::SupportedProvider;
use serde_json::{Value, json};

use crate::common::fake_provider::write_executable;
use crate::common::sandbox_env::SandboxHarness;
use crate::run_session_turn;

struct Signals {
    acp: Vec<Value>,
    codex: Vec<Value>,
    claude: Vec<Value>,
}

fn print_lines(frames: &[Value]) -> String {
    frames
        .iter()
        .map(|frame| {
            let line = frame.to_string();
            assert!(!line.contains('\''), "shell quoting: {line}");
            format!("printf '%s\\n' '{line}'\n")
        })
        .collect()
}

fn acp_update(update: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": { "sessionId": "acp-s-1", "update": update },
    })
}

fn install_fake_cli(harness: &SandboxHarness, provider: SupportedProvider, signals: &Signals) {
    let acp_frames: Vec<Value> = signals.acp.iter().map(acp_update).collect();
    let acp = print_lines(&acp_frames);
    let acp_reply = print_lines(&[acp_update(&json!({
        "sessionUpdate": "agent_message_chunk",
        "content": { "type": "text", "text": "turn ok" },
    }))]);
    let codex = print_lines(&signals.codex);
    let claude = print_lines(&signals.claude);
    let script = format!(
        r#"#!/bin/sh
set -eu
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id" ;;
      *'"method":"session/new"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-s-1"}}}}\n' "$id" ;;
      *'"method":"session/prompt"'*)
{acp}{acp_reply}
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
      *'"method":"session/close"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        exit 0 ;;
    esac
  done
  exit 0
fi
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-1"}}'
{codex}
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"turn ok"}}}}'
exit 0
fi
{claude}
printf '%s\n' '{{"type":"result","result":"turn ok","session_id":"claude-s-1"}}'
"#
    );
    write_executable(
        &harness.bin_dir.join(provider.descriptor().binary_name),
        &script,
    );
}

fn todo_items(snapshot: &Value) -> Vec<Value> {
    snapshot["items"]
        .as_array()
        .expect("snapshot items")
        .iter()
        .map(|entry| entry["item"].clone())
        .filter(|item| item["kind"] == "todo_list")
        .collect()
}

fn answers(snapshot: &Value) -> Vec<String> {
    snapshot["items"]
        .as_array()
        .expect("snapshot items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "assistant_message")
        .filter_map(|entry| entry["item"]["text"].as_str().map(str::to_string))
        .collect()
}

fn claude_todo_write(id: &str, todos: &Value) -> [Value; 2] {
    [
        json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": id,
                "name": "TodoWrite",
                "input": { "todos": todos },
            }] },
        }),
        json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": id,
                "content": "ok",
            }] },
        }),
    ]
}

fn codex_plan(entries: &Value) -> Value {
    let plan: Vec<Value> = entries
        .as_array()
        .expect("plan entries")
        .iter()
        .map(|entry| json!({ "step": entry["content"], "status": entry["status"] }))
        .collect();
    json!({ "type": "turn.plan.updated", "plan": plan })
}

fn update_steps_call(update: &str, steps: &Value) -> Value {
    json!({
        "sessionUpdate": update,
        "toolCallId": "steps-1",
        "name": "update_steps",
        "title": "Run update_steps",
        "status": "in_progress",
        "rawInput": { "steps": steps },
    })
}

fn acp_plan(entries: &Value) -> Value {
    json!({ "sessionUpdate": "plan", "entries": entries })
}

async fn assert_every_provider_shows(label: &str, signals: &Signals, expected: Option<&Value>) {
    for provider in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("{label}-{}", provider.id())).await;
        install_fake_cli(&harness, provider, signals);
        let snapshot = run_session_turn(&harness, provider, "make a list").await;
        assert_eq!(
            answers(&snapshot),
            ["turn ok"],
            "{label} {}: {snapshot}",
            provider.id()
        );
        let shown: Vec<Value> = todo_items(&snapshot)
            .iter()
            .map(|item| item["todos"].clone())
            .collect();
        let wanted: Vec<Value> = expected.into_iter().cloned().collect();
        assert_eq!(shown, wanted, "{label} {}: {snapshot}", provider.id());
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn every_provider_shows_the_same_live_to_do_list() {
    let first = json!([
        { "content": "Inspect code", "status": "in_progress" },
        { "content": "Fix it", "status": "pending" },
        { "content": "Run tests", "status": "pending" },
    ]);
    let last = json!([
        { "content": "Inspect code", "status": "completed" },
        { "content": "Fix it", "status": "in_progress" },
        { "content": "Run tests", "status": "pending" },
    ]);
    let steps = |second: bool| {
        json!([
            { "title": "Inspect code", "status": if second { "done" } else { "in_progress" } },
            { "title": "Fix it", "status": if second { "in_progress" } else { "pending" } },
            { "title": "Run tests", "status": if second { "failed" } else { "pending" } },
            { "title": "Ask about scope", "status": "skipped" },
        ])
    };
    let shown = json!([
        { "text": "Inspect code", "status": "completed" },
        { "text": "Fix it", "status": "in_progress" },
        { "text": "Run tests", "status": "pending" },
    ]);
    let codex = [&first, &last].map(codex_plan).to_vec();
    let claude = [("todo-1", &first), ("todo-2", &last)]
        .iter()
        .flat_map(|(id, entries)| claude_todo_write(id, entries))
        .collect::<Vec<_>>();

    for (label, acp) in [
        ("todo-plan", vec![acp_plan(&first), acp_plan(&last)]),
        (
            "todo-steps",
            vec![
                update_steps_call("tool_call", &steps(false)),
                update_steps_call("tool_call_update", &steps(true)),
            ],
        ),
    ] {
        assert_every_provider_shows(
            label,
            &Signals {
                acp,
                codex: codex.clone(),
                claude: claude.clone(),
            },
            Some(&shown),
        )
        .await;
    }
}

#[tokio::test]
async fn a_provider_without_to_do_signals_finishes_without_a_list() {
    assert_every_provider_shows(
        "todo-none",
        &Signals {
            acp: Vec::new(),
            codex: Vec::new(),
            claude: Vec::new(),
        },
        None,
    )
    .await;
}
