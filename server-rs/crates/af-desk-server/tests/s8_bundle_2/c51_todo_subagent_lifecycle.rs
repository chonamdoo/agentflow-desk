use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::Config;
use af_desk_server::providers::{StreamDialect, StructuredProgressSupport, SupportedProvider};
use af_desk_server::server::spawn_server;
use af_protocol::host_mode::HostMode;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "c51-todo-subagent-test-token-1746";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-c51-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../af-desk-db/migrations")
        .canonicalize()
        .expect("migrations dir")
}

#[cfg(unix)]
fn write_executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;

    fs::write(path, body).expect("write script");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error + Send + Sync>> {
    http_req_with_token(port, TEST_TOKEN, method, path, body).await
}

async fn http_req_with_token(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error + Send + Sync>> {
    let stream = TcpStream::connect(format!("127.0.0.1:{port}")).await?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let body_bytes = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"));
    if !body_bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Full::new(body_bytes))?;
    let resp = sender.send_request(req).await?;
    let status = resp.status();
    let bytes = resp.into_body().collect().await?.to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    Ok((status, parsed))
}

async fn connect_ws(
    port: u16,
    from_seq: Option<u64>,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    u64,
) {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws");
    let hello = ws.next().await.expect("hello frame").expect("hello ok");
    let hello_json: Value =
        serde_json::from_str(hello.to_text().expect("hello text")).expect("json");
    let head_seq = hello_json["seq"].as_u64().unwrap_or(0);
    let subscribe_seq = from_seq.unwrap_or(head_seq);
    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": subscribe_seq })
            .to_string()
            .into(),
    ))
    .await
    .expect("send subscribe");
    (ws, head_seq)
}

async fn spawn_test_server(
    root: &Path,
    fake_cli: PathBuf,
) -> af_desk_server::server::RunningServer {
    spawn_test_server_with_token(root, fake_cli, TEST_TOKEN).await
}

async fn spawn_test_server_with_token(
    root: &Path,
    fake_cli: PathBuf,
    token: &str,
) -> af_desk_server::server::RunningServer {
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-c51-test".to_string(),
        instance_id: format!("c51-inst-{}", std::process::id()),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    srv
}

async fn wait_for_session_idle(port: u16, session_id: &str) -> Value {
    wait_for_session_idle_with_token(port, TEST_TOKEN, session_id).await
}

async fn wait_for_session_idle_with_token(port: u16, token: &str, session_id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (status, snap) = http_req_with_token(
            port,
            token,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await
        .expect("snapshot");
        assert_eq!(status, StatusCode::OK);
        if snap["session"]["status"] == "idle" {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session did not reach idle: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn completed_todo_count(item: &Value) -> usize {
    item["todos"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|entry| entry["status"].as_str() == Some("completed"))
                .count()
        })
        .unwrap_or(0)
}

#[cfg(unix)]
#[tokio::test]
async fn codex_c51_four_todos_1_to_2_and_two_children_survive_ws_disconnect_replay_and_snapshot() {
    let root = unique_temp_dir("codex-c51");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let gate_file = root.join("release.gate");
    let fake_cli = root.join("fake-codex");
    let secret_token = format!("{}{}", "sk-ant-", "testsecret1234567890abcdef");
    let script = format!(
        "#!/bin/sh\n\
printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"codex-c51-root\"}}'\n\
printf '%s\\n' '{{\"type\":\"item.started\",\"item\":{{\"id\":\"todo-c51\",\"type\":\"todo_list\",\"items\":[{{\"id\":\"step-1\",\"text\":\"Audit API {secret_token}\",\"completed\":true}},{{\"id\":\"step-2\",\"text\":\"Patch projector\",\"completed\":false}},{{\"id\":\"step-3\",\"text\":\"Verify replay\",\"completed\":false}},{{\"id\":\"step-4\",\"text\":\"Run tests\",\"completed\":false}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"call-spawn-1\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-child-alpha\"],\"prompt\":\"secret internal prompt must not persist\",\"agent_type\":\"reviewer\",\"description\":\"Alpha reviewer\",\"agents_states\":{{\"codex-child-alpha\":{{\"status\":\"running\"}}}}}}}}'\n\
while [ ! -f \"{gate}\" ]; do sleep 0.05; done\n\
printf '%s\\n' '{{\"type\":\"item.updated\",\"item\":{{\"id\":\"todo-c51\",\"type\":\"todo_list\",\"items\":[{{\"id\":\"step-1\",\"text\":\"Audit API {secret_token}\",\"completed\":true}},{{\"id\":\"step-2\",\"text\":\"Patch projector\",\"completed\":true}},{{\"id\":\"step-3\",\"text\":\"Verify replay\",\"status\":\"in_progress\"}},{{\"id\":\"step-4\",\"text\":\"Run tests\",\"completed\":false}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"call-spawn-2\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-child-beta\"],\"agent_type\":\"tester\",\"description\":\"Beta verifier\",\"agents_states\":{{\"codex-child-beta\":{{\"status\":\"running\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"call-wait-fail\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"failed\",\"receiver_thread_ids\":[\"codex-child-alpha\"]}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"call-wait-1\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-child-alpha\"],\"agents_states\":{{\"codex-child-alpha\":{{\"status\":\"completed\",\"message\":\"Alpha audit complete\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"call-wait-1-dup\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-child-alpha\"],\"agents_states\":{{\"codex-child-alpha\":{{\"status\":\"completed\",\"message\":\"Altered duplicate alpha summary\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"call-wait-2\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-child-beta\"],\"agents_states\":{{\"codex-child-beta\":{{\"status\":\"completed\",\"message\":\"Beta checks complete\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"todo-c51\",\"type\":\"todo_list\",\"items\":[{{\"id\":\"step-1\",\"text\":\"Audit API {secret_token}\",\"completed\":true}},{{\"id\":\"step-2\",\"text\":\"Patch projector\",\"completed\":true}},{{\"id\":\"step-3\",\"text\":\"Verify replay\",\"status\":\"in_progress\"}},{{\"id\":\"step-4\",\"text\":\"Run tests\",\"completed\":false}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.updated\",\"item\":{{\"id\":\"todo-c51\",\"type\":\"todo_list\",\"items\":[{{\"id\":\"step-1\",\"text\":\"Audit API {secret_token}\",\"completed\":true}},{{\"id\":\"step-2\",\"text\":\"Patch projector\",\"completed\":false}},{{\"id\":\"step-3\",\"text\":\"Verify replay\",\"completed\":false}},{{\"id\":\"step-4\",\"text\":\"Run tests\",\"completed\":false}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"msg-final\",\"type\":\"agent_message\",\"text\":\"Codex C51 finished\"}}}}'\n\
printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":100,\"output_tokens\":40}}}}'\n",
        gate = gate_file.display(),
        secret_token = secret_token,
    );
    write_executable(&fake_cli, &script);

    let srv = spawn_test_server(&root, fake_cli).await;
    let port = srv.port();
    let (mut ws1, _) = connect_ws(port, None).await;

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "text": "Run C51 check",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create codex session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let mut disconnect_seq: u64 = 0;
    let mut pre_disconnect_todo_id: Option<String> = None;
    let mut saw_alpha_started = false;
    let mut saw_alpha_thread = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        if pre_disconnect_todo_id.is_some() && saw_alpha_started && saw_alpha_thread {
            break;
        }
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_millis(250), ws1.next()).await
        else {
            continue;
        };
        if let Ok(txt) = msg.to_text()
            && let Ok(frame) = serde_json::from_str::<Value>(txt)
            && let Some(events) = frame["events"].as_array()
        {
            for ev in events {
                if let Some(seq) = ev["seq"].as_u64() {
                    disconnect_seq = disconnect_seq.max(seq);
                }
                if ev["sessionId"] != sid {
                    continue;
                }
                let ty = ev["type"].as_str().unwrap_or("");
                if ty == "agent.item.started" && ev["payload"]["item"]["kind"] == "todo_list" {
                    let item = &ev["payload"]["item"];
                    assert_eq!(item["todos"].as_array().expect("todos").len(), 4);
                    assert_eq!(completed_todo_count(item), 1);
                    let first_text = item["todos"][0]["text"].as_str().expect("first todo text");
                    assert!(
                        !first_text.contains(&secret_token),
                        "secret token leaked into todo text: {first_text}"
                    );
                    pre_disconnect_todo_id = item["id"].as_str().map(ToString::to_string);
                }
                if ty == "agent.item.started"
                    && ev["payload"]["item"]["kind"] == "subagent"
                    && ev["payload"]["item"]["childThreadId"] == "codex-child-alpha"
                {
                    assert_eq!(ev["payload"]["item"]["status"], "in_progress");
                    assert!(ev["payload"]["item"].get("prompt").is_none());
                    saw_alpha_started = true;
                }
                if ty == "agent.thread.started"
                    && ev["payload"]["thread"]["id"] == "codex-child-alpha"
                {
                    saw_alpha_thread = true;
                }
            }
        }
    }
    let todo_item_id = pre_disconnect_todo_id.expect("live todo_list started before disconnect");
    assert!(
        saw_alpha_started,
        "expected alpha subagent started before disconnect"
    );
    assert!(
        saw_alpha_thread,
        "expected alpha child thread started before disconnect"
    );

    let _ = ws1.close(None).await;
    drop(ws1);

    fs::write(&gate_file, "go").expect("release gate");

    let final_snap = wait_for_session_idle(port, &sid).await;

    let (mut ws2, _) = connect_ws(port, Some(disconnect_seq)).await;
    let mut replayed_todo_2_of_4 = false;
    let mut replayed_beta_started = false;
    let mut replayed_beta_thread = false;
    let mut replayed_completed_children: BTreeSet<String> = BTreeSet::new();
    let mut replayed_turn_completed = false;
    let replay_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < replay_deadline && !replayed_turn_completed {
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_millis(250), ws2.next()).await
        else {
            continue;
        };
        if let Ok(txt) = msg.to_text()
            && let Ok(frame) = serde_json::from_str::<Value>(txt)
            && let Some(events) = frame["events"].as_array()
        {
            for ev in events {
                if ev["sessionId"] != sid {
                    continue;
                }
                let seq = ev["seq"].as_u64().unwrap_or(0);
                assert!(
                    seq > disconnect_seq,
                    "replay must only send seq > disconnect_seq"
                );
                let ty = ev["type"].as_str().unwrap_or("");
                if matches!(ty, "agent.item.updated" | "agent.item.completed")
                    && ev["payload"]["item"]["kind"] == "todo_list"
                {
                    assert_eq!(
                        ev["payload"]["item"]["id"].as_str(),
                        Some(todo_item_id.as_str())
                    );
                    assert_eq!(
                        ev["payload"]["item"]["todos"]
                            .as_array()
                            .expect("todos")
                            .len(),
                        4
                    );
                    if completed_todo_count(&ev["payload"]["item"]) == 2 {
                        replayed_todo_2_of_4 = true;
                    }
                }
                if ty == "agent.item.started"
                    && ev["payload"]["item"]["kind"] == "subagent"
                    && ev["payload"]["item"]["childThreadId"] == "codex-child-beta"
                {
                    assert_eq!(ev["payload"]["item"]["status"], "in_progress");
                    replayed_beta_started = true;
                }
                if ty == "agent.thread.started"
                    && ev["payload"]["thread"]["id"] == "codex-child-beta"
                {
                    replayed_beta_thread = true;
                }
                if ty == "agent.item.completed" && ev["payload"]["item"]["kind"] == "subagent" {
                    assert_eq!(ev["payload"]["item"]["status"], "completed");
                    if let Some(cid) = ev["payload"]["item"]["childThreadId"].as_str() {
                        replayed_completed_children.insert(cid.to_string());
                    }
                }
                if ty == "agent.turn.completed" {
                    replayed_turn_completed = true;
                }
            }
        }
    }
    let _ = ws2.close(None).await;

    assert!(
        replayed_todo_2_of_4,
        "WS replay must carry todo 1->2 transition"
    );
    assert!(
        replayed_beta_started,
        "WS replay must carry second child start"
    );
    assert!(
        replayed_beta_thread,
        "WS replay must carry second child thread"
    );
    assert_eq!(
        replayed_completed_children,
        BTreeSet::from([
            "codex-child-alpha".to_string(),
            "codex-child-beta".to_string(),
        ])
    );

    let (paged_st, paged_snap) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot?turns=1"),
        None,
    )
    .await
    .expect("paged snapshot");
    assert_eq!(paged_st, StatusCode::OK);

    for snap in [&final_snap, &paged_snap] {
        let items = snap["items"].as_array().expect("snapshot items");
        let todo_items: Vec<&Value> = items
            .iter()
            .filter(|entry| entry["item"]["kind"] == "todo_list")
            .collect();
        assert_eq!(
            todo_items.len(),
            1,
            "must keep single in-place todo_list item"
        );
        assert_eq!(
            todo_items[0]["item"]["id"].as_str(),
            Some(todo_item_id.as_str())
        );
        assert_eq!(todo_items[0]["item"]["status"], "completed");
        assert_eq!(
            todo_items[0]["item"]["todos"]
                .as_array()
                .expect("todos")
                .len(),
            4
        );
        assert_eq!(completed_todo_count(&todo_items[0]["item"]), 2);

        let subagent_items: Vec<&Value> = items
            .iter()
            .filter(|entry| entry["item"]["kind"] == "subagent")
            .collect();
        assert_eq!(subagent_items.len(), 2, "must persist both subagent items");
        let snap_child_ids: BTreeSet<String> = subagent_items
            .iter()
            .filter_map(|entry| {
                entry["item"]["childThreadId"]
                    .as_str()
                    .map(ToString::to_string)
            })
            .collect();
        assert_eq!(snap_child_ids, replayed_completed_children);
        for sub in &subagent_items {
            assert_eq!(sub["item"]["status"], "completed");
            assert!(sub["item"].get("prompt").is_none());
            if sub["item"]["childThreadId"] == "codex-child-alpha" {
                assert_eq!(sub["item"]["summary"], "Alpha audit complete");
            }
        }

        let threads = snap["threads"].as_array().expect("snapshot threads");
        let root_id = snap["session"]["rootThreadId"]
            .as_str()
            .expect("root thread");
        let child_threads: BTreeSet<String> = threads
            .iter()
            .filter(|t| t["parentThreadId"].as_str() == Some(root_id))
            .filter_map(|t| t["id"].as_str().map(ToString::to_string))
            .collect();
        assert_eq!(child_threads, replayed_completed_children);

        assert!(
            snap["workItems"].as_array().expect("workItems").is_empty(),
            "provider todo_list must never be promoted into persistent workItems"
        );
    }

    let (detail_st, detail_body) =
        http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None)
            .await
            .expect("session detail");
    assert_eq!(detail_st, StatusCode::OK);
    let detail_todos: Vec<&Value> = detail_body["items"]
        .as_array()
        .expect("detail items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(detail_todos.len(), 1);
    assert_eq!(completed_todo_count(&detail_todos[0]["item"]), 2);
    let detail_child_ids: BTreeSet<String> = detail_body["items"]
        .as_array()
        .expect("detail items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "subagent")
        .filter_map(|entry| {
            entry["item"]["childThreadId"]
                .as_str()
                .map(ToString::to_string)
        })
        .collect();
    assert_eq!(detail_child_ids, replayed_completed_children);

    srv.shutdown().await;

    let restarted = spawn_test_server(&root, root.join("fake-codex")).await;
    let (restart_st, restart_snap) = http_req(
        restarted.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("restarted snapshot");
    assert_eq!(restart_st, StatusCode::OK);
    let restart_todos: Vec<&Value> = restart_snap["items"]
        .as_array()
        .expect("restart items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(restart_todos.len(), 1);
    assert_eq!(
        restart_todos[0]["item"]["id"].as_str(),
        Some(todo_item_id.as_str())
    );
    assert_eq!(completed_todo_count(&restart_todos[0]["item"]), 2);
    let restart_child_ids: BTreeSet<String> = restart_snap["items"]
        .as_array()
        .expect("restart items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "subagent")
        .filter_map(|entry| {
            entry["item"]["childThreadId"]
                .as_str()
                .map(ToString::to_string)
        })
        .collect();
    assert_eq!(restart_child_ids, replayed_completed_children);
    assert!(
        restart_snap["workItems"]
            .as_array()
            .expect("restart workItems")
            .is_empty()
    );
    restarted.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn claude_c51_todos_subagents_ignore_failed_writes_and_shell_tasks_across_reconnect() {
    let root = unique_temp_dir("claude-c51");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let gate_file = root.join("release.gate");
    let fake_cli = root.join("fake-claude");
    let script = format!(
        "#!/bin/sh\n\
printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-todo-1\",\"name\":\"TodoWrite\",\"input\":{{\"todos\":[{{\"id\":\"a\",\"content\":\"Collect trace\",\"status\":\"completed\"}},{{\"id\":\"b\",\"content\":\"Wire parser\",\"status\":\"in_progress\"}},{{\"id\":\"c\",\"content\":\"Verify WS replay\",\"status\":\"pending\"}},{{\"id\":\"d\",\"content\":\"Check snapshot\",\"status\":\"pending\"}}]}}}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-todo-1\",\"is_error\":false,\"content\":\"Todos updated\"}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-todo-denied\",\"name\":\"TodoWrite\",\"input\":{{\"todos\":[{{\"id\":\"a\",\"content\":\"Collect trace\",\"status\":\"completed\"}},{{\"id\":\"b\",\"content\":\"Wire parser\",\"status\":\"completed\"}},{{\"id\":\"c\",\"content\":\"Verify WS replay\",\"status\":\"completed\"}},{{\"id\":\"d\",\"content\":\"Check snapshot\",\"status\":\"completed\"}}]}}}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-todo-denied\",\"is_error\":true,\"content\":\"Permission denied\"}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"bash-bg-99\",\"task_type\":\"local_bash\",\"description\":\"Background cargo check\"}}'\n\
printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"claude-child-1\",\"name\":\"Agent\",\"input\":{{\"description\":\"Duplicate title worker\",\"subagent_type\":\"research\",\"prompt\":\"private prompt 1\"}}}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"task-agent-1\",\"tool_use_id\":\"claude-child-1\",\"task_type\":\"local_agent\",\"description\":\"Duplicate title worker\"}}'\n\
while [ ! -f \"{gate}\" ]; do sleep 0.05; done\n\
printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-todo-2\",\"name\":\"TodoWrite\",\"input\":{{\"todos\":[{{\"id\":\"a\",\"content\":\"Collect trace\",\"status\":\"completed\"}},{{\"id\":\"b\",\"content\":\"Wire parser\",\"status\":\"completed\"}},{{\"id\":\"c\",\"content\":\"Verify WS replay\",\"status\":\"in_progress\"}},{{\"id\":\"d\",\"content\":\"Check snapshot\",\"status\":\"pending\"}}]}}}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-todo-2\",\"is_error\":false,\"content\":\"Todos updated\"}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"claude-child-2\",\"name\":\"Agent\",\"input\":{{\"description\":\"Duplicate title worker\",\"subagent_type\":\"research\",\"prompt\":\"private prompt 2\"}}}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"task_notification\",\"task_id\":\"task-agent-1\",\"tool_use_id\":\"claude-child-1\",\"status\":\"completed\",\"summary\":\"First child verified\",\"usage\":{{\"total_tokens\":512,\"tool_uses\":3,\"duration_ms\":900}}}}'\n\
printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"claude-child-1\",\"is_error\":false,\"content\":\"Reworded duplicate summary must not overwrite\"}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"claude-child-2\",\"is_error\":false,\"content\":\"Second child verified\"}}]}},\"tool_use_result\":{{\"agentId\":\"task-agent-2\",\"status\":\"completed\",\"totalTokens\":770,\"totalToolUseCount\":4,\"totalDurationMs\":1150}}}}'\n\
printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"task_progress\",\"task_id\":\"task-agent-1\",\"tool_use_id\":\"claude-child-1\",\"description\":\"Late stale progress\"}}'\n\
printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Claude C51 finished\",\"session_id\":\"claude-c51-sess\"}}'\n",
        gate = gate_file.display(),
    );
    write_executable(&fake_cli, &script);

    let srv = spawn_test_server(&root, fake_cli).await;
    let port = srv.port();
    let (mut ws1, _) = connect_ws(port, None).await;

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "Run Claude C51 check",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create claude session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let mut disconnect_seq: u64 = 0;
    let mut pre_disconnect_todo_id: Option<String> = None;
    let mut saw_child1_started = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        if pre_disconnect_todo_id.is_some() && saw_child1_started {
            break;
        }
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_millis(250), ws1.next()).await
        else {
            continue;
        };
        if let Ok(txt) = msg.to_text()
            && let Ok(frame) = serde_json::from_str::<Value>(txt)
            && let Some(events) = frame["events"].as_array()
        {
            for ev in events {
                if let Some(seq) = ev["seq"].as_u64() {
                    disconnect_seq = disconnect_seq.max(seq);
                }
                if ev["sessionId"] != sid {
                    continue;
                }
                let ty = ev["type"].as_str().unwrap_or("");
                if ty == "agent.item.started" && ev["payload"]["item"]["kind"] == "todo_list" {
                    assert_eq!(
                        ev["payload"]["item"]["todos"]
                            .as_array()
                            .expect("todos")
                            .len(),
                        4
                    );
                    assert_eq!(completed_todo_count(&ev["payload"]["item"]), 1);
                    pre_disconnect_todo_id = ev["payload"]["item"]["id"]
                        .as_str()
                        .map(ToString::to_string);
                }
                if ty == "agent.item.started" && ev["payload"]["item"]["kind"] == "subagent" {
                    assert_ne!(
                        ev["payload"]["item"]["childThreadId"].as_str(),
                        Some("bash-bg-99"),
                        "shell background task must never be emitted as subagent"
                    );
                    if ev["payload"]["item"]["childThreadId"] == "claude-child-1" {
                        saw_child1_started = true;
                    }
                }
            }
        }
    }
    let todo_item_id = pre_disconnect_todo_id.expect("todo_list started before disconnect");
    assert!(
        saw_child1_started,
        "expected claude-child-1 started before disconnect"
    );

    let _ = ws1.close(None).await;
    drop(ws1);

    fs::write(&gate_file, "go").expect("release gate");
    let snap = wait_for_session_idle(port, &sid).await;

    let (mut ws2, _) = connect_ws(port, Some(disconnect_seq)).await;
    let mut replayed_todo_2_of_4 = false;
    let mut replayed_child_ids: BTreeSet<String> = BTreeSet::new();
    let mut replayed_done = false;
    let replay_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < replay_deadline && !replayed_done {
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_millis(250), ws2.next()).await
        else {
            continue;
        };
        if let Ok(txt) = msg.to_text()
            && let Ok(frame) = serde_json::from_str::<Value>(txt)
            && let Some(events) = frame["events"].as_array()
        {
            for ev in events {
                if ev["sessionId"] != sid {
                    continue;
                }
                let ty = ev["type"].as_str().unwrap_or("");
                if matches!(ty, "agent.item.updated" | "agent.item.completed")
                    && ev["payload"]["item"]["kind"] == "todo_list"
                {
                    assert_eq!(
                        ev["payload"]["item"]["id"].as_str(),
                        Some(todo_item_id.as_str())
                    );
                    assert_ne!(
                        completed_todo_count(&ev["payload"]["item"]),
                        4,
                        "errored TodoWrite must never take effect"
                    );
                    if completed_todo_count(&ev["payload"]["item"]) == 2 {
                        replayed_todo_2_of_4 = true;
                    }
                }
                if ty == "agent.item.completed" && ev["payload"]["item"]["kind"] == "subagent" {
                    assert_eq!(ev["payload"]["item"]["status"], "completed");
                    if let Some(cid) = ev["payload"]["item"]["childThreadId"].as_str() {
                        replayed_child_ids.insert(cid.to_string());
                    }
                }
                if ty == "agent.turn.completed" {
                    replayed_done = true;
                }
            }
        }
    }
    let _ = ws2.close(None).await;

    assert!(
        replayed_todo_2_of_4,
        "replayed todo_list must show 2/4 completed"
    );
    assert_eq!(
        replayed_child_ids,
        BTreeSet::from(["claude-child-1".to_string(), "claude-child-2".to_string()])
    );

    let items = snap["items"].as_array().expect("snapshot items");
    let todo_items: Vec<&Value> = items
        .iter()
        .filter(|entry| entry["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(todo_items.len(), 1);
    assert_eq!(
        todo_items[0]["item"]["id"].as_str(),
        Some(todo_item_id.as_str())
    );
    assert_eq!(todo_items[0]["item"]["status"], "completed");
    assert_eq!(
        todo_items[0]["item"]["todos"]
            .as_array()
            .expect("todos")
            .len(),
        4
    );
    assert_eq!(completed_todo_count(&todo_items[0]["item"]), 2);

    let subagents: Vec<&Value> = items
        .iter()
        .filter(|entry| entry["item"]["kind"] == "subagent")
        .collect();
    assert_eq!(
        subagents.len(),
        2,
        "two distinct subagent ids with identical descriptions must stay separate"
    );
    for sub in &subagents {
        assert_eq!(sub["item"]["status"], "completed");
        assert!(sub["item"].get("prompt").is_none());
        assert!(sub["item"]["stats"]["totalTokens"].as_u64().is_some());
    }
    let child_ids: BTreeSet<String> = subagents
        .iter()
        .filter_map(|entry| {
            entry["item"]["childThreadId"]
                .as_str()
                .map(ToString::to_string)
        })
        .collect();
    assert_eq!(child_ids, replayed_child_ids);
    let claude_first = subagents
        .iter()
        .find(|entry| entry["item"]["childThreadId"] == "claude-child-1")
        .expect("claude-child-1");
    assert_eq!(claude_first["item"]["summary"], "First child verified");
    assert!(!child_ids.contains("bash-bg-99"));
    assert!(snap["workItems"].as_array().expect("workItems").is_empty());

    let (detail_st, detail_body) =
        http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None)
            .await
            .expect("session detail");
    assert_eq!(detail_st, StatusCode::OK);
    let detail_todos: Vec<&Value> = detail_body["items"]
        .as_array()
        .expect("detail items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(detail_todos.len(), 1);
    assert_eq!(completed_todo_count(&detail_todos[0]["item"]), 2);
    let detail_child_ids: BTreeSet<String> = detail_body["items"]
        .as_array()
        .expect("detail items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "subagent")
        .filter_map(|entry| {
            entry["item"]["childThreadId"]
                .as_str()
                .map(ToString::to_string)
        })
        .collect();
    assert_eq!(detail_child_ids, replayed_child_ids);

    srv.shutdown().await;

    let restarted = spawn_test_server(&root, root.join("fake-claude")).await;
    let (restart_st, restart_snap) = http_req(
        restarted.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("restarted snapshot");
    assert_eq!(restart_st, StatusCode::OK);
    let restart_todos: Vec<&Value> = restart_snap["items"]
        .as_array()
        .expect("restart items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(restart_todos.len(), 1);
    assert_eq!(
        restart_todos[0]["item"]["id"].as_str(),
        Some(todo_item_id.as_str())
    );
    assert_eq!(completed_todo_count(&restart_todos[0]["item"]), 2);
    let restart_child_ids: BTreeSet<String> = restart_snap["items"]
        .as_array()
        .expect("restart items")
        .iter()
        .filter(|entry| entry["item"]["kind"] == "subagent")
        .filter_map(|entry| {
            entry["item"]["childThreadId"]
                .as_str()
                .map(ToString::to_string)
        })
        .collect();
    assert_eq!(restart_child_ids, replayed_child_ids);
    assert!(
        restart_snap["workItems"]
            .as_array()
            .expect("restart workItems")
            .is_empty()
    );
    restarted.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn negative_guards_no_text_promotion_no_spawn_completion_promotion_and_denied_side_effects_zero()
 {
    assert_eq!(
        SupportedProvider::Claude.live_todo_stream_support(),
        StructuredProgressSupport::Supported
    );
    assert_eq!(
        SupportedProvider::Claude.live_subagent_stream_support(),
        StructuredProgressSupport::Supported
    );
    assert_eq!(
        SupportedProvider::Codex.live_todo_stream_support(),
        StructuredProgressSupport::Supported
    );
    assert_eq!(
        SupportedProvider::Codex.live_subagent_stream_support(),
        StructuredProgressSupport::Supported
    );
    assert_eq!(
        SupportedProvider::Agy.live_todo_stream_support(),
        StructuredProgressSupport::Supported
    );
    assert_eq!(
        SupportedProvider::Agy.live_subagent_stream_support(),
        StructuredProgressSupport::Unsupported
    );
    assert_eq!(
        SupportedProvider::Grok.live_todo_stream_support(),
        StructuredProgressSupport::Supported
    );
    assert_eq!(
        SupportedProvider::Grok.live_subagent_stream_support(),
        StructuredProgressSupport::Supported
    );

    let root = unique_temp_dir("c51-negatives");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let fake_codex = root.join("fake-codex-neg");
    let codex_script = "#!/bin/sh\n\
printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"codex-neg-root\"}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"spawn-only\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"completed\",\"receiver_thread_ids\":[\"unconfirmed-child\"],\"agents_states\":{\"unconfirmed-child\":{\"status\":\"running\"}}}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"wait-fail-no-state\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"failed\",\"receiver_thread_ids\":[\"unconfirmed-child\"]}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"spawn-declined\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"declined\",\"receiver_thread_ids\":[\"declined-codex-child\"]}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"msg-plain\",\"type\":\"agent_message\",\"text\":\"1. Do thing one\\n2. Do thing two\\n3. Do thing three\"}}'\n\
printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":20,\"output_tokens\":10}}'\n";
    write_executable(&fake_codex, codex_script);

    let srv = spawn_test_server(&root, fake_codex).await;
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "text": "Negative control",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create codex neg session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_idle(port, &sid).await;
    let items = snap["items"].as_array().expect("items");

    assert_eq!(
        items
            .iter()
            .filter(|e| e["item"]["kind"] == "todo_list")
            .count(),
        0,
        "numbered markdown text must never be promoted into todo_list"
    );
    let subagents: Vec<&Value> = items
        .iter()
        .filter(|e| e["item"]["kind"] == "subagent")
        .collect();
    assert_eq!(subagents.len(), 2);
    let unconfirmed = subagents
        .iter()
        .find(|e| e["item"]["childThreadId"] == "unconfirmed-child")
        .expect("unconfirmed child");
    assert_eq!(
        unconfirmed["item"]["status"], "in_progress",
        "spawn_agent completion, failed wait without state, and turn end must keep child in_progress"
    );
    let declined_codex = subagents
        .iter()
        .find(|e| e["item"]["childThreadId"] == "declined-codex-child")
        .expect("declined codex child");
    assert_eq!(declined_codex["item"]["status"], "declined");
    let threads_neg = snap["threads"].as_array().expect("threads");
    assert!(
        threads_neg.iter().any(|t| t["id"] == "unconfirmed-child"),
        "actually started child must have thread row"
    );
    assert!(
        !threads_neg
            .iter()
            .any(|t| t["id"] == "declined-codex-child"),
        "declined spawn_agent must never create child thread"
    );
    assert!(snap["workItems"].as_array().expect("workItems").is_empty());

    let fake_codex_empty = root.join("fake-codex-empty-todo");
    let empty_script = "#!/bin/sh\n\
printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"codex-empty-root\"}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"todo-empty\",\"type\":\"todo_list\",\"items\":[]}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"msg-empty\",\"type\":\"agent_message\",\"text\":\"Explicit zero todos\"}}'\n\
printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}'\n";
    write_executable(&fake_codex_empty, empty_script);
    srv.set_test_provider_bin(Some(fake_codex_empty));

    let (st2, created2) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "text": "Explicit empty list",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create empty-todo session");
    assert_eq!(st2, StatusCode::CREATED);
    let sid2 = created2["sessionId"].as_str().expect("sid2").to_string();
    let snap2 = wait_for_session_idle(port, &sid2).await;
    let todos2: Vec<&Value> = snap2["items"]
        .as_array()
        .expect("items2")
        .iter()
        .filter(|e| e["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(
        todos2.len(),
        1,
        "explicit empty todo_list must be recorded as actual 0"
    );
    assert!(
        todos2[0]["item"]["todos"]
            .as_array()
            .expect("todos")
            .is_empty()
    );

    let fake_claude_denied = root.join("fake-claude-denied");
    let denied_script = "#!/bin/sh\n\
printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"tu-deny-todo\",\"name\":\"TodoWrite\",\"input\":{\"todos\":[{\"content\":\"Should not persist\",\"status\":\"completed\"}]}},{\"type\":\"tool_use\",\"id\":\"tu-deny-agent\",\"name\":\"Agent\",\"input\":{\"description\":\"Blocked child\",\"subagent_type\":\"worker\"}}]}}'\n\
printf '%s\\n' '{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"tu-deny-todo\",\"is_error\":true,\"content\":\"Permission denied\"},{\"type\":\"tool_result\",\"tool_use_id\":\"tu-deny-agent\",\"is_error\":true,\"content\":\"Permission denied\"}]}}'\n\
printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Handled denials\",\"session_id\":\"claude-deny-1\"}'\n";
    write_executable(&fake_claude_denied, denied_script);
    srv.set_test_provider_bin(Some(fake_claude_denied));

    let (mut ws_deny, _) = connect_ws(port, None).await;
    let (st3, created3) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "Denied actions",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create denied session");
    assert_eq!(st3, StatusCode::CREATED);
    let sid3 = created3["sessionId"].as_str().expect("sid3").to_string();
    let snap3 = wait_for_session_idle(port, &sid3).await;

    let mut deny_ws_subagent_started = 0usize;
    let mut deny_ws_thread_started = 0usize;
    let mut deny_ws_subagent_declined = 0usize;
    let mut deny_ws_turn_done = false;
    let deny_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deny_deadline && !deny_ws_turn_done {
        let Ok(Some(Ok(msg))) =
            tokio::time::timeout(Duration::from_millis(250), ws_deny.next()).await
        else {
            continue;
        };
        if let Ok(txt) = msg.to_text()
            && let Ok(frame) = serde_json::from_str::<Value>(txt)
            && let Some(events) = frame["events"].as_array()
        {
            for ev in events {
                if ev["sessionId"] != sid3 {
                    continue;
                }
                let ty = ev["type"].as_str().unwrap_or("");
                if ty == "agent.item.started" && ev["payload"]["item"]["kind"] == "subagent" {
                    deny_ws_subagent_started += 1;
                }
                if ty == "agent.thread.started" {
                    deny_ws_thread_started += 1;
                }
                if ty == "agent.item.completed"
                    && ev["payload"]["item"]["kind"] == "subagent"
                    && ev["payload"]["item"]["status"] == "declined"
                {
                    deny_ws_subagent_declined += 1;
                }
                if ty == "agent.turn.completed" {
                    deny_ws_turn_done = true;
                }
            }
        }
    }
    let _ = ws_deny.close(None).await;

    assert_eq!(
        deny_ws_subagent_started, 0,
        "denied Agent request must emit 0 in_progress subagent starts"
    );
    assert_eq!(
        deny_ws_thread_started, 0,
        "denied Agent request must emit 0 agent.thread.started events"
    );
    assert_eq!(
        deny_ws_subagent_declined, 1,
        "denied Agent request must preserve declined record over WS"
    );

    let items3 = snap3["items"].as_array().expect("items3");
    assert_eq!(
        items3
            .iter()
            .filter(|e| e["item"]["kind"] == "todo_list")
            .count(),
        0,
        "denied TodoWrite must leave 0 todo_list items"
    );
    let sub3: Vec<&Value> = items3
        .iter()
        .filter(|e| e["item"]["kind"] == "subagent")
        .collect();
    assert_eq!(sub3.len(), 1);
    assert_eq!(sub3[0]["item"]["status"], "declined");
    let threads3 = snap3["threads"].as_array().expect("threads3");
    let root3 = snap3["session"]["rootThreadId"].as_str().expect("root3");
    let child_threads3 = threads3
        .iter()
        .filter(|t| t["parentThreadId"].as_str() == Some(root3))
        .count();
    assert_eq!(
        child_threads3, 0,
        "denied Agent request must persist 0 child threads in snapshot"
    );
    assert!(snap3["workItems"].as_array().expect("workItems").is_empty());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn claude_cross_turn_partial_task_update_preserves_four_ids_across_restart_without_work_items()
 {
    let root = unique_temp_dir("claude-cross-turn-todo");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let turn_counter = root.join("turn.count");
    let fake_cli = root.join("fake-claude-cross-turn");
    let script = format!(
        "#!/bin/sh\n\
if [ ! -f \"{counter}\" ]; then\n\
  echo 1 > \"{counter}\"\n\
  printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-c1\",\"name\":\"TaskCreate\",\"input\":{{\"subject\":\"Item one\"}}}},{{\"type\":\"tool_use\",\"id\":\"tu-c2\",\"name\":\"TaskCreate\",\"input\":{{\"subject\":\"Item two\"}}}},{{\"type\":\"tool_use\",\"id\":\"tu-c3\",\"name\":\"TaskCreate\",\"input\":{{\"subject\":\"Item three\"}}}},{{\"type\":\"tool_use\",\"id\":\"tu-c4\",\"name\":\"TaskCreate\",\"input\":{{\"subject\":\"Item four\"}}}}]}}}}'\n\
  printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-c1\",\"is_error\":false,\"content\":\"Task #1 created\"}},{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-c2\",\"is_error\":false,\"content\":\"created without explicit id\"}},{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-c3\",\"is_error\":false,\"content\":\"Task #3 created\"}},{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-c4\",\"is_error\":false,\"content\":\"Task #4 created\"}}]}}}}'\n\
  printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-u1\",\"name\":\"TaskUpdate\",\"input\":{{\"taskId\":\"1\",\"status\":\"completed\"}}}}]}}}}'\n\
  printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-u1\",\"is_error\":false,\"content\":\"updated\"}}]}}}}'\n\
  printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Turn 1 done\",\"session_id\":\"cross-turn-sess\"}}'\n\
else\n\
  printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-u2\",\"name\":\"TaskUpdate\",\"input\":{{\"taskId\":\"2\",\"status\":\"completed\"}}}}]}}}}'\n\
  printf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-u2\",\"is_error\":false,\"content\":\"updated\"}}]}}}}'\n\
  printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Turn 2 done\",\"session_id\":\"cross-turn-sess\"}}'\n\
fi\n",
        counter = turn_counter.display(),
    );
    write_executable(&fake_cli, &script);

    let srv1 = spawn_test_server(&root, fake_cli.clone()).await;
    let (st, created) = http_req(
        srv1.port(),
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "Create four tasks and finish first",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create turn 1 session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap1 = wait_for_session_idle(srv1.port(), &sid).await;
    let todos1: Vec<&Value> = snap1["items"]
        .as_array()
        .expect("items1")
        .iter()
        .filter(|e| e["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(todos1.len(), 1);
    assert_eq!(todos1[0]["item"]["todos"].as_array().unwrap().len(), 4);
    assert_eq!(completed_todo_count(&todos1[0]["item"]), 1);
    let ids1: Vec<&str> = todos1[0]["item"]["todos"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["id"].as_str())
        .collect();
    assert_eq!(ids1, vec!["1", "2", "3", "4"]);
    assert!(snap1["workItems"].as_array().expect("workItems").is_empty());
    srv1.shutdown().await;

    let srv2 = spawn_test_server(&root, fake_cli).await;
    let (st2, _) = http_req(
        srv2.port(),
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Finish second task only" })),
    )
    .await
    .expect("send turn 2");
    assert!(st2.is_success(), "turn 2 message failed: {st2}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let snap2 = loop {
        let (_, snap) = http_req(
            srv2.port(),
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await
        .expect("snap2");
        if snap["session"]["status"] == "idle"
            && snap["turns"].as_array().is_some_and(|t| t.len() >= 2)
        {
            break snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "turn 2 did not finish: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    let todos2: Vec<&Value> = snap2["items"]
        .as_array()
        .expect("items2")
        .iter()
        .filter(|e| e["item"]["kind"] == "todo_list")
        .collect();
    assert_eq!(todos2.len(), 2);
    let latest_todo = todos2.last().expect("latest todo");
    assert_eq!(latest_todo["item"]["todos"].as_array().unwrap().len(), 4);
    assert_eq!(completed_todo_count(&latest_todo["item"]), 2);
    let ids2: Vec<&str> = latest_todo["item"]["todos"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["id"].as_str())
        .collect();
    assert_eq!(ids2, vec!["1", "2", "3", "4"]);
    assert!(snap2["workItems"].as_array().expect("workItems").is_empty());

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn codex_cross_turn_child_wait_completes_original_item_without_duplicate_card() {
    let root = unique_temp_dir("c51-codex-cross-turn-child");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let fake_codex_turn1 = root.join("fake-codex-turn1");
    let turn1_script = "#!/bin/sh\n\
printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"codex-ct-root\"}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"spawn-ct\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"completed\",\"agent_type\":\"explorer\",\"description\":\"Cross-turn worker\",\"receiver_thread_ids\":[\"codex-ct-child\"],\"agents_states\":{\"codex-ct-child\":{\"status\":\"running\"}}}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"msg-ct-1\",\"type\":\"agent_message\",\"text\":\"Spawned background worker.\"}}'\n\
printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}'\n";
    write_executable(&fake_codex_turn1, turn1_script);

    let fake_codex_turn2 = root.join("fake-codex-turn2");
    let turn2_script = "#!/bin/sh\n\
printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"codex-ct-root\"}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"wait-ct\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-ct-child\"],\"agents_states\":{\"codex-ct-child\":{\"status\":\"completed\",\"message\":\"Cross-turn worker finished cleanly\",\"stats\":{\"total_tokens\":320,\"tool_uses\":4,\"duration_ms\":910}}}}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"msg-ct-2\",\"type\":\"agent_message\",\"text\":\"Worker completed.\"}}'\n\
printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":12,\"output_tokens\":6}}'\n";
    write_executable(&fake_codex_turn2, turn2_script);

    let srv = spawn_test_server(&root, fake_codex_turn1).await;
    let port = srv.port();

    let (st1, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "text": "Spawn child that outlives turn 1",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create codex cross-turn session");
    assert_eq!(st1, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let snap1 = wait_for_session_idle(port, &sid).await;
    let subagents1: Vec<&Value> = snap1["items"]
        .as_array()
        .expect("items1")
        .iter()
        .filter(|e| e["item"]["kind"] == "subagent")
        .collect();
    assert_eq!(subagents1.len(), 1);
    let orig_item_id = subagents1[0]["item"]["id"]
        .as_str()
        .expect("orig item id")
        .to_string();
    let orig_turn_id = subagents1[0]["turnId"]
        .as_str()
        .expect("orig turn id")
        .to_string();
    assert_eq!(subagents1[0]["item"]["status"], "in_progress");
    assert_eq!(subagents1[0]["item"]["childThreadId"], "codex-ct-child");
    assert_eq!(subagents1[0]["item"]["agentType"], "explorer");
    assert_eq!(subagents1[0]["item"]["description"], "Cross-turn worker");

    srv.set_test_provider_bin(Some(fake_codex_turn2));
    let (st2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Wait for background worker" })),
    )
    .await
    .expect("send turn 2");
    assert!(st2.is_success(), "turn 2 message failed: {st2}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let snap2 = loop {
        let (_, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await
        .expect("snap2");
        if snap["session"]["status"] == "idle"
            && snap["turns"].as_array().is_some_and(|t| t.len() >= 2)
        {
            break snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "turn 2 did not finish: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    let subagents2: Vec<&Value> = snap2["items"]
        .as_array()
        .expect("items2")
        .iter()
        .filter(|e| e["item"]["kind"] == "subagent")
        .collect();
    assert_eq!(
        subagents2.len(),
        1,
        "cross-turn child completion must update original item without creating a duplicate card: {subagents2:?}"
    );
    assert_eq!(subagents2[0]["item"]["id"], orig_item_id);
    assert_eq!(subagents2[0]["turnId"], orig_turn_id);
    assert_eq!(subagents2[0]["item"]["status"], "completed");
    assert_eq!(subagents2[0]["item"]["agentType"], "explorer");
    assert_eq!(subagents2[0]["item"]["description"], "Cross-turn worker");
    assert_eq!(
        subagents2[0]["item"]["summary"],
        "Cross-turn worker finished cleanly"
    );
    assert_eq!(subagents2[0]["item"]["stats"]["totalTokens"], 320);

    let child_threads: Vec<&Value> = snap2["threads"]
        .as_array()
        .expect("threads2")
        .iter()
        .filter(|t| t["id"] == "codex-ct-child")
        .collect();
    assert_eq!(child_threads.len(), 1);
    assert_eq!(child_threads[0]["parentItemId"], orig_item_id);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn codex_exec_collab_tool_call_children_close_once_at_turn_end() {
    let recorded = r#"{"type": "thread.started", "thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc"}
{"type": "turn.started"}
{"type": "item.started", "item": {"id": "item_2", "type": "collab_tool_call", "tool": "spawn_agent", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": ["01a2cf78-884d-7341-be24-681459ef837e"], "prompt": null, "agents_states": {}, "status": "in_progress"}}
{"type": "item.completed", "item": {"id": "item_2", "type": "collab_tool_call", "tool": "spawn_agent", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": ["01a2cf78-884d-7341-be24-681459ef837e"], "prompt": null, "agents_states": {}, "status": "completed"}}
{"type": "item.started", "item": {"id": "item_3", "type": "collab_tool_call", "tool": "spawn_agent", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": ["01a2cf78-9195-7932-8708-986810a10d55"], "prompt": null, "agents_states": {}, "status": "in_progress"}}
{"type": "item.completed", "item": {"id": "item_3", "type": "collab_tool_call", "tool": "spawn_agent", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": ["01a2cf78-9195-7932-8708-986810a10d55"], "prompt": null, "agents_states": {}, "status": "completed"}}
{"type": "item.started", "item": {"id": "item_4", "type": "collab_tool_call", "tool": "wait", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": [], "prompt": null, "agents_states": {}, "status": "in_progress"}}
{"type": "item.started", "item": {"id": "item_5", "type": "sub_agent_activity", "kind": "completed"}}
{"type": "item.completed", "item": {"id": "item_5", "type": "sub_agent_activity", "kind": "completed"}}
RERUN
{"type": "item.completed", "item": {"id": "item_4", "type": "collab_tool_call", "tool": "wait", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": [], "prompt": null, "agents_states": {}, "status": "completed"}}
{"type": "item.started", "item": {"id": "item_6", "type": "collab_tool_call", "tool": "wait", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": [], "prompt": null, "agents_states": {}, "status": "in_progress"}}
{"type": "item.started", "item": {"id": "item_7", "type": "sub_agent_activity", "kind": "completed"}}
{"type": "item.completed", "item": {"id": "item_7", "type": "sub_agent_activity", "kind": "completed"}}
{"type": "item.completed", "item": {"id": "item_6", "type": "collab_tool_call", "tool": "wait", "sender_thread_id": "01a2cf78-7424-7d41-8007-84f599720dbc", "receiver_thread_ids": [], "prompt": null, "agents_states": {}, "status": "completed"}}
{"type": "item.completed", "item": {"id": "item_8", "type": "agent_message", "text": "alpha.txt = 20195, beta.txt = 21588", "phase": "final_answer"}}
{"type": "turn.completed", "usage": {"input_tokens": 83198, "cached_input_tokens": 77478, "cache_write_input_tokens": 0, "output_tokens": 197, "reasoning_output_tokens": 0}}"#;
    let rerun = r#"{"type": "item.started", "item": {"id": "item_5b", "type": "sub_agent_activity", "kind": "interacted"}}
{"type": "item.completed", "item": {"id": "item_5b", "type": "sub_agent_activity", "kind": "interacted"}}
"#;
    for (inserted, expected) in [("", "completed"), (rerun, "cancelled")] {
        let root = unique_temp_dir(&format!("c51-codex-exec-{expected}"));
        let stream = recorded.replace("RERUN\n", inserted);
        let cli = root.join("fake-codex-exec");
        write_executable(
            &cli,
            &format!("#!/bin/sh\ncat <<'JSONL'\n{stream}\nJSONL\n"),
        );

        let srv = spawn_test_server(&root, cli).await;
        let port = srv.port();
        let (mut ws, _) = connect_ws(port, None).await;
        let (status, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({"provider": "codex", "text": "Delegate work", "cwd": root})),
        )
        .await
        .expect("create codex exec session");
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().expect("sid").to_string();

        let mut delivered: Vec<(String, String)> = Vec::new();
        let mut turn_completed = false;
        while !turn_completed {
            let frame = tokio::time::timeout(Duration::from_secs(10), ws.next())
                .await
                .expect("turn end delivered")
                .expect("ws open")
                .expect("ws frame");
            let Ok(frame) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                continue;
            };
            for event in frame["events"].as_array().into_iter().flatten() {
                if event["sessionId"] != sid {
                    continue;
                }
                let item = &event["payload"]["item"];
                turn_completed |= event["type"] == "agent.turn.completed";
                if event["type"] == "agent.item.completed" && item["kind"] == "subagent" {
                    delivered.push((
                        item["childThreadId"].as_str().expect("child").to_string(),
                        item["status"].as_str().expect("status").to_string(),
                    ));
                }
            }
        }
        let want = [
            "01a2cf78-884d-7341-be24-681459ef837e",
            "01a2cf78-9195-7932-8708-986810a10d55",
        ]
        .map(|child| (child.to_string(), expected.to_string()));
        assert_eq!(delivered, want);

        wait_for_session_idle(port, &sid).await;
        srv.shutdown().await;
        let db = af_desk_db::DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
            .expect("reopen");
        let stored: Vec<(String, String)> = db
            .list_items(&sid)
            .expect("stored items")
            .into_iter()
            .filter(|record| record.item["kind"] == "subagent")
            .map(|record| {
                let field = |key: &str| record.item[key].as_str().expect(key).to_string();
                (field("childThreadId"), field("status"))
            })
            .collect();
        db.close().expect("close");
        assert_eq!(stored, want);
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(unix)]
async fn spawn_subagent_server(root: &Path, cli: &Path) -> (tokio::process::Child, u16) {
    spawn_subagent_server_with_env(root, cli, &[]).await
}

#[cfg(unix)]
async fn spawn_subagent_server_with_env(
    root: &Path,
    cli: &Path,
    extra_env: &[(&str, &str)],
) -> (tokio::process::Child, u16) {
    use tokio::io::{AsyncBufReadExt, BufReader};

    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AFDESK_TEST_PROVIDER_BIN", cli)
        .env("HOME", root)
        .env("AFDESK_HOME", root)
        .env("AFDESK_TOKEN", TEST_TOKEN)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .envs(extra_env.iter().copied())
        .args(["--host", "127.0.0.1", "--port", "0", "--lock-home"])
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .stdout(std::process::Stdio::piped());
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()
        .expect("start server");
    let mut stdout = BufReader::new(child.stdout.as_mut().expect("stdout"));
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(15), stdout.read_line(&mut line))
        .await
        .expect("startup timeout")
        .expect("ready line");
    let ready: Value = serde_json::from_str(&line).expect("ready json");
    let port = u16::try_from(ready["port"].as_u64().expect("port")).expect("port range");
    (child, port)
}

#[cfg(unix)]
async fn shutdown_subagent_server(child: &mut tokio::process::Child) {
    let pid = child.id().expect("server pid");
    let term = std::process::Command::new("/bin/kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("send sigterm");
    assert!(term.success(), "kill -TERM {pid} failed: {term}");
    let exit = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .expect("graceful shutdown timeout")
        .expect("wait for server exit");
    assert!(exit.success(), "expected clean exit on SIGTERM, got {exit}");
}

fn collect_remaining_entries(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        out.push(path.clone());
        if path.is_dir() {
            collect_remaining_entries(&path, out);
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn subagent_snapshot_tracks_failure_interrupt_and_restart() {
    for (action, expected) in [
        ("restart", "cancelled"),
        ("interrupt", "cancelled"),
        ("fail", "failed"),
        ("complete", "completed"),
    ] {
        let root = unique_temp_dir(action);
        let cli = root.join("fake-claude");
        write_executable(
            &cli,
            r#"#!/bin/sh
for id in done a b; do
    printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"use-%s","name":"Agent","input":{"description":"Worker %s"}}]}}\n' "$id" "$id"
    printf '{"type":"system","subtype":"task_started","task_id":"task-%s","tool_use_id":"use-%s","task_type":"local_agent"}\n' "$id" "$id"
done
finish() {
    printf '{"type":"system","subtype":"task_notification","task_id":"task-%s","tool_use_id":"use-%s","status":"completed","summary":"Done"}\n' "$1" "$1"
}
finish done
i=0
while [ ! -f "$0.release" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done
[ "$(cat "$0.release")" = complete ] || exit 1
finish a
finish b
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"Done"}'
"#,
        );
        fs::create_dir_all(root.join("lock")).expect("lock dir");
        fs::create_dir_all(root.join("data")).expect("data dir");
        let (mut server, mut port) = spawn_subagent_server(&root, &cli).await;
        let (status, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({"provider":"claude","text":"Delegate work","cwd":root})),
        )
        .await
        .expect("start turn");
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().expect("session id");
        let children = |snap: &Value| {
            snap["items"]
                .as_array()
                .expect("items")
                .iter()
                .map(|entry| &entry["item"])
                .filter(|item| item["kind"] == "subagent")
                .cloned()
                .collect::<Vec<_>>()
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut initial = loop {
            let (_, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await
            .expect("snapshot");
            let items = children(&snap);
            if items.len() == 3 && items[0]["status"] == "completed" {
                break items;
            }
            assert!(tokio::time::Instant::now() < deadline, "{action}: {snap}");
            tokio::time::sleep(Duration::from_millis(30)).await;
        };
        for item in &mut initial[1..] {
            assert_eq!(item["status"], "in_progress");
            item["status"] = json!(expected);
        }
        if action == "interrupt" {
            let (status, _) = http_req(
                port,
                Method::POST,
                &format!("/api/sessions/{sid}/interrupt"),
                Some(json!({})),
            )
            .await
            .expect("interrupt");
            assert_eq!(status, StatusCode::OK);
        } else if action == "restart" {
            server.kill().await.expect("stop server");
            (server, port) = spawn_subagent_server(&root, &cli).await;
        }
        fs::write(cli.with_extension("release"), action).expect("release");
        let snap = wait_for_session_idle(port, sid).await;
        let actual = children(&snap);
        shutdown_subagent_server(&mut server).await;
        let db = af_desk_db::DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
            .expect("reopen");
        let events = db.list_events_after(0, 1000).expect("replay");
        db.close().expect("close");
        if let Err(err) = fs::remove_dir_all(&root) {
            let mut remaining = Vec::new();
            collect_remaining_entries(&root, &mut remaining);
            remaining.sort();
            panic!(
                "cleanup failed for {}: kind={:?}, err={err}, remaining={remaining:?}",
                root.display(),
                err.kind()
            );
        }
        if action == "complete" {
            for item in &mut initial[1..] {
                item["summary"] = json!("Done");
            }
        }
        assert_eq!(actual, initial, "{action}");
        for item in actual {
            let terminal: Vec<_> = events
                .iter()
                .filter(|e| {
                    e.event_type == "agent.item.completed" && e.payload["item"]["id"] == item["id"]
                })
                .collect();
            assert_eq!(terminal.len(), 1, "{action}: {item}");
            assert_eq!(terminal[0].payload["item"], item);
            assert_eq!(terminal[0].payload["sessionId"], sid);
            let entry = snap["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["item"] == item)
                .expect("snapshot item");
            assert_eq!(terminal[0].payload["turnId"], entry["turnId"]);
            assert_eq!(terminal[0].payload["threadId"], entry["threadId"]);
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_team_that_goes_quiet_times_out_and_keeps_the_answer_it_already_gave() {
    let root = unique_temp_dir("resting-team");
    for dir in ["lock", "data"] {
        fs::create_dir_all(root.join(dir)).expect("server dir");
    }
    let cli = root.join("fake-claude");
    write_executable(
        &cli,
        r#"#!/bin/sh
IFS= read -r prompt
printf '%s\n' "$prompt" > "$0.prompt"
resting='{"task_id":"resting","run_id":"run-resting","task_type":"local_agent"}'
ended='{"task_id":"ended","run_id":"run-ended","task_type":"local_agent"}'
case "$prompt" in
    *"owed follow-up"*) team="$resting,$ended" ;;
    *) team="$resting" ;;
esac
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '{"type":"system","subtype":"background_tasks_changed","tasks":[%s]}\n' "$team"
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"Waiting for the team."}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}],"waiting_task_ids":["resting"]}'
while IFS= read -r ignored; do :; done
"#,
    );
    let (mut server, port) =
        spawn_subagent_server_with_env(&root, &cli, &[("AFDESK_INACTIVITY_TIMEOUT_SECS", "1")])
            .await;
    let mut outcomes = Vec::new();
    let mut next_prompts = Vec::new();
    for prompt in ["owed follow-up", "no first report"] {
        let (status, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({"provider":"claude","autonomy":"supervised","text":prompt,"cwd":root})),
        )
        .await
        .expect("start turn");
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().expect("session id");
        let snap = wait_for_session_idle(port, sid).await;
        let shown: Vec<_> = snap["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|entry| &entry["item"])
            .filter(|item| item["kind"] != "user_message")
            .map(|item| json!([item["status"], item["text"], item["error"]["code"]]))
            .collect();
        outcomes.push(json!({"turn": snap["turns"][0]["status"], "shown": shown}));
        let (status, sent) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({"text": "what did the team say?"})),
        )
        .await
        .expect("start next turn");
        assert_eq!(status, StatusCode::OK, "{sent}");
        wait_for_session_idle(port, sid).await;
        next_prompts.push(fs::read_to_string(root.join("fake-claude.prompt")).expect("prompt"));
    }
    shutdown_subagent_server(&mut server).await;
    let _ = fs::remove_dir_all(&root);
    let timed_out_with_answer = json!({"turn": "failed", "shown": [
        ["completed", "Waiting for the team.", null],
        ["failed", null, "turn_timeout"],
    ]});
    assert_eq!(
        outcomes,
        [timed_out_with_answer.clone(), timed_out_with_answer]
    );
    for prompt in next_prompts {
        assert_eq!(
            prompt.matches("Assistant: Waiting for the team.").count(),
            1,
            "{prompt}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn idle_team_flushes_answer_early_without_killing_turn_or_duplicating_final() {
    let root = unique_temp_dir("idle-team-early-flush");
    for dir in ["lock", "data"] {
        fs::create_dir_all(root.join(dir)).expect("server dir");
    }
    let cli = root.join("fake-claude");
    let gate = root.join("wake-gate");
    write_executable(
        &cli,
        &format!(
            r#"#!/bin/sh
IFS= read -r prompt
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"resting","run_id":"run-resting","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Early leader answer."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
while [ ! -f "{}" ]; do
  printf '%s\n' '{{"type":"system","subtype":"task_progress","task_id":"shell","task_type":"local_bash"}}'
  sleep 0.05
done
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"resting","run_id":"run-wake","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-wake-1","name":"Bash","input":{{"command":"echo wake-check"}}}}]}}}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-wake-1","is_error":false,"content":"wake-check"}}]}}}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[]}}'
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Final answer after wake.","origin":{{"kind":"task-notification","runId":"run-wake"}}}}'
"#,
            gate.display()
        ),
    );
    let (mut server, port) = spawn_subagent_server_with_env(
        &root,
        &cli,
        &[
            ("AFDESK_IDLE_TEAM_FLUSH_MS", "200"),
            ("AFDESK_INACTIVITY_TIMEOUT_SECS", "15"),
        ],
    )
    .await;
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({"provider":"claude","autonomy":"supervised","text":"start idle flush","cwd":root})),
    )
    .await
    .expect("start turn");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("session id");

    let mut saw_early_while_running = false;
    let mut last_snap = Value::Null;
    for _ in 0..80 {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await
        .expect("poll session");
        if st == StatusCode::OK {
            let turn_running = snap["turns"]
                .as_array()
                .and_then(|turns| turns.first())
                .and_then(|t| t["status"].as_str())
                == Some("running");
            let has_early = snap["items"].as_array().into_iter().flatten().any(|entry| {
                entry["item"]["kind"] == "assistant_message"
                    && entry["item"]["text"] == "Early leader answer."
            });
            last_snap = snap;
            if turn_running && has_early {
                saw_early_while_running = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        saw_early_while_running,
        "early leader answer must be visible while the turn is still running: {last_snap:#}"
    );

    fs::write(&gate, "wake").expect("release gate");
    let final_snap = wait_for_session_idle(port, sid).await;
    shutdown_subagent_server(&mut server).await;
    let _ = fs::remove_dir_all(&root);

    assert_eq!(final_snap["turns"][0]["status"], "completed");
    let items = final_snap["items"].as_array().expect("items");
    let assistant_entries: Vec<&Value> = items
        .iter()
        .filter(|entry| entry["item"]["kind"] == "assistant_message")
        .collect();
    let assistant_texts: Vec<&str> = assistant_entries
        .iter()
        .filter_map(|entry| entry["item"]["text"].as_str())
        .collect();
    assert_eq!(
        assistant_texts,
        vec!["Final answer after wake."],
        "normal completion must replace the early answer with zero duplicates"
    );
    let final_entry = assistant_entries[0];
    let tool_entry = items
        .iter()
        .find(|entry| entry["item"]["kind"] == "tool_call")
        .expect("wake-up tool call must be recorded");
    assert!(
        final_entry["position"].as_i64().unwrap() > tool_entry["position"].as_i64().unwrap(),
        "final answer must move after wake-up tool card: final={final_entry:?}, tool={tool_entry:?}"
    );
    assert!(
        final_entry["createdAt"].as_str().unwrap() >= tool_entry["createdAt"].as_str().unwrap(),
        "final answer createdAt must reflect completion after tool card: final={final_entry:?}, tool={tool_entry:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn unfinished_answer_second_save_on_interrupt_moves_after_wake_tool() {
    let root = unique_temp_dir("unfinished-answer-second-save-order");
    for dir in ["lock", "data"] {
        fs::create_dir_all(root.join(dir)).expect("server dir");
    }
    let cli = root.join("fake-claude");
    let gate = root.join("wake-gate");
    let ready = root.join("second-answer-emitted");
    write_executable(
        &cli,
        &format!(
            r#"#!/bin/sh
trap 'exit 0' TERM
IFS= read -r prompt
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"resting","run_id":"run-resting","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Answer A before wake."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
while [ ! -f "{}" ]; do
  printf '%s\n' '{{"type":"system","subtype":"task_progress","task_id":"shell","task_type":"local_bash"}}'
  sleep 0.05
done
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-wake-2","name":"Bash","input":{{"command":"echo wake-second"}}}}]}}}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-wake-2","is_error":false,"content":"wake-second"}}]}}}}'
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Answer B after wake."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
touch "{}"
while true; do sleep 0.2; done
"#,
            gate.display(),
            ready.display()
        ),
    );
    let (mut server, port) = spawn_subagent_server_with_env(
        &root,
        &cli,
        &[
            ("AFDESK_IDLE_TEAM_FLUSH_MS", "200"),
            ("AFDESK_INACTIVITY_TIMEOUT_SECS", "15"),
        ],
    )
    .await;
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({"provider":"claude","autonomy":"supervised","text":"start second save order","cwd":root})),
    )
    .await
    .expect("start turn");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("session id");

    let mut saw_early_a = false;
    let mut last_snap = Value::Null;
    for _ in 0..80 {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await
        .expect("poll early answer");
        if st == StatusCode::OK {
            let turn_running = snap["turns"]
                .as_array()
                .and_then(|turns| turns.first())
                .and_then(|t| t["status"].as_str())
                == Some("running");
            let has_a = snap["items"].as_array().into_iter().flatten().any(|entry| {
                entry["item"]["kind"] == "assistant_message"
                    && entry["item"]["text"] == "Answer A before wake."
            });
            last_snap = snap;
            if turn_running && has_a {
                saw_early_a = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        saw_early_a,
        "answer A must be saved while the turn is still running: {last_snap:#}"
    );

    fs::write(&gate, "wake").expect("release gate");
    let mut saw_tool_and_ready = false;
    for _ in 0..100 {
        if ready.exists() {
            let (st, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await
            .expect("poll wake tool");
            if st == StatusCode::OK
                && snap["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|entry| entry["item"]["kind"] == "tool_call")
            {
                saw_tool_and_ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert!(
        saw_tool_and_ready,
        "wake tool call and answer B must arrive before interrupt"
    );
    tokio::time::sleep(Duration::from_millis(120)).await;

    let (int_st, int_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/interrupt"),
        None,
    )
    .await
    .expect("interrupt");
    assert_eq!(int_st, StatusCode::OK, "{int_body}");

    let final_snap = wait_for_session_idle(port, sid).await;
    shutdown_subagent_server(&mut server).await;
    let _ = fs::remove_dir_all(&root);

    assert_eq!(final_snap["turns"][0]["status"], "interrupted");
    let items = final_snap["items"].as_array().expect("items");
    let assistant_entries: Vec<&Value> = items
        .iter()
        .filter(|entry| entry["item"]["kind"] == "assistant_message")
        .collect();
    let assistant_texts: Vec<&str> = assistant_entries
        .iter()
        .filter_map(|entry| entry["item"]["text"].as_str())
        .collect();
    assert_eq!(
        assistant_texts,
        vec!["Answer B after wake."],
        "second save on interrupt must update the unfinished answer row in place"
    );
    let answer_b = assistant_entries[0];
    let tool_entry = items
        .iter()
        .find(|entry| entry["item"]["kind"] == "tool_call")
        .expect("wake tool call must be recorded");
    assert!(
        answer_b["position"].as_i64().unwrap() > tool_entry["position"].as_i64().unwrap(),
        "answer B must move after wake tool card: answer_b={answer_b:?}, tool={tool_entry:?}"
    );
    assert!(
        answer_b["createdAt"].as_str().unwrap() >= tool_entry["createdAt"].as_str().unwrap(),
        "answer B createdAt must advance to >= tool createdAt: answer_b={answer_b:?}, tool={tool_entry:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn unfinished_answer_second_save_before_when_busy_interrupt_stays_in_handoff() {
    let root = unique_temp_dir("unfinished-answer-interrupt-handoff");
    for dir in ["lock", "data"] {
        fs::create_dir_all(root.join(dir)).expect("server dir");
    }
    let cli = root.join("fake-claude");
    let gate = root.join("wake-gate");
    let ready = root.join("second-answer-emitted");
    let t2_prompt_file = root.join("t2-prompt.txt");
    write_executable(
        &cli,
        &format!(
            r#"#!/bin/sh
trap 'sleep 0.3; exit 0' TERM
IFS= read -r prompt
case "$prompt" in
  *"next steer question"*)
    printf '%s\n' "$prompt" > "{}"
    printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Turn 2 done."}}'
    exit 0
    ;;
esac
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"resting","run_id":"run-resting","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Answer A before wake."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
while [ ! -f "{}" ]; do
  printf '%s\n' '{{"type":"system","subtype":"task_progress","task_id":"shell","task_type":"local_bash"}}'
  sleep 0.05
done
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-wake-3","name":"Bash","input":{{"command":"echo wake-steer"}}}}]}}}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-wake-3","is_error":false,"content":"wake-steer"}}]}}}}'
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Answer B before steer."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
touch "{}"
while true; do sleep 0.2; done
"#,
            t2_prompt_file.display(),
            gate.display(),
            ready.display()
        ),
    );
    let (mut server, port) = spawn_subagent_server_with_env(
        &root,
        &cli,
        &[
            ("AFDESK_IDLE_TEAM_FLUSH_MS", "600"),
            ("AFDESK_INACTIVITY_TIMEOUT_SECS", "15"),
        ],
    )
    .await;
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({"provider":"claude","autonomy":"supervised","text":"start steer order","cwd":root})),
    )
    .await
    .expect("start turn");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("session id");

    let mut saw_early_a = false;
    let mut last_snap = Value::Null;
    for _ in 0..80 {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await
        .expect("poll early answer");
        if st == StatusCode::OK {
            let turn_running = snap["turns"]
                .as_array()
                .and_then(|turns| turns.first())
                .and_then(|t| t["status"].as_str())
                == Some("running");
            let has_a = snap["items"].as_array().into_iter().flatten().any(|entry| {
                entry["item"]["kind"] == "assistant_message"
                    && entry["item"]["text"] == "Answer A before wake."
            });
            last_snap = snap;
            if turn_running && has_a {
                saw_early_a = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        saw_early_a,
        "answer A must be saved while turn 1 is still running: {last_snap:#}"
    );

    fs::write(&gate, "wake").expect("release gate");
    let mut saw_tool_and_ready = false;
    for _ in 0..150 {
        if ready.exists() {
            let (st, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await
            .expect("poll wake tool");
            if st == StatusCode::OK
                && snap["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|entry| entry["item"]["kind"] == "tool_call")
            {
                saw_tool_and_ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        saw_tool_and_ready,
        "wake tool call and answer B must arrive before whenBusy=interrupt"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (msg_st, msg_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text": "next steer question", "whenBusy": "interrupt"})),
    )
    .await
    .expect("send whenBusy=interrupt message");
    assert_eq!(msg_st, StatusCode::OK, "{msg_body}");

    let final_snap = wait_for_session_idle(port, sid).await;
    let t2_prompt = fs::read_to_string(&t2_prompt_file).unwrap_or_default();
    shutdown_subagent_server(&mut server).await;
    let _ = fs::remove_dir_all(&root);

    let items = final_snap["items"].as_array().expect("items");
    let tool_entry = items
        .iter()
        .find(|entry| entry["item"]["kind"] == "tool_call")
        .expect("wake tool call must be recorded");
    let t1_id = tool_entry["turnId"].as_str().expect("turn 1 id");
    let answer_b = items
        .iter()
        .find(|entry| {
            entry["turnId"].as_str() == Some(t1_id) && entry["item"]["kind"] == "assistant_message"
        })
        .expect("turn 1 answer B must exist");
    let next_user_msg = items
        .iter()
        .find(|entry| {
            entry["item"]["kind"] == "user_message"
                && entry["item"]["input"]["text"] == "next steer question"
        })
        .expect("turn 2 user message must exist");
    assert_eq!(answer_b["item"]["text"], "Answer B before steer.");
    let tool_pos = tool_entry["position"].as_i64().unwrap();
    let answer_pos = answer_b["position"].as_i64().unwrap();
    let next_pos = next_user_msg["position"].as_i64().unwrap();
    assert!(
        tool_pos < answer_pos && answer_pos < next_pos,
        "answer B must sit strictly between wake tool and next user message: tool={tool_pos}, answer_b={answer_pos}, next_user={next_pos}, snap={final_snap:#}"
    );
    let tool_at = tool_entry["createdAt"].as_str().unwrap();
    let answer_at = answer_b["createdAt"].as_str().unwrap();
    let next_at = next_user_msg["createdAt"].as_str().unwrap();
    assert!(
        tool_at <= answer_at && answer_at <= next_at,
        "createdAt must stay ordered: tool={tool_at}, answer_b={answer_at}, next_user={next_at}"
    );
    assert!(
        t2_prompt.contains("Assistant: Answer B before steer."),
        "turn 2 handoff prompt must include answer B, got: {t2_prompt}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn unfinished_answer_with_queued_message_before_wake_tool_completes_after_tool() {
    let root = unique_temp_dir("unfinished-answer-queue-complete");
    for dir in ["lock", "data"] {
        fs::create_dir_all(root.join(dir)).expect("server dir");
    }
    let cli = root.join("fake-claude");
    let gate = root.join("wake-gate");
    write_executable(
        &cli,
        &format!(
            r#"#!/bin/sh
IFS= read -r prompt
case "$prompt" in
  *"queued follow-up"*)
    printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Queued turn done."}}'
    exit 0
    ;;
esac
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"resting","run_id":"run-resting","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Early answer before queue."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
while [ ! -f "{}" ]; do
  printf '%s\n' '{{"type":"system","subtype":"task_progress","task_id":"shell","task_type":"local_bash"}}'
  sleep 0.05
done
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"resting","run_id":"run-wake","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-wake-q1","name":"Bash","input":{{"command":"echo wake-queue-complete"}}}}]}}}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-wake-q1","is_error":false,"content":"wake-queue-complete"}}]}}}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[]}}'
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Final answer after queue.","origin":{{"kind":"task-notification","runId":"run-wake"}}}}'
"#,
            gate.display()
        ),
    );
    let (mut server, port) = spawn_subagent_server_with_env(
        &root,
        &cli,
        &[
            ("AFDESK_IDLE_TEAM_FLUSH_MS", "200"),
            ("AFDESK_INACTIVITY_TIMEOUT_SECS", "15"),
        ],
    )
    .await;
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({"provider":"claude","autonomy":"supervised","text":"start queue complete","cwd":root})),
    )
    .await
    .expect("start turn");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("session id");

    let mut saw_early = false;
    for _ in 0..80 {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await
        .expect("poll early");
        if st == StatusCode::OK
            && snap["turns"][0]["status"] == "running"
            && snap["items"].as_array().into_iter().flatten().any(|entry| {
                entry["item"]["kind"] == "assistant_message"
                    && entry["item"]["text"] == "Early answer before queue."
            })
        {
            saw_early = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(saw_early, "early answer must be saved while running");

    let (q_st, q_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text": "queued follow-up", "whenBusy": "queue"})),
    )
    .await
    .expect("queue follow-up");
    assert!(
        q_st == StatusCode::OK || q_st == StatusCode::CREATED,
        "queue status={q_st}, body={q_body}"
    );

    fs::write(&gate, "wake").expect("release gate");
    let final_snap = wait_for_session_idle(port, sid).await;
    shutdown_subagent_server(&mut server).await;
    let _ = fs::remove_dir_all(&root);

    let items = final_snap["items"].as_array().expect("items");
    let tool_entry = items
        .iter()
        .find(|entry| entry["item"]["kind"] == "tool_call")
        .expect("wake tool call must exist");
    let t1_id = tool_entry["turnId"].as_str().expect("turn 1 id");
    let final_answer = items
        .iter()
        .find(|entry| {
            entry["turnId"].as_str() == Some(t1_id) && entry["item"]["kind"] == "assistant_message"
        })
        .expect("turn 1 final answer must exist");
    assert_eq!(final_answer["item"]["text"], "Final answer after queue.");
    let tool_pos = tool_entry["position"].as_i64().unwrap();
    let final_pos = final_answer["position"].as_i64().unwrap();
    assert!(
        final_pos > tool_pos,
        "final answer must move after wake tool even with a queued message ahead: tool={tool_pos}, final={final_pos}, snap={final_snap:#}"
    );
    assert!(
        final_answer["createdAt"].as_str().unwrap() >= tool_entry["createdAt"].as_str().unwrap(),
        "final answer createdAt must advance past tool card: final={final_answer:?}, tool={tool_entry:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn unfinished_answer_with_queued_message_before_wake_tool_interrupt_stays_after_tool() {
    let root = unique_temp_dir("unfinished-answer-queue-interrupt");
    for dir in ["lock", "data"] {
        fs::create_dir_all(root.join(dir)).expect("server dir");
    }
    let cli = root.join("fake-claude");
    let gate = root.join("wake-gate");
    let ready = root.join("second-answer-emitted");
    write_executable(
        &cli,
        &format!(
            r#"#!/bin/sh
trap 'sleep 0.3; exit 0' TERM
IFS= read -r prompt
case "$prompt" in
  *"queued before interrupt"*|*"urgent interrupt question"*)
    printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Urgent turn done."}}'
    exit 0
    ;;
esac
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"resting","run_id":"run-resting","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Early answer before queue."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
while [ ! -f "{}" ]; do
  printf '%s\n' '{{"type":"system","subtype":"task_progress","task_id":"shell","task_type":"local_bash"}}'
  sleep 0.05
done
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-wake-q2","name":"Bash","input":{{"command":"echo wake-queue-int"}}}}]}}}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-wake-q2","is_error":false,"content":"wake-queue-int"}}]}}}}'
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Answer B after queue tool."}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"shell","task_type":"local_bash","parent_task_id":"resting"}}],"waiting_task_ids":["resting"]}}'
touch "{}"
while true; do sleep 0.2; done
"#,
            gate.display(),
            ready.display()
        ),
    );
    let (mut server, port) = spawn_subagent_server_with_env(
        &root,
        &cli,
        &[
            ("AFDESK_IDLE_TEAM_FLUSH_MS", "600"),
            ("AFDESK_INACTIVITY_TIMEOUT_SECS", "15"),
        ],
    )
    .await;
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({"provider":"claude","autonomy":"supervised","text":"start queue interrupt","cwd":root})),
    )
    .await
    .expect("start turn");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("session id");

    let mut saw_early = false;
    for _ in 0..80 {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await
        .expect("poll early");
        if st == StatusCode::OK
            && snap["turns"][0]["status"] == "running"
            && snap["items"].as_array().into_iter().flatten().any(|entry| {
                entry["item"]["kind"] == "assistant_message"
                    && entry["item"]["text"] == "Early answer before queue."
            })
        {
            saw_early = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(saw_early, "early answer must be saved while running");

    let (q_st, q_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text": "queued before interrupt", "whenBusy": "queue"})),
    )
    .await
    .expect("queue follow-up");
    assert!(
        q_st == StatusCode::OK || q_st == StatusCode::CREATED,
        "queue status={q_st}, body={q_body}"
    );

    fs::write(&gate, "wake").expect("release gate");
    let mut saw_tool_and_ready = false;
    for _ in 0..150 {
        if ready.exists() {
            let (st, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await
            .expect("poll wake tool");
            if st == StatusCode::OK
                && snap["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|entry| entry["item"]["kind"] == "tool_call")
            {
                saw_tool_and_ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(saw_tool_and_ready, "wake tool and answer B must arrive");
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (int_st, int_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text": "urgent interrupt question", "whenBusy": "interrupt"})),
    )
    .await
    .expect("send urgent interrupt");
    assert_eq!(int_st, StatusCode::OK, "{int_body}");

    let final_snap = wait_for_session_idle(port, sid).await;
    shutdown_subagent_server(&mut server).await;
    let _ = fs::remove_dir_all(&root);

    let items = final_snap["items"].as_array().expect("items");
    let tool_entry = items
        .iter()
        .find(|entry| entry["item"]["kind"] == "tool_call")
        .expect("wake tool call must exist");
    let t1_id = tool_entry["turnId"].as_str().expect("turn 1 id");
    let answer_b = items
        .iter()
        .find(|entry| {
            entry["turnId"].as_str() == Some(t1_id) && entry["item"]["kind"] == "assistant_message"
        })
        .expect("turn 1 answer B must exist");
    let urgent_msg = items
        .iter()
        .find(|entry| {
            entry["item"]["kind"] == "user_message"
                && entry["item"]["input"]["text"] == "urgent interrupt question"
        })
        .expect("urgent user message must exist");
    assert_eq!(answer_b["item"]["text"], "Answer B after queue tool.");
    let tool_pos = tool_entry["position"].as_i64().unwrap();
    let answer_pos = answer_b["position"].as_i64().unwrap();
    let urgent_pos = urgent_msg["position"].as_i64().unwrap();
    assert!(
        tool_pos < answer_pos && answer_pos < urgent_pos,
        "answer B must sit strictly between wake tool and urgent message even after a dropped queued turn: tool={tool_pos}, answer_b={answer_pos}, urgent={urgent_pos}, snap={final_snap:#}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn interrupt_after_leader_answer_with_slow_term_preserves_answer_for_next_turn() {
    let root = unique_temp_dir("interrupt-slow-term-answer");
    for dir in ["lock", "data"] {
        fs::create_dir_all(root.join(dir)).expect("server dir");
    }
    let cli = root.join("fake-claude");
    let ready = root.join("answer-emitted");
    write_executable(
        &cli,
        &format!(
            r#"#!/bin/sh
trap 'sleep 1.5; exit 0' TERM
IFS= read -r prompt
printf '%s\n' "$prompt" > "$0.prompt"
printf '%s\n' '{{"type":"system","subtype":"init","claude_code_version":"2.1.358"}}'
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"worker","run_id":"run-w","task_type":"local_agent"}}]}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Preserved across slow TERM."}}'
touch "{}"
while true; do sleep 1; done
"#,
            ready.display()
        ),
    );
    let (mut server, port) =
        spawn_subagent_server_with_env(&root, &cli, &[("AFDESK_INACTIVITY_TIMEOUT_SECS", "15")])
            .await;
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({"provider":"claude","autonomy":"supervised","text":"start slow term","cwd":root})),
    )
    .await
    .expect("start turn");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("session id");

    let mut ready_seen = false;
    for _ in 0..100 {
        if ready.exists() {
            ready_seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(
        ready_seen,
        "fake claude must emit leader answer before interrupt"
    );
    tokio::time::sleep(Duration::from_millis(120)).await;

    let (int_st, int_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/interrupt"),
        None,
    )
    .await
    .expect("interrupt");
    assert_eq!(int_st, StatusCode::OK, "{int_body}");

    let snap = wait_for_session_idle(port, sid).await;
    let has_preserved = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|entry| {
            entry["item"]["kind"] == "assistant_message"
                && entry["item"]["text"] == "Preserved across slow TERM."
        });
    assert!(
        has_preserved,
        "leader answer must survive interrupt even when TERM exceeds 600ms cancel_timeout: {snap:#}"
    );

    let (msg_st, msg_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text": "follow up question"})),
    )
    .await
    .expect("send follow-up");
    assert_eq!(msg_st, StatusCode::OK, "{msg_body}");
    let mut prompt_has_prev = false;
    for _ in 0..100 {
        if let Ok(text) = fs::read_to_string(root.join("fake-claude.prompt"))
            && text.contains("Assistant: Preserved across slow TERM.")
        {
            prompt_has_prev = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    shutdown_subagent_server(&mut server).await;
    let _ = fs::remove_dir_all(&root);
    assert!(
        prompt_has_prev,
        "next turn prompt must include the preserved interrupted leader answer"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn subagent_description_and_summary_hide_boundary_values_and_keep_ellipsis() {
    let root = unique_temp_dir("subagent-boundary-hide");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let secret = "amber-harbor-lantern-9472";
    let secret_prefix = &secret[..7];
    let long_desc = format!("{} {}", "d".repeat(232), secret);
    let long_summary = format!("{} {}", "s".repeat(232), secret);
    let fake_cli = root.join("fake-codex-boundary");
    let script = format!(
        "#!/bin/sh\n\
printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"codex-bnd-root\"}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"spawn-bnd\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"completed\",\"receiver_thread_ids\":[\"child-bnd\"],\"prompt\":\"internal prompt {secret}\",\"agent_type\":\"reviewer\",\"description\":\"{long_desc}\",\"agents_states\":{{\"child-bnd\":{{\"status\":\"running\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"wait-bnd\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"completed\",\"receiver_thread_ids\":[\"child-bnd\"],\"agents_states\":{{\"child-bnd\":{{\"status\":\"completed\",\"message\":\"{long_summary}\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"msg-bnd\",\"type\":\"agent_message\",\"text\":\"Done\"}}}}'\n\
printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":5}}}}'\n"
    );
    write_executable(&fake_cli, &script);

    let srv = spawn_test_server_with_token(&root, fake_cli, secret).await;
    let port = srv.port();
    let (st, created) = http_req_with_token(
        port,
        secret,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": SupportedProvider::Codex.id(),
            "text": "Run boundary check",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let snap = wait_for_session_idle_with_token(port, secret, &sid).await;
    let snap_text = snap.to_string();
    assert!(!snap_text.contains(secret));
    assert!(!snap_text.contains(secret_prefix));

    let sub = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|entry| &entry["item"])
        .find(|item| item["kind"] == "subagent")
        .expect("subagent item");
    assert!(sub.get("prompt").is_none());
    let expected_desc = format!("{} …", "d".repeat(232));
    let expected_summary = format!("{} …", "s".repeat(232));
    let desc = sub["description"].as_str().expect("description");
    let sum = sub["summary"].as_str().expect("summary");
    assert_eq!(desc, expected_desc);
    assert_eq!(sum, expected_summary);
    assert!(!desc.contains("[REDACT") && !sum.contains("[REDACT"));
    assert!(!desc.contains(secret) && !desc.contains(secret_prefix));
    assert!(!sum.contains(secret) && !sum.contains(secret_prefix));

    let child_thread = snap["threads"]
        .as_array()
        .expect("threads")
        .iter()
        .find(|t| t["id"] == "child-bnd")
        .expect("child thread");
    let title = child_thread["title"].as_str().expect("thread title");
    assert_eq!(title, expected_desc);
    assert!(!title.contains("[REDACT"));
    assert!(!title.contains(secret) && !title.contains(secret_prefix));

    let (detail_st, detail) = http_req_with_token(
        port,
        secret,
        Method::GET,
        &format!("/api/sessions/{sid}"),
        None,
    )
    .await
    .expect("session detail");
    assert_eq!(detail_st, StatusCode::OK);
    let detail_text = detail.to_string();
    assert!(!detail_text.contains(secret));
    assert!(!detail_text.contains(secret_prefix));

    srv.shutdown().await;

    let db = af_desk_db::DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
        .expect("reopen db");
    db.with_conn(|conn| {
        for sql in [
            "SELECT data FROM items WHERE session_id = ?1",
            "SELECT title FROM threads WHERE session_id = ?1 AND title IS NOT NULL",
            "SELECT payload FROM events WHERE session_id = ?1",
            "SELECT text FROM item_search WHERE session_id = ?1",
        ] {
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map([sid.as_str()], |row| row.get::<_, String>(0))?;
            for row in rows {
                let text = row?;
                assert!(!text.contains(secret));
                assert!(!text.contains(secret_prefix));
            }
        }
        Ok(())
    })
    .expect("inspect persisted rows");
    db.close().expect("close db");
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn subagent_ellipsis_is_uniform_across_stream_providers() {
    let root = unique_temp_dir("subagent-ellipsis-providers");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let long_desc = "D".repeat(260);
    let long_summary = "S".repeat(260);
    let expected_desc = format!("{}…", "D".repeat(240));
    let expected_summary = format!("{}…", "S".repeat(240));
    let placeholder_cli = root.join("fake-placeholder");
    write_executable(&placeholder_cli, "#!/bin/sh\nexit 0\n");

    let srv = spawn_test_server(&root, placeholder_cli).await;
    let port = srv.port();
    let mut tested = 0usize;

    for provider in SupportedProvider::ALL {
        let Some(dialect) = provider.stream_dialect() else {
            continue;
        };
        let cli = root.join(format!("fake-{}", provider.id()));
        let script = match dialect {
            StreamDialect::ClaudeStreamJson => format!(
                "#!/bin/sh\n\
printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"u-long\",\"name\":\"Agent\",\"input\":{{\"description\":\"{long_desc}\",\"subagent_type\":\"research\",\"prompt\":\"private prompt must not persist\"}}}}]}}}}'\n\
printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"t-long\",\"tool_use_id\":\"u-long\",\"task_type\":\"local_agent\"}}'\n\
printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"task_notification\",\"task_id\":\"t-long\",\"tool_use_id\":\"u-long\",\"status\":\"completed\",\"summary\":\"{long_summary}\"}}'\n\
printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Done\",\"session_id\":\"sess-{id}\"}}'\n",
                id = provider.id(),
            ),
            StreamDialect::CodexJsonl => format!(
                "#!/bin/sh\n\
printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"root-{id}\"}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"spawn-long\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"completed\",\"receiver_thread_ids\":[\"child-long\"],\"prompt\":\"private prompt must not persist\",\"agent_type\":\"research\",\"description\":\"{long_desc}\",\"agents_states\":{{\"child-long\":{{\"status\":\"running\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"wait-long\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"completed\",\"receiver_thread_ids\":[\"child-long\"],\"agents_states\":{{\"child-long\":{{\"status\":\"completed\",\"message\":\"{long_summary}\"}}}}}}}}'\n\
printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"msg-long\",\"type\":\"agent_message\",\"text\":\"Done\"}}}}'\n\
printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":5}}}}'\n",
                id = provider.id(),
            ),
        };
        write_executable(&cli, &script);
        srv.set_test_provider_bin(Some(cli));

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "Check uniform ellipsis",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await
        .expect("create session");
        assert_eq!(st, StatusCode::CREATED, "{}: {created}", provider.id());
        let sid = created["sessionId"].as_str().expect("sid").to_string();

        let snap = wait_for_session_idle(port, &sid).await;
        let sub = snap["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|entry| &entry["item"])
            .find(|item| item["kind"] == "subagent")
            .unwrap_or_else(|| panic!("missing subagent for {}", provider.id()));
        assert_eq!(sub["description"], expected_desc, "{}", provider.id());
        assert_eq!(sub["summary"], expected_summary, "{}", provider.id());
        assert!(sub.get("prompt").is_none(), "{}", provider.id());
        tested += 1;
    }

    assert!(tested >= 2);
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
