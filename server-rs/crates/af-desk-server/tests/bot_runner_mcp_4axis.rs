#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::{AppendMemoryNoteInput, PinBotSkillInput};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch4::runner_hub::{
    RUNNER_WIRE_VERSION, RunnerTurnContext, ToolResultFrame, TurnCancelFrame, TurnOpenFrame,
    build_tool_result_frame, build_turn_cancel_frame, build_turn_open_frame,
};
use af_desk_server::server::spawn_server;
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-runner-mcp-4axis-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn connect_ws(
    url: &str,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let mut req = url.into_client_request().expect("client req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {token}").parse().expect("header"),
    );
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    ws
}

async fn send_and_recv(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    payload: Value,
) -> Value {
    ws.send(Message::Text(payload.to_string().into()))
        .await
        .expect("ws send");
    let frame = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("ws recv timeout")
        .expect("ws frame")
        .expect("ws ok");
    serde_json::from_str(frame.to_text().expect("text frame")).expect("json frame")
}

#[test]
fn runner_outbound_frame_builders_carry_required_4axis_fields() {
    let toolset_sha = sha256_lower_hex(b"toolset-v1");
    let skillset_sha = sha256_lower_hex(b"skillset-v1");
    let pack_sha = sha256_lower_hex(b"pack-v1");
    let ctx = RunnerTurnContext {
        v: RUNNER_WIRE_VERSION,
        bot_id: "bot-1",
        conversation_id: "conv-1",
        turn_id: "turn-1",
        binding_generation: 3,
        policy_epoch: 7,
        toolset_sha256: &toolset_sha,
        skillset_sha256: &skillset_sha,
    };

    let open_frame = build_turn_open_frame(&TurnOpenFrame {
        ctx: &ctx,
        run_id: Some("run-1"),
        memory_pack_sha256: Some(&pack_sha),
        token_budget: Some(4096),
        tool_mode: None,
        required_capabilities: &[],
        input: &json!({ "text": "hello" }),
    });
    assert_eq!(open_frame["type"], "turn.open");
    assert_eq!(open_frame["v"], 1);
    assert_eq!(open_frame["botId"], "bot-1");
    assert_eq!(open_frame["conversationId"], "conv-1");
    assert_eq!(open_frame["turnId"], "turn-1");
    assert_eq!(open_frame["bindingGeneration"], 3);
    assert_eq!(open_frame["policyEpoch"], 7);
    assert_eq!(open_frame["toolsetSha256"], toolset_sha);
    assert_eq!(open_frame["skillsetSha256"], skillset_sha);
    assert_eq!(open_frame["runId"], "run-1");
    assert_eq!(open_frame["memoryPackSha256"], pack_sha);
    assert_eq!(open_frame["tokenBudget"], 4096);
    assert_eq!(open_frame["input"]["text"], "hello");

    let result_frame = build_tool_result_frame(&ToolResultFrame {
        ctx: &ctx,
        call_id: "call-1",
        run_id: Some("run-1"),
        step_id: Some("step-1"),
        outcome: "succeeded",
        result: &json!({ "ok": true }),
    });
    assert_eq!(result_frame["type"], "tool.result");
    assert_eq!(result_frame["v"], 1);
    assert_eq!(result_frame["botId"], "bot-1");
    assert_eq!(result_frame["conversationId"], "conv-1");
    assert_eq!(result_frame["turnId"], "turn-1");
    assert_eq!(result_frame["bindingGeneration"], 3);
    assert_eq!(result_frame["policyEpoch"], 7);
    assert_eq!(result_frame["toolsetSha256"], toolset_sha);
    assert_eq!(result_frame["skillsetSha256"], skillset_sha);
    assert_eq!(result_frame["callId"], "call-1");
    assert_eq!(result_frame["stepId"], "step-1");
    assert_eq!(result_frame["outcome"], "succeeded");

    let cancel_frame = build_turn_cancel_frame(&TurnCancelFrame {
        ctx: &ctx,
        run_id: Some("run-1"),
        reason: Some("estop_active"),
    });
    assert_eq!(cancel_frame["type"], "turn.cancel");
    assert_eq!(cancel_frame["v"], 1);
    assert_eq!(cancel_frame["botId"], "bot-1");
    assert_eq!(cancel_frame["conversationId"], "conv-1");
    assert_eq!(cancel_frame["turnId"], "turn-1");
    assert_eq!(cancel_frame["bindingGeneration"], 3);
    assert_eq!(cancel_frame["policyEpoch"], 7);
    assert_eq!(cancel_frame["toolsetSha256"], toolset_sha);
    assert_eq!(cancel_frame["skillsetSha256"], skillset_sha);
    assert_eq!(cancel_frame["reason"], "estop_active");
}

#[tokio::test]
async fn runner_hub_hardened_bot_event_dedup_gap_stale_and_secret_rejection() {
    let temp = unique_temp_dir("runner");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "runner-4axis-token-0123456789abcdef";
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-4axis".to_string(),
        instance_id: "runner-4axis-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/bind-a",
        Some(json!({ "harness": "codex", "model": "gpt-5", "authMode": "host_cli_login" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/bind-b",
        Some(json!({ "harness": "claude-code", "model": "sonnet", "authMode": "host_cli_login" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-runner-1",
            "slug": "bot-runner-1",
            "displayName": "Runner Bot",
            "kind": "specialist",
            "role": "ops",
            "bindingId": "bind-a"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let mut ws = connect_ws(&format!("ws://127.0.0.1:{port}/runner"), token).await;
    let w_ack = send_and_recv(
        &mut ws,
        json!({
            "type": "welcome",
            "id": "home",
            "runnerId": "r-4axis",
            "backend": "local",
            "isHome": true,
            "version": "0.2.0"
        }),
    )
    .await;
    assert_eq!(w_ack["type"], "welcome_ack");

    let ev1 = json!({
        "type": "tool.proposed",
        "streamEpoch": 1,
        "seq": 1,
        "botId": "bot-runner-1",
        "bindingGeneration": 1,
        "policyEpoch": 1,
        "payload": { "tool": "list_bots", "args": { "a": 1, "b": 2 } }
    });
    let ack1 = send_and_recv(&mut ws, ev1).await;
    assert_eq!(ack1["type"], "event_ack");
    assert_eq!(ack1["streamEpoch"], 1);
    assert_eq!(ack1["seq"], 1);
    assert!(ack1.get("duplicate").is_none());

    let ev1_reordered = json!({
        "payload": { "args": { "b": 2, "a": 1 }, "tool": "list_bots" },
        "policyEpoch": 1,
        "bindingGeneration": 1,
        "botId": "bot-runner-1",
        "seq": 1,
        "streamEpoch": 1,
        "type": "tool.proposed"
    });
    let ack1_dup = send_and_recv(&mut ws, ev1_reordered).await;
    assert_eq!(ack1_dup["type"], "event_ack");
    assert_eq!(ack1_dup["streamEpoch"], 1);
    assert_eq!(ack1_dup["seq"], 1);
    assert_eq!(ack1_dup["duplicate"], true);

    let ev1_conflict = json!({
        "type": "tool.proposed",
        "streamEpoch": 1,
        "seq": 1,
        "botId": "bot-runner-1",
        "bindingGeneration": 1,
        "policyEpoch": 1,
        "payload": { "tool": "read_project_file", "args": { "path": "x" } }
    });
    let rej_conflict = send_and_recv(&mut ws, ev1_conflict).await;
    assert_eq!(rej_conflict["type"], "event_rejected");
    assert_eq!(rej_conflict["code"], "runner_seq_payload_conflict");
    assert_eq!(rej_conflict["streamEpoch"], 1);
    assert_eq!(rej_conflict["seq"], 1);

    let ev3_gap = json!({
        "type": "tool.observed",
        "streamEpoch": 1,
        "seq": 3,
        "botId": "bot-runner-1",
        "bindingGeneration": 1,
        "policyEpoch": 1,
        "payload": { "callId": "c1", "outcome": "succeeded" }
    });
    let resend = send_and_recv(&mut ws, ev3_gap).await;
    assert_eq!(resend["type"], "resend_request");
    assert_eq!(resend["streamEpoch"], 1);
    assert_eq!(resend["fromSeq"], 2);
    assert_eq!(resend["toSeq"], 2);

    let ev2_secret = json!({
        "type": "turn.output",
        "streamEpoch": 1,
        "seq": 2,
        "botId": "bot-runner-1",
        "bindingGeneration": 1,
        "policyEpoch": 1,
        "payload": { "text": "leaked sk-proj-runnersecretcanary123456" }
    });
    let rej_secret = send_and_recv(&mut ws, ev2_secret).await;
    assert_eq!(rej_secret["type"], "event_rejected");
    assert_eq!(rej_secret["code"], "secret_detected");
    assert_eq!(rej_secret["streamEpoch"], 1);
    assert_eq!(rej_secret["seq"], 2);

    let resend_after_rej = send_and_recv(
        &mut ws,
        json!({
            "type": "tool.observed",
            "streamEpoch": 1,
            "seq": 3,
            "botId": "bot-runner-1",
            "bindingGeneration": 1,
            "policyEpoch": 1,
            "payload": { "callId": "c2", "outcome": "succeeded" }
        }),
    )
    .await;
    assert_eq!(resend_after_rej["type"], "resend_request");
    assert_eq!(resend_after_rej["streamEpoch"], 1);
    assert_eq!(resend_after_rej["fromSeq"], 2);
    assert_eq!(resend_after_rej["toSeq"], 2);

    let ev2_clean = json!({
        "type": "tool.observed",
        "streamEpoch": 1,
        "seq": 2,
        "botId": "bot-runner-1",
        "bindingGeneration": 1,
        "policyEpoch": 1,
        "payload": { "callId": "c1", "outcome": "succeeded" }
    });
    let ack2 = send_and_recv(&mut ws, ev2_clean).await;
    assert_eq!(ack2["type"], "event_ack");
    assert_eq!(ack2["seq"], 2);

    let mut deep_val = json!("leaf");
    for _ in 0..70 {
        deep_val = json!({ "nested": deep_val });
    }
    let ev_deep = json!({
        "type": "turn.output",
        "streamEpoch": 1,
        "seq": 3,
        "botId": "bot-runner-1",
        "bindingGeneration": 1,
        "policyEpoch": 1,
        "payload": deep_val
    });
    let rej_deep = send_and_recv(&mut ws, ev_deep).await;
    assert_eq!(rej_deep["type"], "event_rejected");
    assert_eq!(rej_deep["code"], "secret_inspection_indeterminate");
    assert_eq!(rej_deep["streamEpoch"], 1);
    assert_eq!(rej_deep["seq"], 3);

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        "/api/bots/bot-runner-1/binding",
        Some(json!({ "bindingId": "bind-b", "expectedBindingGeneration": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let ev3_stale_gen = json!({
        "type": "turn.output",
        "streamEpoch": 1,
        "seq": 3,
        "botId": "bot-runner-1",
        "bindingGeneration": 1,
        "policyEpoch": 2,
        "payload": { "text": "stale generation output" }
    });
    let rej_gen = send_and_recv(&mut ws, ev3_stale_gen).await;
    assert_eq!(rej_gen["type"], "event_rejected");
    assert_eq!(rej_gen["code"], "stale_binding_generation");

    let ev3_stale_epoch = json!({
        "type": "turn.output",
        "streamEpoch": 1,
        "seq": 3,
        "botId": "bot-runner-1",
        "bindingGeneration": 2,
        "policyEpoch": 1,
        "payload": { "text": "stale policy epoch output" }
    });
    let rej_epoch = send_and_recv(&mut ws, ev3_stale_epoch).await;
    assert_eq!(rej_epoch["type"], "event_rejected");
    assert_eq!(rej_epoch["code"], "stale_policy_epoch");

    let ev3_valid = json!({
        "type": "turn.output",
        "streamEpoch": 1,
        "seq": 3,
        "botId": "bot-runner-1",
        "bindingGeneration": 2,
        "policyEpoch": 2,
        "payload": { "text": "current generation output" }
    });
    let ack3 = send_and_recv(&mut ws, ev3_valid).await;
    assert_eq!(ack3["type"], "event_ack");
    assert_eq!(ack3["streamEpoch"], 1);
    assert_eq!(ack3["seq"], 3);

    let _ = ws.close(None).await;

    let mut ws_reconnect = connect_ws(&format!("ws://127.0.0.1:{port}/runner"), token).await;
    let w_ack_2 = send_and_recv(
        &mut ws_reconnect,
        json!({
            "type": "welcome",
            "id": "home",
            "runnerId": "r-4axis",
            "backend": "local",
            "isHome": true,
            "version": "0.2.0"
        }),
    )
    .await;
    assert_eq!(w_ack_2["type"], "welcome_ack");

    let reconnect_dup = send_and_recv(
        &mut ws_reconnect,
        json!({
            "type": "tool.proposed",
            "streamEpoch": 1,
            "seq": 1,
            "botId": "bot-runner-1",
            "bindingGeneration": 1,
            "policyEpoch": 1,
            "payload": { "tool": "list_bots", "args": { "a": 1, "b": 2 } }
        }),
    )
    .await;
    assert_eq!(reconnect_dup["type"], "event_ack");
    assert_eq!(reconnect_dup["streamEpoch"], 1);
    assert_eq!(reconnect_dup["seq"], 1);
    assert_eq!(reconnect_dup["duplicate"], true);

    let reconnect_conflict = send_and_recv(
        &mut ws_reconnect,
        json!({
            "type": "tool.proposed",
            "streamEpoch": 1,
            "seq": 1,
            "botId": "bot-runner-1",
            "bindingGeneration": 1,
            "policyEpoch": 1,
            "payload": { "tool": "different_tool", "args": {} }
        }),
    )
    .await;
    assert_eq!(reconnect_conflict["type"], "event_rejected");
    assert_eq!(reconnect_conflict["code"], "runner_seq_payload_conflict");
    assert_eq!(reconnect_conflict["streamEpoch"], 1);
    assert_eq!(reconnect_conflict["seq"], 1);

    let _ = ws_reconnect.close(None).await;

    let verify_db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("reopen db");
    let events = verify_db.list_events_after(0, 100).expect("events");
    let runner_events: Vec<_> = events
        .iter()
        .filter(|e| e.event_type.starts_with("runner."))
        .collect();
    assert!(runner_events.iter().any(|e| {
        e.event_type == "runner.turn.output"
            && e.payload["event"]["payload"]["text"] == "current generation output"
    }));
    assert!(!runner_events.iter().any(|e| {
        e.payload.to_string().contains("runnersecretcanary")
            || e.payload.to_string().contains("stale generation output")
            || e.payload.to_string().contains("stale policy epoch output")
    }));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn mcp_memory_pack_skills_list_conflict_redaction_and_estop_validation() {
    let temp = unique_temp_dir("mcp");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "mcp-4axis-token-0123456789abcdef";
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-mcp".to_string(),
        instance_id: "mcp-4axis-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-mcp-1",
            "slug": "bot-mcp-slug-1",
            "displayName": "MCP Bot",
            "kind": "specialist",
            "role": "ops"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-mcp-1",
        note_id: "note-1",
        title: "Ops rule",
        body: "Always verify checksum before deploy",
        pinned: true,
        priority: 10,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append memory note");

    let tree_sha = sha256_lower_hex(b"skill-tree-1");
    let commit_hex = "0123456789abcdef0123456789abcdef01234567";
    db.pin_bot_skill(PinBotSkillInput {
        bot_id: "bot-mcp-1",
        skill_id: "skill-alpha",
        git_commit: commit_hex,
        tree_sha256: &tree_sha,
        name: "Alpha Skill",
        description: "Runs safe check",
        triggers: &["check".to_string()],
        allowed_tools: &["list_bots".to_string()],
        version: Some("1.0.0"),
        manifest: &json!({ "name": "skill-alpha", "entry": "SKILL.md" }),
        instructions_bytes: 128,
        origin: "owner",
    })
    .expect("pin skill");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_skill_catalog SET manifest_json = ?1 WHERE bot_id = ?2 AND skill_id = ?3",
            params![
                r#"{"name":"skill-alpha","apiKey":"leaked-key-should-redact","url":"https://user:secretpass@example.com/hook"}"#,
                "bot-mcp-1",
                "skill-alpha"
            ],
        )?;
        Ok(())
    })
    .expect("seed legacy secret in catalog manifest");

    let (st, list_resp) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tools = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert!(tools.iter().any(|t| t["name"] == "desk.bots.memory.pack"));
    assert!(tools.iter().any(|t| t["name"] == "desk.bots.skills.list"));

    let (st, pack_resp) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.memory.pack",
                "arguments": { "botId": "bot-mcp-1", "tokenCap": 500 }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pack_resp["result"]["isError"], false);
    let pack = &pack_resp["result"]["structuredContent"];
    assert_eq!(pack["botId"], "bot-mcp-1");
    assert_eq!(pack["notes"].as_array().unwrap().len(), 1);
    assert_eq!(pack["notes"][0]["noteId"], "note-1");
    assert_eq!(pack["memoryTokenCap"], 500);
    assert!(pack["estimatedTokens"].as_u64().unwrap() > 0);
    assert!(
        pack["renderedText"]
            .as_str()
            .unwrap()
            .contains("Always verify checksum before deploy")
    );

    let (st, pack_by_slug) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.memory.pack",
                "arguments": { "botId": "bot-mcp-slug-1", "tokenCap": 500 }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        pack_by_slug["result"]["structuredContent"]["botId"],
        "bot-mcp-1"
    );
    assert_eq!(
        pack_by_slug["result"]["structuredContent"]["notes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (st, skills_resp) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.skills.list",
                "arguments": { "botId": "bot-mcp-1" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(skills_resp["result"]["isError"], false);
    let skills_out = &skills_resp["result"]["structuredContent"];
    assert_eq!(skills_out["skills"].as_array().unwrap().len(), 1);
    assert_eq!(skills_out["skills"][0]["skillId"], "skill-alpha");
    let skills_raw = serde_json::to_string(skills_out).unwrap();
    assert!(!skills_raw.contains("leaked-key-should-redact"));
    assert!(!skills_raw.contains("secretpass"));
    assert!(skills_raw.contains("[REDACTED sha256:"));

    let (st, bad_pack) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.memory.pack",
                "arguments": { "botId": "bot-mcp-1", "tokenCap": -5 }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(bad_pack.get("result").is_none());
    assert_eq!(bad_pack["error"]["code"], -32602);
    assert_eq!(bad_pack["error"]["data"]["code"], "invalid_token_cap");

    let (st, bad_estop) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.estop",
                "arguments": { "enabled": "yes" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(bad_estop.get("result").is_none());
    assert_eq!(bad_estop["error"]["code"], -32602);
    assert_eq!(bad_estop["error"]["data"]["code"], "invalid_estop_flag");

    let (st, set_estop) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.estop",
                "arguments": { "enabled": true }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(set_estop["result"]["structuredContent"]["estop"], true);

    let other_tree_sha = sha256_lower_hex(b"skill-tree-conflict");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_skill_catalog SET tree_sha256 = ?1 WHERE bot_id = ?2 AND skill_id = ?3",
            params![other_tree_sha, "bot-mcp-1", "skill-alpha"],
        )?;
        Ok(())
    })
    .expect("inject catalog conflict");

    let (st, conflict_resp) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.skills.list",
                "arguments": { "botId": "bot-mcp-1" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(conflict_resp["error"]["code"], -32009);
    assert_eq!(conflict_resp["error"]["data"]["code"], "skill_pin_conflict");
    assert!(conflict_resp.get("result").is_none());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
