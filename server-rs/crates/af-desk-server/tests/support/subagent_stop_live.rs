use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::{Connection, OpenFlags};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, HOST};
use http::{HeaderMap, HeaderValue, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct IsolatedServer {
    root: PathBuf,
    data_dir: PathBuf,
    lock_dir: PathBuf,
    srv: RunningServer,
}

impl IsolatedServer {
    async fn start(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-subagent-stop-e2e-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
            .await
            .expect("spawn server");
        Self {
            root,
            data_dir,
            lock_dir,
            srv,
        }
    }

    async fn restart(self) -> Self {
        let IsolatedServer {
            root,
            data_dir,
            lock_dir,
            srv,
        } = self;
        srv.shutdown().await;
        let restarted = spawn_server(test_config(&data_dir, &lock_dir), None)
            .await
            .expect("respawn server");
        Self {
            root,
            data_dir,
            lock_dir,
            srv: restarted,
        }
    }

    fn port(&self) -> u16 {
        self.srv.port()
    }

    fn db_path(&self) -> PathBuf {
        self.data_dir.join("agentflow.db")
    }

    async fn stop(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-subagent-stop-e2e".to_string(),
        host_mode: HostMode::Normal,
        headless_host: false,
        enable_ssh_attach: false,
        instance_id: "inst-subagent-stop-e2e".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    }
}

const CONNECTION_ID_HEADER: &str = "x-af-connection-id";

async fn send_http_with_conn_full(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    connection_id: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, HeaderMap, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = match json_body {
        Some(v) => Bytes::from(serde_json::to_vec(v).expect("encode json")),
        None => Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {tok}")).expect("auth header"),
        );
    }
    if let Some(cid) = connection_id {
        builder = builder.header(
            CONNECTION_ID_HEADER,
            HeaderValue::from_str(cid).expect("connection id header"),
        );
    }
    if json_body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let val = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, headers, val)
}

async fn send_http_full(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, HeaderMap, Value) {
    send_http_with_conn_full(port, method, path, bearer, None, json_body).await
}

async fn send_http_with_conn(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    connection_id: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let (st, _, val) =
        send_http_with_conn_full(port, method, path, bearer, connection_id, json_body).await;
    (st, val)
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let (st, _, val) = send_http_full(port, method, path, bearer, json_body).await;
    (st, val)
}

struct PairedDevice {
    token: String,
}

async fn pair_device(port: u16, device_id: &str, scope: &str) -> PairedDevice {
    let (st, issued) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": true, "scope": scope })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "issue pair failed: {issued}");
    let (st, exchanged) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": issued["code"],
            "env": issued["environmentId"],
            "deviceId": device_id,
            "deviceName": device_id,
            "platform": "ios",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
    PairedDevice {
        token: exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string(),
    }
}

async fn connect_ws_raw(
    port: u16,
    bearer: &str,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    Option<String>,
) {
    let url = format!("ws://127.0.0.1:{port}/ws");
    let mut req = url.into_client_request().expect("ws req");
    req.headers_mut().insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {bearer}")).expect("ws auth"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws");
    let hello = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("hello timeout")
        .expect("hello item")
        .expect("hello ok");
    let hello_json: Value = serde_json::from_str(hello.to_text().expect("text")).expect("json");
    assert_eq!(hello_json["type"], "hello");
    let conn_id = hello_json
        .get("connectionId")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    (ws, conn_id)
}

async fn connect_ws(
    port: u16,
    bearer: &str,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    String,
) {
    let (ws, conn_id) = connect_ws_raw(port, bearer).await;
    let conn_id = conn_id.expect("writable ws hello must carry connectionId");
    assert!(
        conn_id.starts_with("wsc_"),
        "unexpected connectionId: {conn_id}"
    );
    (ws, conn_id)
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).expect("chmod script");
}

async fn create_claude_session(server: &IsolatedServer, autonomy: &str, text: &str) -> String {
    create_session(server, "claude", autonomy, text).await
}

async fn create_session(
    server: &IsolatedServer,
    provider: &str,
    autonomy: &str,
    text: &str,
) -> String {
    let workspace = server.root.join("workspace");
    fs::create_dir_all(&workspace).expect("mkdir workspace");
    let (st, body) = send_http(
        server.port(),
        "POST",
        "/api/sessions",
        Some(TEST_TOKEN),
        Some(&json!({
            "cwd": workspace,
            "provider": provider,
            "role": "worker",
            "autonomy": autonomy,
            "text": text,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create session: {body}");
    body["sessionId"].as_str().expect("sessionId").to_string()
}

fn find_child<'a>(snap: &'a Value, child_thread_id: &str) -> Option<&'a Value> {
    snap["items"]
        .as_array()?
        .iter()
        .map(|entry| &entry["item"])
        .find(|item| item["kind"] == "subagent" && item["childThreadId"] == child_thread_id)
}

async fn wait_for_children_with_conn(
    port: u16,
    session_id: &str,
    bearer: &str,
    connection_id: Option<&str>,
    expected: &[(&str, &str)],
    require_idle: bool,
) -> (HeaderMap, Value) {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let (st, headers, snap) = send_http_with_conn_full(
                port,
                "GET",
                &format!("/api/sessions/{session_id}/snapshot"),
                Some(bearer),
                connection_id,
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{snap}");
            let matched = expected.iter().all(|(cid, status)| {
                find_child(&snap, cid).is_some_and(|item| item["status"] == *status)
            });
            let idle_ok = !require_idle || snap["session"]["status"] == "idle";
            if matched && idle_ok {
                return (headers, snap);
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("wait_for_children timed out")
}

async fn wait_for_children(
    port: u16,
    session_id: &str,
    bearer: &str,
    expected: &[(&str, &str)],
    require_idle: bool,
) -> (HeaderMap, Value) {
    wait_for_children_with_conn(port, session_id, bearer, None, expected, require_idle).await
}

async fn wait_for_controllable(
    port: u16,
    session_id: &str,
    bearer: &str,
    connection_id: &str,
    child_ids: &[&str],
) -> (HeaderMap, Value) {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let (st, headers, snap) = send_http_with_conn_full(
                port,
                "GET",
                &format!("/api/sessions/{session_id}/snapshot"),
                Some(bearer),
                Some(connection_id),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{snap}");
            let ready = child_ids.iter().all(|cid| {
                find_child(&snap, cid).is_some_and(|item| {
                    item["status"] == "in_progress"
                        && item["controllable"] == json!(true)
                        && item["controlId"].as_str().is_some_and(|s| !s.is_empty())
                })
            });
            if ready {
                return (headers, snap);
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("wait_for_controllable timed out")
}

fn fake_claude_script(version: &str, mode: &str, task_type: &str) -> String {
    format!(
        r#"#!/usr/bin/env python3
import json, os, sys, time

if "--version" in sys.argv[1:]:
    print({version:?})
    sys.exit(0)
if len(sys.argv) >= 3 and sys.argv[1] == "auth" and sys.argv[2] == "status":
    print(json.dumps({{"loggedIn": True, "authMethod": "oauth"}}))
    sys.exit(0)

script_dir = os.path.dirname(os.path.abspath(__file__))
log_path = os.path.join(script_dir, "stop_requests.jsonl")
release_path = os.path.join(script_dir, "release")
mode = {mode:?}
task_type = {task_type:?}

def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

if "--input-format" in sys.argv[1:]:
    _init = sys.stdin.readline()

if mode == "wait_start":
    start_go = os.path.join(script_dir, "start_go")
    wait_deadline = time.time() + 10.0
    while time.time() < wait_deadline and not os.path.exists(start_go):
        time.sleep(0.02)
elif mode == "swap_binary_on_spawn":
    swapped_tmp = os.path.join(script_dir, "fake-claude-swapped.tmp")
    with open(swapped_tmp, "w", encoding="utf-8") as f:
        f.write(chr(35) + "!/bin/sh\necho '2.1.353 (Claude Code)'\n")
    os.chmod(swapped_tmp, 0o700)
    os.replace(swapped_tmp, os.path.abspath(__file__))

emit({{"type": "system", "subtype": "task_started", "task_id": "bash-bg-1", "task_type": "local_bash", "description": "Shell check"}})

children = ["child1", "child2"] if mode != "three_children" else ["child1", "child2", "child3"]
for cid in children:
    emit({{"type": "assistant", "message": {{"content": [{{"type": "tool_use", "id": cid, "name": "Agent", "input": {{"description": f"Worker {{cid}}"}}}}]}}}})
for cid in children:
    emit({{"type": "system", "subtype": "task_started", "task_id": f"task-{{cid}}", "tool_use_id": cid, "task_type": task_type, "description": f"Worker {{cid}}"}})

stopped = set()

if "--input-format" in sys.argv[1:]:
    import select
    deadline = time.time() + 25.0
    while time.time() < deadline:
        if os.path.exists(release_path):
            break
        rlist, _, _ = select.select([sys.stdin], [], [], 0.05)
        if not rlist:
            continue
        line = sys.stdin.readline()
        if not line:
            break
        try:
            msg = json.loads(line)
        except Exception:
            continue
        if msg.get("type") == "control_request":
            req = msg.get("request", {{}})
            if req.get("subtype") == "stop_task":
                req_id = msg.get("request_id", "")
                tid = req.get("task_id", "")
                with open(log_path, "a", encoding="utf-8") as f:
                    f.write(json.dumps({{"request_id": req_id, "task_id": tid}}) + "\n")
                if mode == "delayed_success_no_auto_stop":
                    time.sleep(0.25)
                    emit({{"type": "control_response", "response": {{"subtype": "success", "request_id": req_id, "response": {{}}}}}})
                elif mode == "control_error":
                    emit({{"type": "control_response", "response": {{"subtype": "error", "request_id": req_id, "error": "boom"}}}})
                elif mode == "no_response_wait_eof":
                    emit({{"type": "system", "subtype": "task_notification", "task_id": "task-child1", "tool_use_id": "child1", "status": "completed", "summary": "Completed child1"}})
                    emit({{"type": "system", "subtype": "task_notification", "task_id": "task-child2", "tool_use_id": "child2", "status": "completed", "summary": "Completed child2"}})
                    emit({{"type": "assistant", "message": {{"content": [{{"type": "text", "text": "Parent finished without control_response"}}]}}}})
                    emit({{"type": "result", "subtype": "success", "is_error": False, "result": "Parent finished without control_response", "session_id": "claude-no-resp"}})
                    while sys.stdin.readline():
                        pass
                    sys.exit(0)
                elif mode == "success_then_hold":
                    emit({{"type": "control_response", "response": {{"subtype": "success", "request_id": req_id, "response": {{}}}}}})
                else:
                    emit({{"type": "control_response", "response": {{"subtype": "success", "request_id": req_id, "response": {{}}}}}})
                    if tid.startswith("task-"):
                        cid = tid[len("task-"):]
                        stopped.add(cid)
                        emit({{"type": "system", "subtype": "task_notification", "task_id": tid, "tool_use_id": cid, "status": "stopped", "summary": "Stopped by operator"}})
else:
    deadline = time.time() + 25.0
    while time.time() < deadline and not os.path.exists(release_path):
        time.sleep(0.05)

for cid in children:
    if cid not in stopped:
        emit({{"type": "system", "subtype": "task_notification", "task_id": f"task-{{cid}}", "tool_use_id": cid, "status": "completed", "summary": f"Completed {{cid}}"}})

emit({{"type": "assistant", "message": {{"content": [{{"type": "text", "text": "Parent finished cleanly"}}]}}}})
emit({{"type": "result", "subtype": "success", "is_error": False, "result": "Parent finished cleanly", "session_id": "claude-parent-ok"}})
"#,
    )
}

#[tokio::test]
async fn claude_2_1_353_stops_only_target_child_preserves_sibling_and_parent_and_survives_reopen() {
    let server = IsolatedServer::start("solo-cancel").await;
    let port = server.port();
    let cli = server.root.join("fake-claude");
    write_executable(
        &cli,
        &fake_claude_script("2.1.353 (Claude Code)", "stop_immediately", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let readonly = pair_device(port, "viewer-1", "mobile:readonly").await;
    let (ro_ws, ro_conn_id) = connect_ws_raw(port, &readonly.token).await;
    assert!(ro_conn_id.is_none());
    let (mut live_ws, live_conn_id) = connect_ws(port, TEST_TOKEN).await;

    let sid = create_claude_session(&server, "supervised", "Run two subagents").await;
    let (headers, snap_before) =
        wait_for_controllable(port, &sid, TEST_TOKEN, &live_conn_id, &["child1", "child2"]).await;
    assert_eq!(
        headers.get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let c1 = find_child(&snap_before, "child1").expect("child1");
    let c2 = find_child(&snap_before, "child2").expect("child2");
    assert_ne!(c1["controlId"], c2["controlId"]);
    assert!(c1.get("controlSessionId").is_none());
    assert!(find_child(&snap_before, "bash-bg-1").is_none());

    let (st, ro_snap) = send_http(
        port,
        "GET",
        &format!("/api/sessions/{sid}/snapshot"),
        Some(&readonly.token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ro_c1 = find_child(&ro_snap, "child1").expect("ro child1");
    assert!(ro_c1.get("controllable").is_none() && ro_c1.get("controlId").is_none());

    let (st, export_body) = send_http(
        port,
        "GET",
        &format!("/api/sessions/{sid}/export"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let export_text = export_body.to_string();
    assert!(!export_text.contains("controlId"));
    assert!(!export_text.contains("\"controllable\""));

    let conn = Connection::open_with_flags(server.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open db readonly");
    let mut item_stmt = conn
        .prepare("SELECT data FROM items WHERE session_id = ?1")
        .expect("prepare items");
    let item_rows = item_stmt
        .query_map([&sid], |r| r.get::<_, String>(0))
        .expect("query items");
    for row in item_rows {
        let raw = row.expect("item row");
        assert!(!raw.contains("controlId"));
        assert!(!raw.contains("\"controllable\""));
    }
    let mut ev_stmt = conn
        .prepare("SELECT payload FROM events WHERE session_id = ?1")
        .expect("prepare events");
    let ev_rows = ev_stmt
        .query_map([&sid], |r| r.get::<_, String>(0))
        .expect("query events");
    for row in ev_rows {
        let raw = row.expect("event row");
        assert!(!raw.contains("controlId"));
        assert!(!raw.contains("\"controllable\""));
    }
    drop(ev_stmt);
    drop(item_stmt);
    drop(conn);

    let mut saw_ws_live_control_id = None;
    let ws_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < ws_deadline && saw_ws_live_control_id.is_none() {
        let Ok(Some(Ok(Message::Text(txt)))) =
            tokio::time::timeout(Duration::from_millis(200), live_ws.next()).await
        else {
            continue;
        };
        let frame: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
        if let Some(events) = frame["events"].as_array() {
            for ev in events {
                let item = &ev["payload"]["item"];
                if item["kind"] == "subagent"
                    && item["childThreadId"] == "child1"
                    && item["controllable"] == json!(true)
                    && let Some(cid) = item["controlId"].as_str()
                {
                    saw_ws_live_control_id = Some(cid.to_string());
                }
            }
        }
    }
    assert_eq!(saw_ws_live_control_id.as_deref(), c1["controlId"].as_str());

    let (mut replay_ws, _replay_conn_id) = connect_ws(port, TEST_TOKEN).await;
    replay_ws
        .send(Message::Text(
            json!({"type": "subscribe", "fromSeq": 0})
                .to_string()
                .into(),
        ))
        .await
        .expect("send subscribe");
    let replay_frame = tokio::time::timeout(Duration::from_secs(5), replay_ws.next())
        .await
        .expect("replay timeout")
        .expect("replay msg")
        .expect("replay ok");
    let replay_text = replay_frame.to_text().expect("replay text");
    assert!(!replay_text.contains("controlId"));
    assert!(!replay_text.contains("\"controllable\""));

    let (st, stop_reply) = send_http_with_conn(
        port,
        "POST",
        &format!("/api/sessions/{sid}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&live_conn_id),
        Some(&json!({
            "itemId": c1["id"],
            "controlId": c1["controlId"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{stop_reply}");
    assert_eq!(stop_reply, json!({"status": "requested"}));

    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "cancelled"), ("child2", "in_progress")],
        false,
    )
    .await;

    fs::write(server.root.join("release"), "go").expect("write release");

    let (_, settled) = wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "cancelled"), ("child2", "completed")],
        true,
    )
    .await;
    let final_c1 = find_child(&settled, "child1").expect("final child1");
    let final_c2 = find_child(&settled, "child2").expect("final child2");
    assert!(final_c1.get("controlId").is_none() && final_c1.get("controllable").is_none());
    assert!(final_c2.get("controlId").is_none() && final_c2.get("controllable").is_none());

    let log = fs::read_to_string(server.root.join("stop_requests.jsonl")).expect("stop log");
    let stop_lines: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).expect("parse stop log"))
        .collect();
    assert_eq!(stop_lines.len(), 1);
    assert_eq!(stop_lines[0]["task_id"], "task-child1");

    let (st, stale_after_done) = send_http_with_conn(
        port,
        "POST",
        &format!("/api/sessions/{sid}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&live_conn_id),
        Some(&json!({
            "itemId": c1["id"],
            "controlId": c1["controlId"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_after_done["error"]["code"], "subagent_stale");

    drop(ro_ws);
    drop(live_ws);
    drop(replay_ws);
    server.stop().await;
}

#[tokio::test]
async fn claude_duplicate_same_connection_idempotent_and_concurrent_other_connection_stale() {
    let server = IsolatedServer::start("idempotent-race").await;
    let port = server.port();
    let cli = server.root.join("fake-claude");
    write_executable(
        &cli,
        &fake_claude_script(
            "2.1.353 (Claude Code)",
            "delayed_success_no_auto_stop",
            "local_agent",
        ),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let mobile = pair_device(port, "writer-1", "mobile:standard").await;
    let (owner_ws, owner_conn_id) = connect_ws(port, TEST_TOKEN).await;
    let (mobile_ws, mobile_conn_id) = connect_ws(port, &mobile.token).await;
    let sid = create_claude_session(&server, "supervised", "Race test").await;
    let (_, owner_snap) =
        wait_for_controllable(port, &sid, TEST_TOKEN, &owner_conn_id, &["child1"]).await;
    let (_, mobile_snap) =
        wait_for_controllable(port, &sid, &mobile.token, &mobile_conn_id, &["child1"]).await;

    let owner_c1 = find_child(&owner_snap, "child1").expect("owner child1");
    let mobile_c1 = find_child(&mobile_snap, "child1").expect("mobile child1");
    let item_id = owner_c1["id"].as_str().expect("item id").to_string();
    let owner_cid = owner_c1["controlId"]
        .as_str()
        .expect("owner cid")
        .to_string();
    let mobile_cid = mobile_c1["controlId"]
        .as_str()
        .expect("mobile cid")
        .to_string();
    assert_ne!(owner_cid, mobile_cid);

    let stop_path = format!("/api/sessions/{sid}/subagents/stop");

    let (st, stolen) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(&mobile.token),
        Some(&mobile_conn_id),
        Some(&json!({"itemId": item_id, "controlId": owner_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stolen}");
    assert_eq!(stolen["error"]["code"], "subagent_stale");
    assert!(!server.root.join("stop_requests.jsonl").exists());

    let p1 = stop_path.clone();
    let i1 = item_id.clone();
    let c1 = owner_cid.clone();
    let oc1 = owner_conn_id.clone();
    let first_req = tokio::spawn(async move {
        send_http_with_conn(
            port,
            "POST",
            &p1,
            Some(TEST_TOKEN),
            Some(&oc1),
            Some(&json!({"itemId": i1, "controlId": c1})),
        )
        .await
    });

    tokio::time::sleep(Duration::from_millis(60)).await;

    let dup_body = json!({"itemId": item_id, "controlId": owner_cid});
    let other_body = json!({"itemId": item_id, "controlId": mobile_cid});
    let (dup_res, other_res) = tokio::join!(
        send_http_with_conn(
            port,
            "POST",
            &stop_path,
            Some(TEST_TOKEN),
            Some(&owner_conn_id),
            Some(&dup_body),
        ),
        send_http_with_conn(
            port,
            "POST",
            &stop_path,
            Some(&mobile.token),
            Some(&mobile_conn_id),
            Some(&other_body),
        )
    );
    let first_res = first_req.await.expect("join first");

    assert_eq!(first_res.0, StatusCode::ACCEPTED, "{:?}", first_res.1);
    assert_eq!(first_res.1, json!({"status": "requested"}));
    assert_eq!(dup_res.0, StatusCode::ACCEPTED, "{:?}", dup_res.1);
    assert_eq!(dup_res.1, json!({"status": "requested"}));
    assert_eq!(other_res.0, StatusCode::CONFLICT, "{:?}", other_res.1);
    assert_eq!(other_res.1["error"]["code"], "subagent_stale");

    let log = fs::read_to_string(server.root.join("stop_requests.jsonl")).expect("stop log");
    assert_eq!(log.lines().count(), 1);

    let (_, after_snap) = send_http_with_conn(
        port,
        "GET",
        &format!("/api/sessions/{sid}/snapshot"),
        Some(TEST_TOKEN),
        Some(&owner_conn_id),
        None,
    )
    .await;
    let after_c1 = find_child(&after_snap, "child1").expect("after child1");
    assert_eq!(after_c1["status"], "in_progress");
    assert!(after_c1.get("controllable").is_none() && after_c1.get("controlId").is_none());

    assert!(
        server
            .srv
            .subagent_control()
            .test_lose_handle(&sid, &item_id)
    );
    assert!(
        server
            .srv
            .subagent_control()
            .test_disconnect_runner(&sid, &item_id)
    );
    let (st, replay_after_disconnect) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&owner_conn_id),
        Some(&json!({"itemId": item_id, "controlId": owner_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{replay_after_disconnect}");
    assert_eq!(replay_after_disconnect, json!({"status": "requested"}));
    assert_eq!(
        fs::read_to_string(server.root.join("stop_requests.jsonl"))
            .expect("stop log")
            .lines()
            .count(),
        1
    );

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;

    let (st, after_complete) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&owner_conn_id),
        Some(&json!({"itemId": item_id, "controlId": owner_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{after_complete}");
    assert_eq!(after_complete["error"]["code"], "subagent_stale");

    drop(owner_ws);
    drop(mobile_ws);
    server.stop().await;
}

#[tokio::test]
async fn claude_control_error_ws_reconnect_and_server_restart_durability() {
    let server = IsolatedServer::start("error-restart").await;
    let port = server.port();
    let cli = server.root.join("fake-claude-err");
    write_executable(
        &cli,
        &fake_claude_script("2.1.353 (Claude Code)", "control_error", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let (ws1, conn_err) = connect_ws(port, TEST_TOKEN).await;
    let sid_err = create_claude_session(&server, "supervised", "Error response test").await;
    let (_, snap_err) =
        wait_for_controllable(port, &sid_err, TEST_TOKEN, &conn_err, &["child1"]).await;
    let err_item_id = find_child(&snap_err, "child1").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let err_cid = find_child(&snap_err, "child1").unwrap()["controlId"]
        .as_str()
        .unwrap()
        .to_string();
    let err_path = format!("/api/sessions/{sid_err}/subagents/stop");

    let (st, unknown_reply) = send_http_with_conn(
        port,
        "POST",
        &err_path,
        Some(TEST_TOKEN),
        Some(&conn_err),
        Some(&json!({"itemId": err_item_id, "controlId": err_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{unknown_reply}");
    assert_eq!(unknown_reply, json!({"status": "unknown"}));

    let (st, dup_unknown) = send_http_with_conn(
        port,
        "POST",
        &err_path,
        Some(TEST_TOKEN),
        Some(&conn_err),
        Some(&json!({"itemId": err_item_id, "controlId": err_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{dup_unknown}");
    assert_eq!(dup_unknown, json!({"status": "unknown"}));
    assert_eq!(
        fs::read_to_string(server.root.join("stop_requests.jsonl"))
            .expect("log")
            .lines()
            .count(),
        1
    );

    drop(ws1);
    tokio::time::sleep(Duration::from_millis(120)).await;

    let (st, after_ws_drop) = send_http_with_conn(
        port,
        "POST",
        &err_path,
        Some(TEST_TOKEN),
        Some(&conn_err),
        Some(&json!({"itemId": err_item_id, "controlId": err_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{after_ws_drop}");
    assert_eq!(after_ws_drop["error"]["code"], "subagent_stale");

    let (_, snap_after_drop) = send_http(
        port,
        "GET",
        &format!("/api/sessions/{sid_err}/snapshot"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    let c1_after = find_child(&snap_after_drop, "child1").expect("child1 after drop");
    assert_eq!(c1_after["status"], "in_progress");
    assert!(c1_after.get("controllable").is_none() && c1_after.get("controlId").is_none());

    fs::write(server.root.join("release"), "go").expect("release err");
    wait_for_children(
        port,
        &sid_err,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;
    let _ = fs::remove_file(server.root.join("release"));

    let cli_hold = server.root.join("fake-claude-hold");
    write_executable(
        &cli_hold,
        &fake_claude_script("2.1.353 (Claude Code)", "success_then_hold", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli_hold));

    let sid_restart = create_claude_session(&server, "supervised", "Restart durability test").await;
    let (ws_restart, conn_restart) = connect_ws(port, TEST_TOKEN).await;
    let (_, snap_r) =
        wait_for_controllable(port, &sid_restart, TEST_TOKEN, &conn_restart, &["child1"]).await;
    let restart_item_id = find_child(&snap_r, "child1").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let restart_cid = find_child(&snap_r, "child1").unwrap()["controlId"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, req_reply) = send_http_with_conn(
        port,
        "POST",
        &format!("/api/sessions/{sid_restart}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&conn_restart),
        Some(&json!({"itemId": restart_item_id, "controlId": restart_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{req_reply}");
    assert_eq!(req_reply, json!({"status": "requested"}));
    drop(ws_restart);

    let server = server.restart().await;
    let new_port = server.port();

    let conn = Connection::open_with_flags(server.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open db after restart");
    let state: String = conn
        .query_row(
            "SELECT state FROM subagent_stop_requests WHERE session_id = ?1 AND item_id = ?2",
            [&sid_restart, &restart_item_id],
            |r| r.get(0),
        )
        .expect("persisted stop exists");
    assert_eq!(state, "unknown");
    drop(conn);

    let (st, post_restart_snap) = send_http(
        new_port,
        "GET",
        &format!("/api/sessions/{sid_restart}/snapshot"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let post_c1 = find_child(&post_restart_snap, "child1").expect("post restart child1");
    assert!(post_c1.get("controllable").is_none() && post_c1.get("controlId").is_none());

    let (st, stale_restart) = send_http(
        new_port,
        "POST",
        &format!("/api/sessions/{sid_restart}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&json!({"itemId": restart_item_id, "controlId": restart_cid})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_restart}");
    assert_eq!(stale_restart["error"]["code"], "subagent_stale");

    server.stop().await;
}

#[tokio::test]
async fn claude_pre_send_handle_lost_409_runner_unavailable_503_persist_fail_500() {
    let server = IsolatedServer::start("pre-send-failures").await;
    let port = server.port();
    let cli = server.root.join("fake-claude");
    write_executable(
        &cli,
        &fake_claude_script("2.1.353 (Claude Code)", "three_children", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let sid = create_claude_session(&server, "supervised", "Pre-send failure checks").await;
    let (pre_ws, pre_conn) = connect_ws(port, TEST_TOKEN).await;
    let (_, snap) = wait_for_controllable(
        port,
        &sid,
        TEST_TOKEN,
        &pre_conn,
        &["child1", "child2", "child3"],
    )
    .await;
    let c1 = find_child(&snap, "child1").expect("c1");
    let c2 = find_child(&snap, "child2").expect("c2");
    let c3 = find_child(&snap, "child3").expect("c3");
    let path = format!("/api/sessions/{sid}/subagents/stop");

    assert!(
        server
            .srv
            .subagent_control()
            .test_lose_handle(&sid, c1["id"].as_str().unwrap())
    );
    let (st, lost_reply) = send_http_with_conn(
        port,
        "POST",
        &path,
        Some(TEST_TOKEN),
        Some(&pre_conn),
        Some(&json!({"itemId": c1["id"], "controlId": c1["controlId"]})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{lost_reply}");
    assert_eq!(lost_reply["error"]["code"], "subagent_not_controllable");

    server
        .srv
        .subagent_control()
        .test_set_force_persist_failure(true);
    let (st, db_err_reply) = send_http_with_conn(
        port,
        "POST",
        &path,
        Some(TEST_TOKEN),
        Some(&pre_conn),
        Some(&json!({"itemId": c3["id"], "controlId": c3["controlId"]})),
    )
    .await;
    server
        .srv
        .subagent_control()
        .test_set_force_persist_failure(false);
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{db_err_reply}");
    assert_eq!(db_err_reply["error"]["code"], "database_error");

    assert!(
        server
            .srv
            .subagent_control()
            .test_disconnect_runner(&sid, c2["id"].as_str().unwrap())
    );
    let (st, unavail_reply) = send_http_with_conn(
        port,
        "POST",
        &path,
        Some(TEST_TOKEN),
        Some(&pre_conn),
        Some(&json!({"itemId": c2["id"], "controlId": c2["controlId"]})),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{unavail_reply}");
    assert_eq!(unavail_reply["error"]["code"], "runner_unavailable");
    drop(pre_ws);

    assert!(!server.root.join("stop_requests.jsonl").exists());

    let conn = Connection::open_with_flags(server.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open db readonly");
    let stop_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM subagent_stop_requests WHERE session_id = ?1",
            [&sid],
            |r| r.get(0),
        )
        .expect("count stops");
    assert_eq!(stop_count, 0);
    drop(conn);

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[
            ("child1", "completed"),
            ("child2", "completed"),
            ("child3", "completed"),
        ],
        true,
    )
    .await;

    server.stop().await;
}

#[tokio::test]
async fn claude_below_min_version_non_local_agent_and_non_stdio_stay_observe_only() {
    let server = IsolatedServer::start("observe-only-gates").await;
    let port = server.port();
    let (obs_ws, obs_conn) = connect_ws(port, TEST_TOKEN).await;

    let old_cli = server.root.join("fake-claude-old");
    write_executable(
        &old_cli,
        &fake_claude_script("2.1.352 (Claude Code)", "stop_immediately", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(old_cli));
    let sid_old = create_claude_session(&server, "supervised", "Old version").await;
    let (_, snap_old) = wait_for_children_with_conn(
        port,
        &sid_old,
        TEST_TOKEN,
        Some(&obs_conn),
        &[("child1", "in_progress")],
        false,
    )
    .await;
    let c1_old = find_child(&snap_old, "child1").expect("old child1");
    assert!(c1_old.get("controllable").is_none() && c1_old.get("controlId").is_none());
    let (st, old_reply) = send_http_with_conn(
        port,
        "POST",
        &format!("/api/sessions/{sid_old}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&obs_conn),
        Some(&json!({"itemId": c1_old["id"], "controlId": "unissued"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{old_reply}");
    assert_eq!(old_reply["error"]["code"], "subagent_not_controllable");
    fs::write(server.root.join("release"), "go").expect("release old");
    wait_for_children(port, &sid_old, TEST_TOKEN, &[("child1", "completed")], true).await;
    let _ = fs::remove_file(server.root.join("release"));

    let remote_cli = server.root.join("fake-claude-remote");
    write_executable(
        &remote_cli,
        &fake_claude_script("2.1.353 (Claude Code)", "stop_immediately", "remote_agent"),
    );
    server.srv.set_test_provider_bin(Some(remote_cli));
    let sid_remote = create_claude_session(&server, "supervised", "Remote agent task").await;
    let (_, snap_remote) = wait_for_children_with_conn(
        port,
        &sid_remote,
        TEST_TOKEN,
        Some(&obs_conn),
        &[("child1", "in_progress")],
        false,
    )
    .await;
    let c1_remote = find_child(&snap_remote, "child1").expect("remote child1");
    assert!(c1_remote.get("controllable").is_none() && c1_remote.get("controlId").is_none());
    let (st, remote_reply) = send_http_with_conn(
        port,
        "POST",
        &format!("/api/sessions/{sid_remote}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&obs_conn),
        Some(&json!({"itemId": c1_remote["id"], "controlId": "unissued"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{remote_reply}");
    assert_eq!(remote_reply["error"]["code"], "subagent_not_controllable");
    fs::write(server.root.join("release"), "go").expect("release remote");
    wait_for_children(
        port,
        &sid_remote,
        TEST_TOKEN,
        &[("child1", "completed")],
        true,
    )
    .await;
    let _ = fs::remove_file(server.root.join("release"));

    let cli = server.root.join("fake-claude-local");
    write_executable(
        &cli,
        &fake_claude_script("2.1.353 (Claude Code)", "stop_immediately", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli));
    for (autonomy, expected, error) in [
        ("auto", StatusCode::CONFLICT, "subagent_stale"),
        ("full", StatusCode::CONFLICT, "subagent_not_controllable"),
        ("read_only", StatusCode::FORBIDDEN, "forbidden"),
    ] {
        let sid = create_claude_session(&server, autonomy, "Local agent").await;
        let (_, snap) = if autonomy == "auto" {
            wait_for_controllable(port, &sid, TEST_TOKEN, &obs_conn, &["child1"]).await
        } else {
            wait_for_children_with_conn(
                port,
                &sid,
                TEST_TOKEN,
                Some(&obs_conn),
                &[("child1", "in_progress")],
                false,
            )
            .await
        };
        let child = find_child(&snap, "child1").expect("local child");
        if autonomy != "auto" {
            assert!(child.get("controllable").is_none() && child.get("controlId").is_none());
        }
        let (st, reply) = send_http_with_conn(
            port,
            "POST",
            &format!("/api/sessions/{sid}/subagents/stop"),
            Some(TEST_TOKEN),
            Some(&obs_conn),
            Some(&json!({"itemId": child["id"], "controlId": "unissued"})),
        )
        .await;
        assert_eq!(st, expected, "{reply}");
        assert_eq!(reply["error"]["code"], error);
        assert!(!server.root.join("stop_requests.jsonl").exists());
        fs::write(server.root.join("release"), "go").expect("release local");
        wait_for_children(port, &sid, TEST_TOKEN, &[("child1", "completed")], true).await;
        fs::remove_file(server.root.join("release")).unwrap();
    }

    drop(obs_ws);
    server.stop().await;
}

#[tokio::test]
async fn claude_missing_control_response_times_out_to_unknown_without_hanging_parent() {
    let server = IsolatedServer::start("no-response-timeout").await;
    let port = server.port();
    let cli = server.root.join("fake-claude-silent");
    write_executable(
        &cli,
        &fake_claude_script(
            "2.1.353 (Claude Code)",
            "no_response_wait_eof",
            "local_agent",
        ),
    );
    server.srv.set_test_provider_bin(Some(cli));
    server
        .srv
        .subagent_control()
        .test_set_response_timeout(Some(Duration::from_millis(300)));

    let sid = create_claude_session(&server, "supervised", "Missing control response").await;
    let (silent_ws, silent_conn) = connect_ws(port, TEST_TOKEN).await;
    let (_, snap) =
        wait_for_controllable(port, &sid, TEST_TOKEN, &silent_conn, &["child1", "child2"]).await;
    let c1 = find_child(&snap, "child1").expect("child1");
    let item_id = c1["id"].as_str().unwrap().to_string();

    let (st, stop_reply) = send_http_with_conn(
        port,
        "POST",
        &format!("/api/sessions/{sid}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&silent_conn),
        Some(&json!({"itemId": item_id, "controlId": c1["controlId"]})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{stop_reply}");
    assert_eq!(stop_reply, json!({"status": "unknown"}));
    drop(silent_ws);

    let (_, settled) = wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;
    assert_eq!(settled["session"]["status"], "idle");

    let conn = Connection::open_with_flags(server.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open db readonly");
    let state: String = conn
        .query_row(
            "SELECT state FROM subagent_stop_requests WHERE session_id = ?1 AND item_id = ?2",
            [&sid, &item_id],
            |r| r.get(0),
        )
        .expect("persisted unknown stop");
    assert_eq!(state, "unknown");
    drop(conn);

    server.stop().await;
}

#[tokio::test]
async fn two_local_http_clients_get_distinct_control_ids_and_race_to_one_accepted() {
    let server = IsolatedServer::start("local-race").await;
    let port = server.port();
    let cli = server.root.join("fake-claude-local-race");
    write_executable(
        &cli,
        &fake_claude_script(
            "2.1.353 (Claude Code)",
            "delayed_success_no_auto_stop",
            "local_agent",
        ),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let sid = create_claude_session(&server, "supervised", "Two local clients race").await;
    let (ws_a, conn_a) = connect_ws(port, TEST_TOKEN).await;
    let (ws_b, conn_b) = connect_ws(port, TEST_TOKEN).await;
    let (_, snap_a) = wait_for_controllable(port, &sid, TEST_TOKEN, &conn_a, &["child1"]).await;
    let (_, snap_b) = wait_for_controllable(port, &sid, TEST_TOKEN, &conn_b, &["child1"]).await;

    let c1_a = find_child(&snap_a, "child1").expect("child1 a");
    let c1_b = find_child(&snap_b, "child1").expect("child1 b");
    let item_id = c1_a["id"].as_str().unwrap().to_string();
    let cid_a = c1_a["controlId"].as_str().unwrap().to_string();
    let cid_b = c1_b["controlId"].as_str().unwrap().to_string();
    assert_ne!(cid_a, cid_b);

    let stop_path = format!("/api/sessions/{sid}/subagents/stop");
    let body_a = json!({"itemId": item_id, "controlId": cid_a});
    let body_b = json!({"itemId": item_id, "controlId": cid_b});
    let (res_a, res_b) = tokio::join!(
        send_http_with_conn(
            port,
            "POST",
            &stop_path,
            Some(TEST_TOKEN),
            Some(&conn_a),
            Some(&body_a),
        ),
        send_http_with_conn(
            port,
            "POST",
            &stop_path,
            Some(TEST_TOKEN),
            Some(&conn_b),
            Some(&body_b),
        ),
    );
    drop(ws_a);
    drop(ws_b);

    let accepted_count = [res_a.0, res_b.0]
        .iter()
        .filter(|&&st| st == StatusCode::ACCEPTED)
        .count();
    let stale_count = [(&res_a), (&res_b)]
        .iter()
        .filter(|(st, v)| *st == StatusCode::CONFLICT && v["error"]["code"] == "subagent_stale")
        .count();
    assert_eq!(accepted_count, 1, "a={res_a:?} b={res_b:?}");
    assert_eq!(stale_count, 1, "a={res_a:?} b={res_b:?}");
    assert_eq!(
        fs::read_to_string(server.root.join("stop_requests.jsonl"))
            .expect("stop log")
            .lines()
            .count(),
        1
    );

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;

    server.stop().await;
}

async fn recv_ws_child_control_id(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    session_id: &str,
    child_thread_id: &str,
) -> (String, String) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(msg) = ws.next().await {
            let Ok(Message::Text(text)) = msg else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let Some(events) = val["events"].as_array() else {
                continue;
            };
            for ev in events {
                if ev["sessionId"] != session_id {
                    continue;
                }
                let item = &ev["payload"]["item"];
                if item["kind"] == "subagent"
                    && item["childThreadId"] == child_thread_id
                    && item["controllable"] == json!(true)
                    && let (Some(item_id), Some(cid)) =
                        (item["id"].as_str(), item["controlId"].as_str())
                    && !cid.is_empty()
                {
                    return (item_id.to_string(), cid.to_string());
                }
            }
        }
        panic!("ws closed before receiving controlId for {child_thread_id}");
    })
    .await
    .expect("timed out waiting for ws controlId")
}

#[tokio::test]
async fn multi_ws_local_disconnect_invalidates_http_and_dropped_ws_grants_while_keeping_sibling_ws_alive()
 {
    let server = IsolatedServer::start("multi-ws-disconnect").await;
    let port = server.port();
    let cli = server.root.join("fake-claude-multi-ws");
    write_executable(
        &cli,
        &fake_claude_script("2.1.353 (Claude Code)", "wait_start", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let sid = create_claude_session(&server, "supervised", "Multi WS disconnect test").await;
    let (mut ws1, conn_ws1) = connect_ws(port, TEST_TOKEN).await;
    let (mut ws2, conn_ws2) = connect_ws(port, TEST_TOKEN).await;
    let sub_msg = json!({"type": "subscribe", "sessionId": sid}).to_string();
    ws1.send(Message::Text(sub_msg.clone().into()))
        .await
        .expect("sub ws1");
    ws2.send(Message::Text(sub_msg.into()))
        .await
        .expect("sub ws2");
    tokio::time::sleep(Duration::from_millis(80)).await;

    fs::write(server.root.join("start_go"), "go").expect("start_go");

    let (item_id_1, cid_ws1) = recv_ws_child_control_id(&mut ws1, &sid, "child1").await;
    let (item_id_2, cid_ws2) = recv_ws_child_control_id(&mut ws2, &sid, "child1").await;
    assert_eq!(item_id_1, item_id_2);
    assert_ne!(cid_ws1, cid_ws2);

    let (_, snap_ws1) = wait_for_controllable(port, &sid, TEST_TOKEN, &conn_ws1, &["child1"]).await;
    let cid_http_ws1 = find_child(&snap_ws1, "child1").unwrap()["controlId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(cid_http_ws1, cid_ws1);

    let (_, snap_ws2) = wait_for_controllable(port, &sid, TEST_TOKEN, &conn_ws2, &["child1"]).await;
    let cid_http_ws2 = find_child(&snap_ws2, "child1").unwrap()["controlId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(cid_http_ws2, cid_ws2);

    drop(ws1);
    tokio::time::sleep(Duration::from_millis(120)).await;

    let stop_path = format!("/api/sessions/{sid}/subagents/stop");
    let (st_ws1, body_ws1) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&conn_ws1),
        Some(&json!({"itemId": item_id_1, "controlId": cid_ws1})),
    )
    .await;
    assert_eq!(st_ws1, StatusCode::CONFLICT, "{body_ws1}");
    assert_eq!(body_ws1["error"]["code"], "subagent_stale");

    let (st_ws1_via_ws2, body_ws1_via_ws2) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&conn_ws2),
        Some(&json!({"itemId": item_id_1, "controlId": cid_ws1})),
    )
    .await;
    assert_eq!(st_ws1_via_ws2, StatusCode::CONFLICT, "{body_ws1_via_ws2}");
    assert_eq!(body_ws1_via_ws2["error"]["code"], "subagent_stale");
    assert!(!server.root.join("stop_requests.jsonl").exists());

    let (st_ws2, body_ws2) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&conn_ws2),
        Some(&json!({"itemId": item_id_1, "controlId": cid_ws2})),
    )
    .await;
    assert_eq!(st_ws2, StatusCode::ACCEPTED, "{body_ws2}");
    assert_eq!(body_ws2, json!({"status": "requested"}));

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "cancelled"), ("child2", "completed")],
        true,
    )
    .await;
    drop(ws2);
    server.stop().await;
}

#[tokio::test]
async fn client_disconnect_mid_stop_request_still_dispatches_and_settles_db_row() {
    let server = IsolatedServer::start("http-disconnect-m1").await;
    let port = server.port();
    let cli = server.root.join("fake-claude-m1");
    write_executable(
        &cli,
        &fake_claude_script(
            "2.1.353 (Claude Code)",
            "delayed_success_no_auto_stop",
            "local_agent",
        ),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let sid = create_claude_session(&server, "supervised", "HTTP disconnect M1").await;
    let (ws, conn_id) = connect_ws(port, TEST_TOKEN).await;
    let (_, snap) = wait_for_controllable(port, &sid, TEST_TOKEN, &conn_id, &["child1"]).await;
    let c1 = find_child(&snap, "child1").expect("child1");
    let item_id = c1["id"].as_str().unwrap().to_string();
    let cid = c1["controlId"].as_str().unwrap().to_string();

    let payload = serde_json::to_string(&json!({"itemId": item_id, "controlId": cid})).unwrap();
    let raw_req = format!(
        "POST /api/sessions/{sid}/subagents/stop HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Authorization: Bearer {TEST_TOKEN}\r\n\
         X-AF-Connection-Id: {conn_id}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {payload}",
        payload.len()
    );
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("raw connect");
    stream.write_all(raw_req.as_bytes()).await.expect("write");
    stream.flush().await.expect("flush");
    tokio::time::sleep(Duration::from_millis(60)).await;
    drop(stream);
    drop(ws);

    let db_path = server.db_path();
    let settled_state = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("open db readonly");
            let row: Option<String> = conn
                .query_row(
                    "SELECT state FROM subagent_stop_requests WHERE session_id = ?1 AND item_id = ?2",
                    [&sid, &item_id],
                    |r| r.get(0),
                )
                .ok();
            drop(conn);
            if row.as_deref() == Some("requested") {
                return row.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("detached dispatch must settle in_flight to requested");
    assert_eq!(settled_state, "requested");
    assert_eq!(
        fs::read_to_string(server.root.join("stop_requests.jsonl"))
            .expect("stop log")
            .lines()
            .count(),
        1
    );

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;
    server.stop().await;
}

#[tokio::test]
async fn mobile_device_revocation_between_admission_and_execution_returns_401_with_zero_side_effects()
 {
    let server = IsolatedServer::start("mobile-revoke-m4").await;
    let port = server.port();
    let cli = server.root.join("fake-claude-m4");
    write_executable(
        &cli,
        &fake_claude_script("2.1.353 (Claude Code)", "normal", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let mobile = pair_device(port, "dev-m4", "mobile:standard").await;
    let (mobile_ws, mobile_conn_id) = connect_ws(port, &mobile.token).await;
    let sid = create_claude_session(&server, "supervised", "Mobile revoke M4").await;
    let (_, snap) =
        wait_for_controllable(port, &sid, &mobile.token, &mobile_conn_id, &["child1"]).await;
    let c1 = find_child(&snap, "child1").expect("child1");
    let item_id = c1["id"].as_str().unwrap().to_string();
    let cid = c1["controlId"].as_str().unwrap().to_string();

    let child_lock = server
        .srv
        .subagent_control()
        .test_child_lock(&sid, &item_id);
    let held_guard = child_lock.lock_owned().await;

    let stop_path = format!("/api/sessions/{sid}/subagents/stop");
    let stop_body = json!({"itemId": item_id, "controlId": cid});
    let mobile_tok = mobile.token.clone();
    let mconn = mobile_conn_id.clone();
    let stop_task = tokio::spawn(async move {
        send_http_with_conn(
            port,
            "POST",
            &stop_path,
            Some(&mobile_tok),
            Some(&mconn),
            Some(&stop_body),
        )
        .await
    });

    tokio::time::sleep(Duration::from_millis(80)).await;
    let (revoke_st, revoke_body) = send_http(
        port,
        "DELETE",
        "/api/mobile/devices/current",
        Some(&mobile.token),
        None,
    )
    .await;
    assert_eq!(revoke_st, StatusCode::OK, "{revoke_body}");

    drop(held_guard);
    let (stop_st, stop_reply) = stop_task.await.expect("stop join");
    assert_eq!(stop_st, StatusCode::UNAUTHORIZED, "{stop_reply}");
    drop(mobile_ws);
    assert!(!server.root.join("stop_requests.jsonl").exists());

    let conn = Connection::open_with_flags(server.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open db readonly");
    let rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM subagent_stop_requests WHERE session_id = ?1",
            [&sid],
            |r| r.get(0),
        )
        .expect("count rows");
    assert_eq!(rows, 0);
    drop(conn);

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;
    server.stop().await;
}

#[tokio::test]
async fn post_spawn_binary_swap_keeps_turn_observe_only_without_control_ids() {
    let server = IsolatedServer::start("binary-swap-m4").await;
    let port = server.port();
    let (swap_ws, swap_conn) = connect_ws(port, TEST_TOKEN).await;
    let cli = server.root.join("fake-claude-swap");
    write_executable(
        &cli,
        &fake_claude_script(
            "2.1.352 (Claude Code)",
            "swap_binary_on_spawn",
            "local_agent",
        ),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let sid = create_claude_session(&server, "supervised", "Binary swap m4").await;
    let (_, snap) = wait_for_children_with_conn(
        port,
        &sid,
        TEST_TOKEN,
        Some(&swap_conn),
        &[("child1", "in_progress"), ("child2", "in_progress")],
        false,
    )
    .await;
    let c1 = find_child(&snap, "child1").expect("child1");
    assert!(c1.get("controllable").is_none());
    assert!(c1.get("controlId").is_none());

    let (st, err) = send_http_with_conn(
        port,
        "POST",
        &format!("/api/sessions/{sid}/subagents/stop"),
        Some(TEST_TOKEN),
        Some(&swap_conn),
        Some(&json!({"itemId": c1["id"], "controlId": "forged-swap"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "subagent_not_controllable");
    assert!(!server.root.join("stop_requests.jsonl").exists());

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;
    drop(swap_ws);
    server.stop().await;
}

#[tokio::test]
async fn ws_connection_id_binding_blocks_cross_client_theft_missing_header_and_ws_teardown_across_pooled_http()
 {
    let server = IsolatedServer::start("conn-binding-option-b").await;
    let port = server.port();
    let cli = server.root.join("fake-claude-conn-binding");
    write_executable(
        &cli,
        &fake_claude_script("2.1.353 (Claude Code)", "success_then_hold", "local_agent"),
    );
    server.srv.set_test_provider_bin(Some(cli));

    let mobile = pair_device(port, "writer-shared-session", "mobile:standard").await;
    let readonly = pair_device(port, "viewer-readonly", "mobile:readonly").await;
    let (ro_ws, ro_conn_id) = connect_ws_raw(port, &readonly.token).await;
    assert!(ro_conn_id.is_none());

    let (local_ws_a, local_conn_a) = connect_ws(port, TEST_TOKEN).await;
    let (local_ws_b, local_conn_b) = connect_ws(port, TEST_TOKEN).await;
    let (mobile_ws_a, mobile_conn_a) = connect_ws(port, &mobile.token).await;
    let (mobile_ws_b, mobile_conn_b) = connect_ws(port, &mobile.token).await;
    assert_ne!(local_conn_a, local_conn_b);
    assert_ne!(mobile_conn_a, mobile_conn_b);

    let sid =
        create_claude_session(&server, "supervised", "Connection binding counterexample").await;
    let stop_path = format!("/api/sessions/{sid}/subagents/stop");

    let (_, snap_local_a) =
        wait_for_controllable(port, &sid, TEST_TOKEN, &local_conn_a, &["child1", "child2"]).await;
    let local_c1 = find_child(&snap_local_a, "child1").expect("local child1");
    let item1 = local_c1["id"].as_str().unwrap().to_string();
    let local_cid_a = local_c1["controlId"].as_str().unwrap().to_string();

    let (st_no_hdr_snap, snap_no_hdr) = send_http(
        port,
        "GET",
        &format!("/api/sessions/{sid}/snapshot"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_no_hdr_snap, StatusCode::OK);
    let no_hdr_c1 = find_child(&snap_no_hdr, "child1").expect("no header child1");
    assert!(no_hdr_c1.get("controllable").is_none() && no_hdr_c1.get("controlId").is_none());

    let (st_wrong_principal_snap, snap_wrong_principal) = send_http_with_conn(
        port,
        "GET",
        &format!("/api/sessions/{sid}/snapshot"),
        Some(TEST_TOKEN),
        Some(&mobile_conn_a),
        None,
    )
    .await;
    assert_eq!(st_wrong_principal_snap, StatusCode::OK);
    let wrong_principal_c1 = find_child(&snap_wrong_principal, "child1").expect("wrong principal");
    assert!(
        wrong_principal_c1.get("controllable").is_none()
            && wrong_principal_c1.get("controlId").is_none()
    );

    let (st_missing_hdr, body_missing_hdr) = send_http(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(st_missing_hdr, StatusCode::CONFLICT, "{body_missing_hdr}");
    assert_eq!(body_missing_hdr["error"]["code"], "subagent_stale");

    let (st_forged_hdr, body_forged_hdr) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some("wsc_forged000000000000000000000000"),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(st_forged_hdr, StatusCode::CONFLICT, "{body_forged_hdr}");
    assert_eq!(body_forged_hdr["error"]["code"], "subagent_stale");

    let (st_local_b_steal, body_local_b_steal) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&local_conn_b),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(
        st_local_b_steal,
        StatusCode::CONFLICT,
        "local client B must not use local client A's controlId: {body_local_b_steal}"
    );
    assert_eq!(body_local_b_steal["error"]["code"], "subagent_stale");

    let (_, snap_mobile_a) = wait_for_controllable(
        port,
        &sid,
        &mobile.token,
        &mobile_conn_a,
        &["child1", "child2"],
    )
    .await;
    let mobile_c1 = find_child(&snap_mobile_a, "child1").expect("mobile child1");
    let mobile_cid_a = mobile_c1["controlId"].as_str().unwrap().to_string();
    assert_ne!(mobile_cid_a, local_cid_a);

    let (st_mobile_b_steal, body_mobile_b_steal) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(&mobile.token),
        Some(&mobile_conn_b),
        Some(&json!({"itemId": item1, "controlId": mobile_cid_a})),
    )
    .await;
    assert_eq!(
        st_mobile_b_steal,
        StatusCode::CONFLICT,
        "mobile conn B on same session must not use mobile conn A's controlId: {body_mobile_b_steal}"
    );
    assert_eq!(body_mobile_b_steal["error"]["code"], "subagent_stale");

    let (transient_ws, transient_conn) = connect_ws(port, TEST_TOKEN).await;
    let (_, snap_transient) =
        wait_for_controllable(port, &sid, TEST_TOKEN, &transient_conn, &["child1"]).await;
    let transient_cid = find_child(&snap_transient, "child1").unwrap()["controlId"]
        .as_str()
        .unwrap()
        .to_string();
    drop(transient_ws);
    tokio::time::sleep(Duration::from_millis(120)).await;

    let (reopened_ws, reopened_conn) = connect_ws(port, TEST_TOKEN).await;
    let (st_closed_hdr, body_closed_hdr) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&transient_conn),
        Some(&json!({"itemId": item1, "controlId": transient_cid})),
    )
    .await;
    assert_eq!(st_closed_hdr, StatusCode::CONFLICT, "{body_closed_hdr}");
    assert_eq!(body_closed_hdr["error"]["code"], "subagent_stale");

    let (st_reopened, body_reopened) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&reopened_conn),
        Some(&json!({"itemId": item1, "controlId": transient_cid})),
    )
    .await;
    assert_eq!(
        st_reopened,
        StatusCode::CONFLICT,
        "reopened WS conn must not use closed WS conn's controlId: {body_reopened}"
    );
    assert_eq!(body_reopened["error"]["code"], "subagent_stale");
    assert!(!server.root.join("stop_requests.jsonl").exists());

    let (st_win, body_win) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&local_conn_a),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(st_win, StatusCode::ACCEPTED, "{body_win}");
    assert_eq!(body_win, json!({"status": "requested"}));

    let (st_same_dup, body_same_dup) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&local_conn_a),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(st_same_dup, StatusCode::ACCEPTED, "{body_same_dup}");
    assert_eq!(body_same_dup, json!({"status": "requested"}));

    let (st_other_dup, body_other_dup) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&local_conn_b),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(
        st_other_dup,
        StatusCode::CONFLICT,
        "local client B must not replay winning controlId on duplicate path: {body_other_dup}"
    );
    assert_eq!(body_other_dup["error"]["code"], "subagent_stale");

    let (st_missing_dup, body_missing_dup) = send_http(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(st_missing_dup, StatusCode::CONFLICT, "{body_missing_dup}");
    assert_eq!(body_missing_dup["error"]["code"], "subagent_stale");

    drop(local_ws_a);
    tokio::time::sleep(Duration::from_millis(120)).await;

    let (st_closed_dup, body_closed_dup) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(TEST_TOKEN),
        Some(&local_conn_a),
        Some(&json!({"itemId": item1, "controlId": local_cid_a})),
    )
    .await;
    assert_eq!(st_closed_dup, StatusCode::CONFLICT, "{body_closed_dup}");
    assert_eq!(body_closed_dup["error"]["code"], "subagent_stale");

    let mobile_c2 = find_child(&snap_mobile_a, "child2").expect("mobile child2");
    let item2 = mobile_c2["id"].as_str().unwrap().to_string();
    let mobile_cid2_a = mobile_c2["controlId"].as_str().unwrap().to_string();

    let (st_mobile_win, body_mobile_win) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(&mobile.token),
        Some(&mobile_conn_a),
        Some(&json!({"itemId": item2, "controlId": mobile_cid2_a})),
    )
    .await;
    assert_eq!(st_mobile_win, StatusCode::ACCEPTED, "{body_mobile_win}");
    assert_eq!(body_mobile_win, json!({"status": "requested"}));

    let (st_mobile_dup_b, body_mobile_dup_b) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(&mobile.token),
        Some(&mobile_conn_b),
        Some(&json!({"itemId": item2, "controlId": mobile_cid2_a})),
    )
    .await;
    assert_eq!(
        st_mobile_dup_b,
        StatusCode::CONFLICT,
        "mobile conn B on same session must not replay winning controlId: {body_mobile_dup_b}"
    );
    assert_eq!(body_mobile_dup_b["error"]["code"], "subagent_stale");

    let (st_mobile_dup_a, body_mobile_dup_a) = send_http_with_conn(
        port,
        "POST",
        &stop_path,
        Some(&mobile.token),
        Some(&mobile_conn_a),
        Some(&json!({"itemId": item2, "controlId": mobile_cid2_a})),
    )
    .await;
    assert_eq!(st_mobile_dup_a, StatusCode::ACCEPTED, "{body_mobile_dup_a}");
    assert_eq!(body_mobile_dup_a, json!({"status": "requested"}));

    let log = fs::read_to_string(server.root.join("stop_requests.jsonl")).expect("stop log");
    assert_eq!(log.lines().count(), 2);

    fs::write(server.root.join("release"), "go").expect("release");
    wait_for_children(
        port,
        &sid,
        TEST_TOKEN,
        &[("child1", "completed"), ("child2", "completed")],
        true,
    )
    .await;

    drop(ro_ws);
    drop(local_ws_b);
    drop(reopened_ws);
    drop(mobile_ws_a);
    drop(mobile_ws_b);
    server.stop().await;
}

#[path = "../fixtures/grok_subagent_stop.rs"]
mod grok_subagent_stop;

#[tokio::test]
async fn grok_stops_only_the_selected_teammate_on_a_verified_connection() {
    for kind in [
        "cancelled",
        "already_finished",
        "not_found",
        "unsupported",
        "disconnected",
    ] {
        let server = IsolatedServer::start(kind).await;
        let port = server.port();
        let cli = server.root.join("grok");
        fs::write(server.root.join("outcome"), kind).unwrap();
        write_executable(&cli, grok_subagent_stop::SCRIPT);
        server.srv.set_test_provider_bin(Some(cli));
        let writer = pair_device(port, "writer", "mobile:standard").await;
        let reader = pair_device(port, "reader", "mobile:readonly").await;
        let (_ws, conn) = connect_ws(port, &writer.token).await;
        let sid = create_session(&server, "grok", "supervised", "Run two teammates").await;
        let running = [("child1", "in_progress"), ("child2", "in_progress")];
        let (_, snap) =
            wait_for_children_with_conn(port, &sid, &writer.token, Some(&conn), &running, false)
                .await;
        assert!(find_child(&snap, "orphan").is_none());
        let a = find_child(&snap, "child1").unwrap();
        let b = find_child(&snap, "child2").unwrap();
        let path = format!("/api/sessions/{sid}/subagents/stop");
        let body =
            json!({"itemId":a["id"], "controlId":a["controlId"].as_str().unwrap_or("invalid")});
        let (denied, _) = send_http_with_conn(
            port,
            "POST",
            &path,
            Some(&reader.token),
            Some(&conn),
            Some(&body),
        )
        .await;
        assert_eq!(denied, StatusCode::FORBIDDEN);
        assert!(!server.root.join("stops").exists());
        let (code, reply) = send_http_with_conn(
            port,
            "POST",
            &path,
            Some(&writer.token),
            Some(&conn),
            Some(&body),
        )
        .await;
        if kind == "unsupported" {
            assert!(a.get("controlId").is_none() && b.get("controlId").is_none());
            assert_eq!(code, StatusCode::CONFLICT, "{reply}");
            assert_eq!(reply["error"]["code"], "subagent_not_controllable");
        } else {
            assert_ne!(a["controlId"], b["controlId"]);
            assert_eq!(code, StatusCode::ACCEPTED, "{reply}");
            assert_eq!(
                reply["status"],
                if kind == "cancelled" {
                    "requested"
                } else {
                    "unknown"
                }
            );
            let active = if kind == "cancelled" {
                "cancelled"
            } else {
                "in_progress"
            };
            wait_for_children(
                port,
                &sid,
                TEST_TOKEN,
                &[("child1", active), ("child2", "in_progress")],
                false,
            )
            .await;
        }
        fs::write(server.root.join("release"), "go").unwrap();
        let final_a = if kind == "cancelled" {
            "cancelled"
        } else {
            "completed"
        };
        let (_, done) = wait_for_children(
            port,
            &sid,
            TEST_TOKEN,
            &[("child1", final_a), ("child2", "completed")],
            true,
        )
        .await;
        assert!(done["items"].to_string().contains("leader finished"));
        let log = fs::read_to_string(server.root.join("stops")).unwrap_or_default();
        if matches!(kind, "unsupported" | "disconnected") {
            assert!(log.is_empty());
        } else {
            assert_eq!(
                serde_json::from_str::<Value>(&log).unwrap(),
                json!(["_x.ai/subagent/cancel",{"sessionId":"lead","subagentId":"child1"}])
            );
        }
        server.stop().await;
    }
}
