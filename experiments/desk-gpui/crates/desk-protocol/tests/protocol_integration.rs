use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use desk_protocol::{
    AF_INBOX_READ_ONLY_CODE, AfAttachRetryCleared, AfAttachRetryRequest, ApprovalDecision,
    ConnectionState, DeskClient, DeskConfig, DeskError, DiffScope, InboxItemKind, InboxItemStatus,
    Item, OutputOrigin, PtyBinding, PtyBindingStore, PtyClient, PtyEvent, RealtimeClient,
    RealtimeNotice, RealtimeOptions, ResyncReason, RuntimeResponse, SendMessageStatus,
    SessionStatus, StartSessionOutcome, StartSessionRequest, ToolKind, TranscriptSearchQuery,
    TranscriptSearchRole, WhenBusy, WorktreeCleanupStatus, discover_local_desk,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify, mpsc};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::{accept_async, accept_hdr_async};

const TEST_TOKEN: &str = "install-token-test-139";

struct MockServerState {
    snapshot_seq: u64,
    snapshot_calls: usize,
    ws_subscribes: Vec<u64>,
    ws_connection_count: usize,
    ws_drop_on_first_subscribe: bool,
    ws_trigger_resync_once: bool,
    pty_requests: Vec<String>,
    pty_requests_without_id: usize,
    pty_received_commands: Vec<Value>,
    pty_kill_count: usize,
    pty_close_count: usize,
    pty_scrollback: String,
    diff_requests: Vec<(String, Value)>,
    session_snapshot_requests: Vec<String>,
    session_message_requests: Vec<(String, Value)>,
    session_interrupts: Vec<String>,
    ws_emit_agent_item_on_seq10: bool,
    ws_emit_inbox_on_seq10: bool,
    respond_requests: Vec<(String, Value)>,
    resolve_requests: Vec<(String, Value)>,
    dismiss_requests: Vec<Value>,
    start_session_requests: Vec<Value>,
    stop_requests: Vec<String>,
    archive_requests: Vec<(String, Value)>,
    search_requests: Vec<String>,
    health_auth_headers: Vec<Option<String>>,
    attach_retry_requests: Vec<Value>,
}

impl Default for MockServerState {
    fn default() -> Self {
        Self {
            snapshot_seq: 10,
            snapshot_calls: 0,
            ws_subscribes: Vec::new(),
            ws_connection_count: 0,
            ws_drop_on_first_subscribe: false,
            ws_trigger_resync_once: false,
            pty_requests: Vec::new(),
            pty_requests_without_id: 0,
            pty_received_commands: Vec::new(),
            pty_kill_count: 0,
            pty_close_count: 0,
            pty_scrollback: "PRE_CLOSE_MARKER\r\n".to_string(),
            diff_requests: Vec::new(),
            session_snapshot_requests: Vec::new(),
            session_message_requests: Vec::new(),
            session_interrupts: Vec::new(),
            ws_emit_agent_item_on_seq10: false,
            ws_emit_inbox_on_seq10: false,
            respond_requests: Vec::new(),
            resolve_requests: Vec::new(),
            dismiss_requests: Vec::new(),
            start_session_requests: Vec::new(),
            stop_requests: Vec::new(),
            archive_requests: Vec::new(),
            search_requests: Vec::new(),
            health_auth_headers: Vec::new(),
            attach_retry_requests: Vec::new(),
        }
    }
}

async fn spawn_mock_server(state: Arc<Mutex<MockServerState>>) -> (String, Arc<Notify>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://127.0.0.1:{}", addr.port());
    let notify = Arc::new(Notify::new());
    let notify_bg = notify.clone();

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let st = state.clone();
            let n = notify_bg.clone();
            tokio::spawn(async move {
                handle_connection(stream, st, n).await;
            });
        }
    });

    (url, notify)
}

async fn handle_connection(
    stream: TcpStream,
    state: Arc<Mutex<MockServerState>>,
    notify: Arc<Notify>,
) {
    let mut peek_buf = [0u8; 4096];
    let Ok(n) = stream.peek(&mut peek_buf).await else {
        return;
    };
    let head = String::from_utf8_lossy(&peek_buf[..n]);
    let is_ws = head.to_ascii_lowercase().contains("upgrade: websocket");

    if is_ws {
        handle_ws(stream, state, notify).await;
    } else {
        handle_http(stream, state).await;
    }
}

async fn handle_http(stream: TcpStream, state: Arc<Mutex<MockServerState>>) {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await.unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let path = parts[1];

    let mut headers = HashMap::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).await.is_err() {
        return;
    }

    let expected_auth = format!("Bearer {TEST_TOKEN}");
    let mut stream = reader.into_inner();
    if method == "GET" && path == "/api/health" {
        state
            .lock()
            .await
            .health_auth_headers
            .push(headers.get("authorization").cloned());
        let _ = write_http_response(
            &mut stream,
            200,
            &json!({
                "ok": true,
                "name": "agentflow",
                "version": "0.7.7-test",
                "uptimeSec": 12.5
            }),
        )
        .await;
        return;
    }

    if headers.get("authorization").map(String::as_str) != Some(expected_auth.as_str()) {
        let _ = write_http_response(&mut stream, 401, &json!({ "error": "unauthorized" })).await;
        return;
    }

    if method == "GET" && path == "/api/snapshot" {
        let snap = {
            let mut guard = state.lock().await;
            guard.snapshot_calls += 1;
            let seq = guard.snapshot_seq;
            json!({
                "seq": seq,
                "serverVersion": "0.7.7",
                "generatedAt": "2026-11-26T09:00:00.000Z",
                "settings": {},
                "projects": [{
                    "id": "proj-1",
                    "name": "Desk",
                    "slug": "desk",
                    "path": "/repo",
                    "kind": "local",
                    "createdAt": "2026-11-26T00:00:00.000Z",
                    "updatedAt": "2026-11-26T00:00:00.000Z",
                    "archivedAt": null
                }],
                "sessions": [{
                    "id": "sess-1",
                    "projectId": "proj-1",
                    "role": "agent",
                    "purpose": "Initial task",
                    "status": "running",
                    "cwd": "/repo",
                    "provider": "claude",
                    "af_run": "run-1",
                    "createdAt": "2026-11-26T00:00:00.000Z",
                    "updatedAt": "2026-11-26T00:00:00.000Z"
                }],
                "runner": {
                    "state": "connected",
                    "runnerId": "home",
                    "version": "0.7.7",
                    "providers": [],
                    "lastError": null,
                    "responsive": true
                },
                "inbox": [{
                    "id": "inb-snap-1",
                    "kind": "approval",
                    "status": "open",
                    "priority": "high",
                    "notify": "needs_you",
                    "title": "Approve tool",
                    "sessionId": "sess-1",
                    "requestId": "req-1",
                    "createdAt": "2026-11-26T09:00:00.000Z",
                    "updatedAt": "2026-11-26T09:00:00.000Z"
                }],
                "af": {
                    "cards": [{ "key": "card:139", "card_state": "RUNNING", "run": "run-1" }],
                    "runs": [{ "run": "run-1", "project": "proj-1", "desired": "live", "card_state": "RUNNING", "worktree": "/repo" }]
                }
            })
        };
        let _ = write_http_response(&mut stream, 200, &snap).await;
        return;
    }

    if method == "POST" && path.starts_with("/api/sessions/") && path.ends_with("/diff") {
        let session_id = path
            .trim_start_matches("/api/sessions/")
            .trim_end_matches("/diff")
            .to_string();
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state
            .lock()
            .await
            .diff_requests
            .push((session_id, parsed_body.clone()));

        let res = json!({
            "scope": parsed_body,
            "files": [{
                "path": "src/main.rs",
                "change": "modify",
                "additions": 2,
                "deletions": 1,
                "patch": "diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1,2 +1,3 @@\n fn main() {\n-    old();\n+    new_one();\n+    new_two();\n"
            }],
            "turns": [{
                "id": "turn-1",
                "index": 1,
                "label": "Turn 1",
                "at": "2026-11-26T09:00:00.000Z"
            }]
        });
        let _ = write_http_response(&mut stream, 200, &res).await;
        return;
    }

    if method == "GET" && path.starts_with("/api/sessions/") && path.contains("/snapshot") {
        state
            .lock()
            .await
            .session_snapshot_requests
            .push(path.to_string());
        let snap = json!({
            "seq": 10,
            "session": {
                "id": "sess-1",
                "projectId": "proj-1",
                "role": "agent",
                "purpose": "Initial task",
                "status": "idle",
                "cwd": "/repo",
                "provider": "fake",
                "createdAt": "2026-11-26T00:00:00.000Z",
                "updatedAt": "2026-11-26T00:00:00.000Z"
            },
            "threads": [{
                "id": "th-1",
                "sessionId": "sess-1",
                "createdAt": "2026-11-26T00:00:00.000Z"
            }],
            "turns": [{
                "id": "turn-1",
                "threadId": "th-1",
                "sessionId": "sess-1",
                "status": "completed",
                "startedAt": "2026-11-26T00:00:00.000Z"
            }],
            "items": [
                {
                    "sessionId": "sess-1",
                    "threadId": "th-1",
                    "turnId": "turn-1",
                    "position": 0,
                    "item": {
                        "id": "item-1",
                        "status": "completed",
                        "kind": "user_message",
                        "input": { "text": "Inspect repo", "attachments": [] }
                    }
                },
                {
                    "sessionId": "sess-1",
                    "threadId": "th-1",
                    "turnId": "turn-1",
                    "position": 1,
                    "item": {
                        "id": "item-2",
                        "status": "completed",
                        "kind": "assistant_message",
                        "text": "Inspected."
                    }
                }
            ],
            "earlierTurns": 0,
            "hasMoreTurns": false
        });
        let _ = write_http_response(&mut stream, 200, &snap).await;
        return;
    }

    if method == "POST" && path == "/api/sessions/sess-1/messages" {
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state
            .lock()
            .await
            .session_message_requests
            .push(("sess-1".to_string(), parsed_body));
        let _ = write_http_response(&mut stream, 200, &json!({ "status": "sent" })).await;
        return;
    }

    if method == "POST" && path == "/api/sessions/sess-1/interrupt" {
        state
            .lock()
            .await
            .session_interrupts
            .push("sess-1".to_string());
        let _ = write_http_response(&mut stream, 200, &json!({ "ok": true })).await;
        return;
    }

    if method == "GET" && path == "/api/inbox" {
        let items = json!([{
            "id": "inb-1",
            "kind": "approval",
            "status": "open",
            "priority": "high",
            "notify": "needs_you",
            "title": "Run deployment check",
            "sessionId": "sess-1",
            "requestId": "req-1",
            "createdAt": "2026-11-26T09:00:00.000Z",
            "updatedAt": "2026-11-26T09:00:00.000Z"
        }]);
        let _ = write_http_response(&mut stream, 200, &items).await;
        return;
    }

    if method == "POST" && path == "/api/sessions/sess-1/respond" {
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state
            .lock()
            .await
            .respond_requests
            .push(("sess-1".to_string(), parsed_body));
        let _ = write_http_response(&mut stream, 200, &json!({ "ok": true })).await;
        return;
    }

    if method == "POST" && path == "/api/af/attach/retry" {
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state
            .lock()
            .await
            .attach_retry_requests
            .push(parsed_body.clone());
        let project = parsed_body
            .get("project")
            .and_then(Value::as_str)
            .unwrap_or("");
        let card = parsed_body
            .get("card")
            .and_then(Value::as_str)
            .unwrap_or("");
        if project == "boot-hold" {
            let _ = write_http_response(
                &mut stream,
                409,
                &json!({
                    "error": {
                        "code": "host_boot_hold",
                        "message": "host is in boot-hold"
                    }
                }),
            )
            .await;
            return;
        }
        if project == "stopped-loop" {
            let _ = write_http_response(
                &mut stream,
                409,
                &json!({
                    "error": {
                        "code": "attach_loop_not_running",
                        "message": "attach loop is not running"
                    }
                }),
            )
            .await;
            return;
        }
        let cleared = if card == "card:empty" {
            json!([])
        } else {
            json!(["stalled"])
        };
        let _ =
            write_http_response(&mut stream, 200, &json!({ "ok": true, "cleared": cleared })).await;
        return;
    }

    if method == "POST" && path.starts_with("/api/inbox/") && path.ends_with("/resolve") {
        let item_id = path
            .trim_start_matches("/api/inbox/")
            .trim_end_matches("/resolve")
            .to_string();
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state
            .lock()
            .await
            .resolve_requests
            .push((item_id.clone(), parsed_body));
        if item_id.starts_with("af%3A") || item_id.starts_with("af:") {
            let _ = write_http_response(
                &mut stream,
                409,
                &json!({
                    "error": {
                        "code": "af_inbox_read_only",
                        "message": "af: inbox items are governed by af verbs"
                    }
                }),
            )
            .await;
            return;
        }
        let resolved = json!({
            "id": item_id,
            "kind": "approval",
            "status": "resolved",
            "priority": "high",
            "notify": "needs_you",
            "title": "Run deployment check",
            "createdAt": "2026-11-26T09:00:00.000Z",
            "updatedAt": "2026-11-26T09:01:00.000Z",
            "resolvedAt": "2026-11-26T09:01:00.000Z"
        });
        let _ = write_http_response(&mut stream, 200, &resolved).await;
        return;
    }

    if method == "POST" && path == "/api/inbox/dismiss" {
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state
            .lock()
            .await
            .dismiss_requests
            .push(parsed_body.clone());
        let ids: Vec<String> = parsed_body
            .get("ids")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let non_af: Vec<String> = ids
            .iter()
            .filter(|id| !id.starts_with("af:"))
            .cloned()
            .collect();
        let af_ids: Vec<String> = ids
            .iter()
            .filter(|id| id.starts_with("af:"))
            .cloned()
            .collect();
        let resp = json!({
            "ok": true,
            "updated": non_af.len(),
            "skippedAfIds": af_ids
        });
        let _ = write_http_response(&mut stream, 200, &resp).await;
        return;
    }

    if method == "POST" && path == "/api/sessions" {
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state
            .lock()
            .await
            .start_session_requests
            .push(parsed_body.clone());
        if let Some(body) = start_rejection(&parsed_body) {
            let _ = write_http_response(&mut stream, 409, &body).await;
            return;
        }
        if parsed_body.get("purpose").and_then(Value::as_str) == Some("conflict-trigger") {
            let _ = write_http_response(
                &mut stream,
                409,
                &json!({
                    "status": "conflict",
                    "conflictId": "conf-42",
                    "existing": [{
                        "kind": "session",
                        "id": "sess-1",
                        "sessionId": "sess-1",
                        "projectId": "proj-1",
                        "purpose": "Already running",
                        "workKey": "issue:139",
                        "status": "running",
                        "startedAt": "2026-11-26T09:00:00.000Z"
                    }]
                }),
            )
            .await;
            return;
        }
        let _ = write_http_response(
            &mut stream,
            200,
            &json!({
                "status": "started",
                "sessionId": "sess-new-1"
            }),
        )
        .await;
        return;
    }

    if method == "POST" && path.starts_with("/api/sessions/") && path.ends_with("/stop") {
        let session_id = path
            .trim_start_matches("/api/sessions/")
            .trim_end_matches("/stop")
            .to_string();
        state.lock().await.stop_requests.push(session_id.clone());
        let _ = write_http_response(
            &mut stream,
            200,
            &json!({
                "id": session_id,
                "status": "stopped",
                "cwd": "/repo",
                "provider": "fake"
            }),
        )
        .await;
        return;
    }

    if method == "POST" && path.starts_with("/api/sessions/") && path.ends_with("/archive") {
        let session_id = path
            .trim_start_matches("/api/sessions/")
            .trim_end_matches("/archive")
            .to_string();
        let parsed_body: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
        let force = parsed_body
            .get("force")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        state
            .lock()
            .await
            .archive_requests
            .push((session_id.clone(), parsed_body));
        let worktree = if force {
            json!({
                "status": "removed",
                "message": null
            })
        } else {
            json!({
                "status": "kept_changes",
                "message": "Dirty worktree preserved",
                "unpushed": { "ahead": 1 }
            })
        };
        let _ = write_http_response(
            &mut stream,
            200,
            &json!({
                "session": {
                    "id": session_id,
                    "projectId": "proj-1",
                    "role": "agent",
                    "title": "Archived Run",
                    "provider": "fake",
                    "status": "stopped",
                    "cwd": "/repo",
                    "archivedAt": "2026-11-26T09:15:00.000Z",
                    "createdAt": "2026-11-26T09:00:00.000Z",
                    "updatedAt": "2026-11-26T09:15:00.000Z"
                },
                "worktree": worktree
            }),
        )
        .await;
        return;
    }

    if method == "GET" && path.starts_with("/api/search/transcripts") {
        state.lock().await.search_requests.push(path.to_string());
        let _ = write_http_response(
            &mut stream,
            200,
            &json!({
                "query": "resync",
                "hits": [{
                    "sessionId": "sess-1",
                    "threadId": "thread-1",
                    "itemId": "item-42",
                    "anchorItemId": "item-40",
                    "kind": "tool_call",
                    "toolKind": "search",
                    "snippet": [
                        { "text": "handle ", "match": false },
                        { "text": "resync", "match": true }
                    ],
                    "ts": "2026-11-26T09:05:00.000Z"
                }],
                "nextCursor": "55"
            }),
        )
        .await;
        return;
    }

    let _ = write_http_response(&mut stream, 404, &json!({ "error": "not_found" })).await;
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    body: &Value,
) -> std::io::Result<()> {
    let payload = serde_json::to_vec(body).unwrap();
    let header = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&payload).await?;
    stream.flush().await
}

async fn handle_ws(stream: TcpStream, state: Arc<Mutex<MockServerState>>, notify: Arc<Notify>) {
    let mut captured_uri = String::new();
    let mut authorized = false;
    let expected_auth = format!("Bearer {TEST_TOKEN}");

    #[allow(clippy::result_large_err)]
    let ws_result = accept_hdr_async(stream, |req: &Request, resp: Response| {
        captured_uri = req.uri().to_string();
        authorized = req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            == Some(expected_auth.as_str());
        if !authorized {
            return Err(ErrorResponse::new(Some("unauthorized".to_string())));
        }
        Ok(resp)
    })
    .await;

    let Ok(ws) = ws_result else {
        return;
    };

    if captured_uri.starts_with("/ws/pty") {
        handle_pty_ws(ws, &captured_uri, state, notify).await;
    } else if captured_uri == "/ws" {
        handle_realtime_ws(ws, state, notify).await;
    }
}

async fn handle_realtime_ws(
    ws: tokio_tungstenite::WebSocketStream<TcpStream>,
    state: Arc<Mutex<MockServerState>>,
    notify: Arc<Notify>,
) {
    let (mut write, mut read) = ws.split();
    let conn_num = {
        let mut g = state.lock().await;
        g.ws_connection_count += 1;
        g.ws_connection_count
    };

    let head = state.lock().await.snapshot_seq;
    let hello = json!({
        "type": "hello",
        "protocolVersion": 1,
        "serverVersion": "0.7.7",
        "seq": head
    });
    let _ = write.send(Message::Text(hello.to_string().into())).await;

    while let Some(Ok(Message::Text(text))) = read.next().await {
        let Ok(msg) = serde_json::from_str::<Value>(text.as_str()) else {
            continue;
        };
        if msg.get("type").and_then(Value::as_str) != Some("subscribe") {
            continue;
        }
        let from_seq = msg.get("fromSeq").and_then(Value::as_u64).unwrap_or(0);
        let (drop_first, trigger_resync, emit_agent_item, emit_inbox) = {
            let mut g = state.lock().await;
            g.ws_subscribes.push(from_seq);
            let d = g.ws_drop_on_first_subscribe && conn_num == 1;
            let r = g.ws_trigger_resync_once && from_seq == 12;
            if r {
                g.ws_trigger_resync_once = false;
                g.snapshot_seq = 20;
            }
            (
                d,
                r,
                g.ws_emit_agent_item_on_seq10,
                g.ws_emit_inbox_on_seq10,
            )
        };
        notify.notify_waiters();

        if from_seq == 10 {
            if emit_inbox {
                let inbox_msg = json!({
                    "type": "inbox",
                    "items": [
                        {
                            "id": "inb-ws-1",
                            "kind": "message",
                            "status": "open",
                            "priority": "normal",
                            "notify": "automation",
                            "title": "Automation complete",
                            "createdAt": "2026-11-26T09:01:00.000Z",
                            "updatedAt": "2026-11-26T09:01:00.000Z"
                        },
                        {
                            "id": "af:run-1:hold",
                            "kind": "triage",
                            "status": "open",
                            "priority": "high",
                            "notify": "needs_you",
                            "title": "Run held",
                            "createdAt": "2026-11-26T09:01:00.000Z",
                            "updatedAt": "2026-11-26T09:01:00.000Z"
                        }
                    ]
                });
                let _ = write
                    .send(Message::Text(inbox_msg.to_string().into()))
                    .await;
            }
            let mut events = vec![
                json!({
                    "seq": 11,
                    "sessionId": "sess-1",
                    "type": "session.updated",
                    "payload": {
                        "session": {
                            "id": "sess-1",
                            "projectId": "proj-1",
                            "role": "agent",
                            "purpose": "Updated purpose",
                            "status": "idle",
                            "cwd": "/repo",
                            "provider": "claude",
                            "af_run": "run-1",
                            "createdAt": "2026-11-26T00:00:00.000Z",
                            "updatedAt": "2026-11-26T09:01:00.000Z"
                        }
                    },
                    "ts": "2026-11-26T09:01:00.000Z"
                }),
                json!({
                    "seq": 12,
                    "sessionId": null,
                    "type": "future.unknown_event",
                    "payload": { "x": 1 },
                    "ts": "2026-11-26T09:01:01.000Z"
                }),
            ];
            if emit_agent_item {
                events.push(json!({
                    "seq": 13,
                    "sessionId": "sess-live-agent",
                    "type": "agent.item.delta",
                    "payload": {
                        "type": "item.delta",
                        "threadId": "th-1",
                        "turnId": "turn-1",
                        "itemId": "item-1",
                        "delta": { "type": "text", "text": "hello" }
                    },
                    "ts": "2026-11-26T09:01:02.000Z"
                }));
            }
            let batch = json!({
                "type": "events",
                "events": events
            });
            let _ = write.send(Message::Text(batch.to_string().into())).await;

            if drop_first {
                tokio::time::sleep(Duration::from_millis(30)).await;
                let _ = write.close().await;
                return;
            }
        } else if from_seq == 12 {
            let batch = json!({
                "type": "events",
                "events": [{
                    "seq": 13,
                    "sessionId": "sess-2",
                    "type": "session.created",
                    "payload": {
                        "session": {
                            "id": "sess-2",
                            "projectId": "proj-1",
                            "role": "agent",
                            "purpose": "Created during disconnect",
                            "status": "running",
                            "cwd": "/repo",
                            "provider": "claude",
                            "createdAt": "2026-11-26T09:02:00.000Z",
                            "updatedAt": "2026-11-26T09:02:00.000Z"
                        }
                    },
                    "ts": "2026-11-26T09:02:00.000Z"
                }]
            });
            let _ = write.send(Message::Text(batch.to_string().into())).await;
            if trigger_resync {
                tokio::time::sleep(Duration::from_millis(30)).await;
                let resync = json!({
                    "type": "resync",
                    "reason": "gap",
                    "seq": 20
                });
                let _ = write.send(Message::Text(resync.to_string().into())).await;
            }
        }
    }
}

async fn handle_pty_ws(
    ws: tokio_tungstenite::WebSocketStream<TcpStream>,
    uri: &str,
    state: Arc<Mutex<MockServerState>>,
    notify: Arc<Notify>,
) {
    let (mut write, mut read) = ws.split();
    let parsed_url = url::Url::parse(&format!("http://127.0.0.1{uri}")).unwrap();
    let pty_id = parsed_url
        .query_pairs()
        .find(|(k, _)| k == "ptyId")
        .map(|(_, v)| v.into_owned());

    {
        let mut g = state.lock().await;
        g.pty_requests.push(uri.to_string());
        if pty_id.is_none() {
            g.pty_requests_without_id += 1;
        }
    }
    notify.notify_waiters();

    let Some(pty_id) = pty_id else {
        let opened =
            "\u{0000}{\"type\":\"opened\",\"ptyId\":\"pty-new-1\",\"pid\":5151,\"attached\":false}";
        let _ = write.send(Message::Text(opened.to_string().into())).await;
        let _ = write
            .send(Message::Text("NEW_PTY_LIVE_LINE\r\n".into()))
            .await;
        while let Some(msg) = read.next().await {
            match msg {
                Ok(Message::Text(text)) => {
                    if let Ok(val) = serde_json::from_str::<Value>(text.as_str()) {
                        state.lock().await.pty_received_commands.push(val);
                        notify.notify_waiters();
                    }
                }
                Ok(Message::Close(_)) | Err(_) => break,
                _ => {}
            }
        }
        state.lock().await.pty_close_count += 1;
        notify.notify_waiters();
        return;
    };

    if pty_id == "pty-missing" {
        let err = "\u{0000}{\"type\":\"error\",\"message\":\"Terminal pty-missing not found\"}";
        let _ = write.send(Message::Text(err.to_string().into())).await;
        let _ = write.close().await;
        return;
    }

    if pty_id == "pty-silent-new" {
        let bad = format!(
            "\u{0000}{{\"type\":\"opened\",\"ptyId\":\"{pty_id}\",\"pid\":9999,\"attached\":false}}"
        );
        let _ = write.send(Message::Text(bad.into())).await;
        return;
    }

    if pty_id == "pty-stall-opened" {
        while let Some(Ok(_)) = read.next().await {}
        return;
    }

    if pty_id == "pty-loop-mismatch" {
        let opened = format!(
            "\u{0000}{{\"type\":\"opened\",\"ptyId\":\"{pty_id}\",\"pid\":4242,\"attached\":true}}"
        );
        let _ = write.send(Message::Text(opened.into())).await;
        let hijacked = "\u{0000}{\"type\":\"opened\",\"ptyId\":\"pty-hijacked\",\"pid\":7777,\"attached\":false}";
        let _ = write.send(Message::Text(hijacked.into())).await;
        while let Some(Ok(_)) = read.next().await {}
        return;
    }

    if pty_id == "pty-split-utf8" {
        let opened = format!(
            "\u{0000}{{\"type\":\"opened\",\"ptyId\":\"{pty_id}\",\"pid\":4242,\"attached\":true}}"
        );
        let _ = write.send(Message::Text(opened.into())).await;
        let chunks: [&[u8]; 4] = [
            b"\xED\x95",
            b"\x9C\xEA\xB8",
            b"\x80 \xED\x85\x8C",
            b"\xEC\x8A\xA4\xED\x8A\xB8",
        ];
        for chunk in chunks {
            let _ = write.send(Message::Binary(chunk.to_vec().into())).await;
        }
        let _ = write.close().await;
        return;
    }

    let opened = format!(
        "\u{0000}{{\"type\":\"opened\",\"ptyId\":\"{pty_id}\",\"pid\":4242,\"attached\":true}}"
    );
    let _ = write.send(Message::Text(opened.into())).await;

    let scrollback = state.lock().await.pty_scrollback.clone();
    if !scrollback.is_empty() {
        let _ = write.send(Message::Text(scrollback.into())).await;
    }

    let _ = write.send(Message::Text("LIVE_MARKER_1\r\n".into())).await;

    while let Some(msg) = read.next().await {
        match msg {
            Ok(Message::Text(text)) => {
                if let Ok(val) = serde_json::from_str::<Value>(text.as_str()) {
                    let msg_type = val.get("type").and_then(Value::as_str);
                    let mut g = state.lock().await;
                    g.pty_received_commands.push(val.clone());
                    if msg_type == Some("kill") {
                        g.pty_kill_count += 1;
                        drop(g);
                        let exited = format!(
                            "\u{0000}{{\"type\":\"exited\",\"ptyId\":\"{pty_id}\",\"exitCode\":0}}"
                        );
                        let _ = write.send(Message::Text(exited.into())).await;
                        notify.notify_waiters();
                    } else {
                        notify.notify_waiters();
                    }
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
    }

    state.lock().await.pty_close_count += 1;
    notify.notify_waiters();
}

#[tokio::test]
async fn realtime_catchup_reconnect_and_resync_without_drops_or_dupes() {
    let state = Arc::new(Mutex::new(MockServerState {
        ws_drop_on_first_subscribe: true,
        ws_trigger_resync_once: true,
        ..Default::default()
    }));
    let (url, notify) = spawn_mock_server(state.clone()).await;

    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();
    let realtime = RealtimeClient::with_options(
        client,
        RealtimeOptions {
            initial_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(50),
            agent_events: None,
            ..RealtimeOptions::default()
        },
    );

    let handle = realtime.start().await.unwrap();
    let state_rx = handle.state();
    let mut notices = handle.subscribe_notices();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        {
            let guard = state_rx.borrow();
            if guard.resync_count >= 1
                && guard.last_seq == 20
                && guard.connection == ConnectionState::Open
            {
                break;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for reconnect + resync; current state: {:?}",
            *state_rx.borrow()
        );
        tokio::select! {
            _ = notify.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }

    let server_snapshot = state.lock().await;
    assert_eq!(server_snapshot.ws_subscribes, vec![10, 12, 20]);
    assert_eq!(server_snapshot.snapshot_calls, 2);
    drop(server_snapshot);

    let mut saw_resync_notice = false;
    while let Ok(notice) = notices.try_recv() {
        if matches!(
            notice,
            RealtimeNotice::Resynced {
                reason: ResyncReason::Gap,
                seq: 20
            }
        ) {
            saw_resync_notice = true;
        }
    }
    assert!(saw_resync_notice);

    let current = state_rx.borrow();
    let snap = current.snapshot.as_ref().unwrap();
    assert_eq!(snap.seq, 20);
    assert_eq!(snap.af.as_ref().unwrap().runs.len(), 1);
    assert_eq!(snap.af.as_ref().unwrap().cards.len(), 1);
    assert_eq!(snap.sessions[0].status, SessionStatus::Running);
    drop(current);

    handle.shutdown().await;
}

#[tokio::test]
async fn pty_attach_reattach_no_kill_on_drop_and_no_silent_respawn() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, notify) = spawn_mock_server(state.clone()).await;

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp_dir = std::env::temp_dir().join(format!("desk-pty-reattach-{unique}"));
    let binding_file = temp_dir.join("pty-bindings.json");

    let cfg = DeskConfig::new(&url, TEST_TOKEN)
        .unwrap()
        .with_pty_bindings_path(&binding_file)
        .unwrap();
    let client = DeskClient::new(cfg.clone()).unwrap();

    let err_missing = PtyClient::attach_existing(&client, "pty-missing", 120, 30)
        .await
        .unwrap_err();
    assert!(matches!(err_missing, DeskError::PtyAttachFailed { .. }));

    let err_spawned = PtyClient::attach_existing(&client, "pty-silent-new", 120, 30)
        .await
        .unwrap_err();
    assert!(matches!(err_spawned, DeskError::PtyAttachFailed { .. }));

    {
        let g = state.lock().await;
        assert_eq!(g.pty_requests_without_id, 0);
    }

    let (pty1, mut rx1) = PtyClient::attach_existing(&client, "pty-live-1", 120, 30)
        .await
        .unwrap();
    assert_eq!(pty1.info().pty_id, "pty-live-1");
    assert_eq!(pty1.info().pid, 4242);
    assert!(pty1.info().attached);

    let store1 = PtyBindingStore::new(cfg.pty_bindings_path().unwrap()).unwrap();
    store1
        .set(
            "slot-1",
            PtyBinding {
                pty_id: pty1.info().pty_id.clone(),
                session_id: Some("sess-1".to_string()),
                updated_at: None,
            },
        )
        .unwrap();

    let mut events1 = Vec::new();
    for _ in 0..4 {
        let ev = tokio::time::timeout(Duration::from_secs(2), rx1.recv())
            .await
            .unwrap()
            .unwrap();
        events1.push(ev);
    }
    assert!(matches!(
        &events1[0],
        PtyEvent::Opened { pty_id, pid: 4242, attached: true } if pty_id == "pty-live-1"
    ));
    assert_eq!(
        events1[1],
        PtyEvent::Output {
            data: "PRE_CLOSE_MARKER\r\n".to_string(),
            origin: OutputOrigin::Scrollback
        }
    );
    assert!(matches!(
        events1[2],
        PtyEvent::ScrollbackBoundary {
            scrollback_bytes: 18
        }
    ));
    assert_eq!(
        events1[3],
        PtyEvent::Output {
            data: "LIVE_MARKER_1\r\n".to_string(),
            origin: OutputOrigin::Live
        }
    );

    pty1.send_input("echo test\r").unwrap();
    pty1.resize(80, 24).unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while state.lock().await.pty_received_commands.len() < 2 {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::select! {
            _ = notify.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(10)) => {}
        }
    }

    pty1.detach().await;
    let close_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while state.lock().await.pty_close_count < 1 {
        assert!(tokio::time::Instant::now() < close_deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(state.lock().await.pty_kill_count, 0);

    state
        .lock()
        .await
        .pty_scrollback
        .push_str("POST_CLOSE_MARKER\r\n");

    let store2 = PtyBindingStore::new(&binding_file).unwrap();
    let binding = store2.get("slot-1").unwrap().unwrap();
    let (pty2, mut rx2) = PtyClient::attach_existing(&client, &binding.pty_id, 100, 40)
        .await
        .unwrap();
    assert_eq!(pty2.info().pty_id, "pty-live-1");
    assert_eq!(pty2.info().pid, 4242);

    let _opened2 = rx2.recv().await.unwrap();
    let replay2 = rx2.recv().await.unwrap();
    assert_eq!(
        replay2,
        PtyEvent::Output {
            data: "PRE_CLOSE_MARKER\r\nPOST_CLOSE_MARKER\r\n".to_string(),
            origin: OutputOrigin::Scrollback,
        }
    );

    pty2.kill().unwrap();
    let mut saw_exited = false;
    for _ in 0..5 {
        if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), rx2.recv()).await
            && matches!(ev, PtyEvent::Exited { pty_id, exit_code: Some(0) } if pty_id == "pty-live-1")
        {
            saw_exited = true;
            break;
        }
    }
    assert!(saw_exited);
    assert_eq!(state.lock().await.pty_kill_count, 1);
    assert_eq!(state.lock().await.pty_requests_without_id, 0);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn diff_client_posts_scope_and_parses_result() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, _) = spawn_mock_server(state.clone()).await;

    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let diff = client
        .post_session_diff("sess-1", &DiffScope::Uncommitted)
        .await
        .unwrap();
    assert_eq!(diff.scope, DiffScope::Uncommitted);
    assert_eq!(diff.files.len(), 1);
    assert_eq!(diff.files[0].path, "src/main.rs");
    assert_eq!(diff.turns.len(), 1);

    let parsed = desk_protocol::parse_diff_file(&diff.files[0]);
    assert_eq!(parsed.hunks.len(), 1);
    assert_eq!(parsed.hunks[0].lines.len(), 4);

    let reqs = &state.lock().await.diff_requests;
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].0, "sess-1");
    assert_eq!(reqs[0].1, json!({ "kind": "uncommitted" }));
}

#[tokio::test]
async fn realtime_client_handles_server_restarted_epoch_reset() {
    let state = Arc::new(Mutex::new(MockServerState {
        snapshot_seq: 50,
        ..Default::default()
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://127.0.0.1:{}", addr.port());
    let ws_round = Arc::new(AtomicUsize::new(0));

    let st_bg = state.clone();
    let round_bg = ws_round.clone();
    tokio::spawn(async move {
        let (_tx, _rx) = mpsc::unbounded_channel::<()>();
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let st = st_bg.clone();
            let round = round_bg.clone();
            tokio::spawn(async move {
                let mut peek_buf = [0u8; 4096];
                let Ok(n) = stream.peek(&mut peek_buf).await else {
                    return;
                };
                if String::from_utf8_lossy(&peek_buf[..n])
                    .to_ascii_lowercase()
                    .contains("upgrade: websocket")
                {
                    let Ok(ws) = accept_async(stream).await else {
                        return;
                    };
                    let (mut write, mut read) = ws.split();
                    let cur_round = round.fetch_add(1, Ordering::SeqCst);
                    let _ = write
                        .send(Message::Text(
                            json!({
                                "type": "hello",
                                "protocolVersion": 1,
                                "serverVersion": "0.7.7",
                                "seq": if cur_round == 0 { 50 } else { 3 }
                            })
                            .to_string()
                            .into(),
                        ))
                        .await;
                    while let Some(Ok(Message::Text(txt))) = read.next().await {
                        let Ok(val) = serde_json::from_str::<Value>(txt.as_str()) else {
                            continue;
                        };
                        if val.get("type").and_then(Value::as_str) == Some("subscribe") {
                            let from_seq = val.get("fromSeq").and_then(Value::as_u64).unwrap_or(0);
                            st.lock().await.ws_subscribes.push(from_seq);
                            if from_seq == 50 {
                                st.lock().await.snapshot_seq = 3;
                                let _ = write
                                    .send(Message::Text(
                                        json!({
                                            "type": "resync",
                                            "reason": "server_restarted",
                                            "seq": 3
                                        })
                                        .to_string()
                                        .into(),
                                    ))
                                    .await;
                            }
                        }
                    }
                } else {
                    handle_http(stream, st).await;
                }
            });
        }
    });

    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();
    let realtime = RealtimeClient::new(client);
    let handle = realtime.start().await.unwrap();
    let state_rx = handle.state();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        if state_rx.borrow().last_seq == 3 && state_rx.borrow().resync_count == 1 {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    assert_eq!(state.lock().await.ws_subscribes, vec![50, 3]);
    handle.shutdown().await;
}

#[tokio::test]
async fn unauthorized_requests_fail_explicitly() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, _) = spawn_mock_server(state).await;

    let wrong_cfg = DeskConfig::new(&url, "wrong-token").unwrap();
    let client = DeskClient::new(wrong_cfg).unwrap();

    let http_err = client.get_snapshot().await.unwrap_err();
    assert!(matches!(
        http_err,
        DeskError::HttpStatus { status: 401, .. }
    ));

    let pty_err = PtyClient::attach_existing(&client, "pty-1", 80, 24)
        .await
        .unwrap_err();
    assert!(matches!(pty_err, DeskError::PtyAttachFailed { .. }));
}

#[cfg(unix)]
fn format_utc_iso_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}.000Z")
}

#[cfg(unix)]
struct ChildKillGuard(Option<std::process::Child>);

#[cfg(unix)]
impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[tokio::test]
async fn discovery_validates_live_server_and_rejects_stale_or_missing() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, _) = spawn_mock_server(state.clone()).await;
    let parsed = url::Url::parse(&url).unwrap();
    let live_port = parsed.port().unwrap();

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir().join(format!("desk-discovery-{unique}"));
    std::fs::create_dir_all(&home).unwrap();

    #[cfg(unix)]
    let (_fake_cli_guard, live_pid, started_at) = {
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};

        let script = home.join("cli.js");
        std::fs::write(&script, "#!/bin/sh\nread _unused\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let child = Command::new(&script)
            .args([
                "--no-open",
                "--home",
                &home.to_string_lossy(),
                "--port",
                &live_port.to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        (ChildKillGuard(Some(child)), pid, format_utc_iso_now())
    };
    #[cfg(not(unix))]
    let (live_pid, started_at) = (std::process::id(), "2026-11-26T09:00:00.000Z".to_string());

    let missing_err = discover_local_desk(Some(&home)).await.unwrap_err();
    assert!(matches!(missing_err, DeskError::Transport(_)));

    std::fs::write(
        home.join("server.json"),
        json!({
            "pid": live_pid,
            "port": live_port,
            "version": "0.7.7",
            "startedAt": started_at
        })
        .to_string(),
    )
    .unwrap();

    let no_token_err = discover_local_desk(Some(&home)).await.unwrap_err();
    assert!(matches!(no_token_err, DeskError::Io(_)));

    std::fs::write(home.join("install-token"), format!("{TEST_TOKEN}\n")).unwrap();
    let discovered = discover_local_desk(Some(&home)).await.unwrap();
    assert_eq!(discovered.server_pid, live_pid);
    assert_eq!(discovered.server_version, "0.7.7-test");
    assert_eq!(
        discovered.default_state_file,
        home.join("gpui-pty-bindings.json")
    );
    assert!(!format!("{discovered:?}").contains(TEST_TOKEN));

    let client = DeskClient::new(discovered.config).unwrap();
    let snap = client.get_snapshot().await.unwrap();
    assert_eq!(snap.seq, 10);

    let health_calls_before_pid_reject = state.lock().await.health_auth_headers.len();
    assert!(
        state
            .lock()
            .await
            .health_auth_headers
            .iter()
            .all(Option::is_none),
        "GET /api/health must not send Authorization header"
    );

    #[cfg(unix)]
    {
        std::fs::write(
            home.join("server.json"),
            json!({
                "pid": std::process::id(),
                "port": live_port,
                "version": "0.7.7",
                "startedAt": started_at
            })
            .to_string(),
        )
        .unwrap();
        let unrelated_err = discover_local_desk(Some(&home)).await.unwrap_err();
        assert!(matches!(unrelated_err, DeskError::Transport(_)));
        assert_eq!(
            state.lock().await.health_auth_headers.len(),
            health_calls_before_pid_reject
        );

        std::fs::write(
            home.join("server.json"),
            json!({
                "pid": live_pid,
                "port": live_port,
                "version": "0.7.7",
                "startedAt": "2020-01-01T00:00:00.000Z"
            })
            .to_string(),
        )
        .unwrap();
        let reused_err = discover_local_desk(Some(&home)).await.unwrap_err();
        assert!(matches!(reused_err, DeskError::Transport(_)));
        assert_eq!(
            state.lock().await.health_auth_headers.len(),
            health_calls_before_pid_reject
        );

        std::fs::create_dir_all(home.join("desktop")).unwrap();
        std::fs::write(
            home.join("desktop/backend.json"),
            json!({
                "pid": live_pid,
                "start_time": "Thu Jan  1 00:00:00 1970",
                "port": live_port,
                "home": home,
                "entry": home.join("cli.js"),
                "recorded_at": started_at
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            home.join("server.json"),
            json!({
                "pid": live_pid,
                "port": live_port,
                "version": "0.7.7",
                "startedAt": started_at
            })
            .to_string(),
        )
        .unwrap();
        let backend_mismatch_err = discover_local_desk(Some(&home)).await.unwrap_err();
        assert!(matches!(backend_mismatch_err, DeskError::Transport(_)));
        assert_eq!(
            state.lock().await.health_auth_headers.len(),
            health_calls_before_pid_reject
        );
        let _ = std::fs::remove_dir_all(home.join("desktop"));
    }

    std::fs::write(
        home.join("server.json"),
        json!({
            "pid": 999_999_999u32,
            "port": live_port,
            "version": "0.7.7",
            "startedAt": started_at
        })
        .to_string(),
    )
    .unwrap();
    let dead_pid_err = discover_local_desk(Some(&home)).await.unwrap_err();
    assert!(matches!(dead_pid_err, DeskError::Transport(_)));
    assert_eq!(
        state.lock().await.health_auth_headers.len(),
        health_calls_before_pid_reject
    );

    #[cfg(unix)]
    {
        let uid_out = std::process::Command::new("id").arg("-u").output().unwrap();
        let uid: u32 = String::from_utf8_lossy(&uid_out.stdout)
            .trim()
            .parse()
            .unwrap();
        if uid != 0 {
            std::fs::write(
                home.join("server.json"),
                json!({
                    "pid": 1u32,
                    "port": live_port,
                    "version": "0.7.7",
                    "startedAt": started_at
                })
                .to_string(),
            )
            .unwrap();
            let foreign_pid_err = discover_local_desk(Some(&home)).await.unwrap_err();
            assert!(matches!(foreign_pid_err, DeskError::Transport(_)));
            assert_eq!(
                state.lock().await.health_auth_headers.len(),
                health_calls_before_pid_reject
            );
        }
    }

    let stale_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stale_port = stale_listener.local_addr().unwrap().port();
    drop(stale_listener);
    std::fs::write(
        home.join("server.json"),
        json!({
            "pid": live_pid,
            "port": stale_port,
            "version": "0.7.7",
            "startedAt": started_at
        })
        .to_string(),
    )
    .unwrap();
    let stale_err = discover_local_desk(Some(&home)).await.unwrap_err();
    assert!(matches!(stale_err, DeskError::Transport(_)));
    assert!(!stale_err.to_string().contains(TEST_TOKEN));

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn transcript_snapshot_send_interrupt_and_ws_notice_work() {
    let state = Arc::new(Mutex::new(MockServerState {
        ws_emit_agent_item_on_seq10: true,
        ..Default::default()
    }));
    let (url, _) = spawn_mock_server(state.clone()).await;
    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let snap = client
        .get_session_snapshot("sess-1", Some(25))
        .await
        .unwrap();
    assert_eq!(snap.items.len(), 2);
    assert!(matches!(
        &snap.items[0].item,
        Item::UserMessage(u) if u.input.text == "Inspect repo"
    ));

    let sent = client
        .send_session_message("sess-1", "Run tests", WhenBusy::Queue)
        .await
        .unwrap();
    assert_eq!(sent.status, SendMessageStatus::Sent);

    client.interrupt_session("sess-1").await.unwrap();

    let realtime = RealtimeClient::new(client);
    let handle = realtime.start().await.unwrap();
    let mut notices = handle.subscribe_notices();
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        if let Ok(RealtimeNotice::SessionTranscriptChanged { session_id }) =
            tokio::time::timeout(Duration::from_millis(50), notices.recv())
                .await
                .unwrap_or(Err(tokio::sync::broadcast::error::RecvError::Closed))
        {
            seen.push(session_id);
            if seen.iter().any(|s| s == "sess-1") && seen.iter().any(|s| s == "sess-live-agent") {
                break;
            }
        }
    }
    assert!(seen.iter().any(|s| s == "sess-1"));
    assert!(seen.iter().any(|s| s == "sess-live-agent"));
    handle.shutdown().await;

    let g = state.lock().await;
    assert_eq!(
        g.session_snapshot_requests,
        vec!["/api/sessions/sess-1/snapshot?turns=25"]
    );
    assert_eq!(g.session_interrupts, vec!["sess-1"]);
    assert_eq!(g.session_message_requests.len(), 1);
    assert_eq!(
        g.session_message_requests[0].1,
        json!({
            "input": { "text": "Run tests", "attachments": [] },
            "whenBusy": "queue"
        })
    );
}

#[tokio::test]
async fn pty_open_new_starts_live_without_affecting_strict_attach() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, notify) = spawn_mock_server(state.clone()).await;
    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let (pty, mut rx) = PtyClient::open_new(&client, Some("sess-1"), 100, 30)
        .await
        .unwrap();
    assert_eq!(pty.info().pty_id, "pty-new-1");
    assert_eq!(pty.info().pid, 5151);
    assert!(!pty.info().attached);

    let opened = rx.recv().await.unwrap();
    assert!(matches!(
        opened,
        PtyEvent::Opened {
            pty_id,
            pid: 5151,
            attached: false
        } if pty_id == "pty-new-1"
    ));
    let output = rx.recv().await.unwrap();
    assert_eq!(
        output,
        PtyEvent::Output {
            data: "NEW_PTY_LIVE_LINE\r\n".to_string(),
            origin: OutputOrigin::Live
        }
    );

    pty.send_input("pwd\r").unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while state.lock().await.pty_received_commands.is_empty() {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::select! {
            _ = notify.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(10)) => {}
        }
    }
    pty.detach().await;

    let g = state.lock().await;
    assert_eq!(g.pty_requests_without_id, 1);
    assert!(g.pty_requests[0].contains("sessionId=sess-1"));
    assert_eq!(g.pty_kill_count, 0);
}

#[tokio::test]
async fn inbox_ws_updates_and_rest_actions_preserve_server_errors() {
    let state = Arc::new(Mutex::new(MockServerState {
        ws_emit_inbox_on_seq10: true,
        ..Default::default()
    }));
    let (url, _) = spawn_mock_server(state.clone()).await;
    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let listed = client.list_inbox().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, InboxItemKind::Approval);

    client
        .respond_session_request(
            "sess-1",
            "req-1",
            RuntimeResponse::Approval {
                decision: ApprovalDecision::AllowOnce,
                message: Some("approved from gpui".to_string()),
                decided_by: None,
            },
        )
        .await
        .unwrap();

    let resolved = client
        .resolve_inbox_item("inb-1", json!({ "status": "resolved", "note": "ok" }))
        .await
        .unwrap();
    assert_eq!(resolved.status, InboxItemStatus::Resolved);

    let af_err = client
        .resolve_inbox_item("af:run-1:hold", json!({ "status": "resolved" }))
        .await
        .unwrap_err();
    assert!(af_err.is_af_inbox_read_only());
    match af_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 409);
            assert!(message.contains(AF_INBOX_READ_ONLY_CODE));
        }
        other => panic!("expected HttpStatus 409, got {other:?}"),
    }

    let dismissed = client
        .dismiss_inbox_items(
            vec!["inb-ws-1".to_string(), "af:run-1:hold".to_string()],
            Some("bulk".to_string()),
        )
        .await
        .unwrap();
    assert_eq!(dismissed.updated, 1);
    assert!(dismissed.ids.is_empty());
    assert_eq!(
        dismissed.skipped_af_ids,
        Some(vec!["af:run-1:hold".to_string()])
    );

    let realtime = RealtimeClient::new(client);
    let handle = realtime.start().await.unwrap();
    let state_rx = handle.state();
    let mut notices = handle.subscribe_notices();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut saw_inbox_notice = false;
    while tokio::time::Instant::now() < deadline {
        if state_rx.borrow().inbox.len() == 2 {
            break;
        }
        if let Ok(RealtimeNotice::InboxUpdated { open_count: 2 }) =
            tokio::time::timeout(Duration::from_millis(30), notices.recv())
                .await
                .unwrap_or(Err(tokio::sync::broadcast::error::RecvError::Closed))
        {
            saw_inbox_notice = true;
        }
    }
    assert_eq!(state_rx.borrow().inbox.len(), 2);
    assert_eq!(state_rx.borrow().inbox[0].id, "inb-ws-1");
    assert!(state_rx.borrow().inbox[1].is_af_managed());
    let _ = saw_inbox_notice;
    handle.shutdown().await;

    let g = state.lock().await;
    assert_eq!(g.respond_requests.len(), 1);
    assert_eq!(g.resolve_requests.len(), 2);
    assert_eq!(g.dismiss_requests.len(), 1);
}

fn start_rejection(request: &Value) -> Option<Value> {
    match request.get("purpose")?.as_str()? {
        "invalid-conflict" => Some(json!({"status": "conflict", "existing": false})),
        "unexpected-start" => Some(json!({"status": "started", "sessionId": "invalid"})),
        "hold" => Some(json!({"status": "conflict", "error": {"code": "host_boot_hold"}})),
        _ => None,
    }
}

#[tokio::test]
async fn start_session_keeps_non_conflict_409_responses_as_http_errors() {
    let (url, _) = spawn_mock_server(Arc::new(Mutex::new(MockServerState::default()))).await;
    let client = DeskClient::new(DeskConfig::new(&url, TEST_TOKEN).unwrap()).unwrap();
    for purpose in ["invalid-conflict", "unexpected-start", "hold"] {
        let error = client
            .start_session(&StartSessionRequest {
                purpose: Some(purpose.into()),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(error.is_host_boot_hold(), purpose == "hold");
        let DeskError::HttpStatus { status, message } = error else {
            panic!("expected HTTP failure for {purpose}");
        };
        assert_eq!(status, 409);
        let body = serde_json::from_str::<Value>(&message).unwrap();
        assert_eq!(Some(body), start_rejection(&json!({"purpose": purpose})));
    }
}

#[tokio::test]
async fn start_session_handles_200_409_conflict_and_stop_session() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, _) = spawn_mock_server(state.clone()).await;
    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let started = client
        .start_session(&StartSessionRequest {
            project_id: Some("proj-1".to_string()),
            provider: Some("fake".to_string()),
            model: None,
            effort: None,
            service_tier: None,
            account_id: None,
            autonomy: None,
            purpose: Some("Add P3 modal".to_string()),
            title: Some("P3 Modal".to_string()),
            text: Some("Build it".to_string()),
            attachments: Vec::new(),
            create_worktree: Some(true),
            work_key: None,
            issue: None,
            pinned_skills: Vec::new(),
        })
        .await
        .unwrap();
    assert!(matches!(
        started,
        StartSessionOutcome::Started { session_id, .. } if session_id == "sess-new-1"
    ));

    let conflict = client
        .start_session(&StartSessionRequest {
            project_id: Some("proj-1".to_string()),
            provider: Some("auto".to_string()),
            model: None,
            effort: None,
            service_tier: None,
            account_id: None,
            autonomy: None,
            purpose: Some("conflict-trigger".to_string()),
            title: None,
            text: None,
            attachments: Vec::new(),
            create_worktree: Some(false),
            work_key: None,
            issue: None,
            pinned_skills: Vec::new(),
        })
        .await
        .unwrap();
    assert!(matches!(
        conflict,
        StartSessionOutcome::Conflict {
            conflict_id: Some(cid),
            existing
        } if cid == "conf-42" && existing.len() == 1
    ));

    client.stop_session("sess-new-1").await.unwrap();

    let g = state.lock().await;
    assert_eq!(g.start_session_requests.len(), 2);
    assert_eq!(g.stop_requests, vec!["sess-new-1".to_string()]);
}

#[tokio::test]
async fn search_transcripts_and_archive_session_roundtrip() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, _) = spawn_mock_server(state.clone()).await;
    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let empty_err = client
        .search_transcripts(&TranscriptSearchQuery::new("   "))
        .await
        .unwrap_err();
    assert!(matches!(empty_err, DeskError::InvalidConfig(_)));

    let results = client
        .search_transcripts(&TranscriptSearchQuery {
            q: "  resync  ".to_string(),
            project_id: Some("proj-1".to_string()),
            role: Some(TranscriptSearchRole::Agent),
            include_archived: Some(false),
            cursor: Some("10".to_string()),
            limit: Some(5),
        })
        .await
        .unwrap();
    assert_eq!(results.query, "resync");
    assert_eq!(results.hits.len(), 1);
    assert_eq!(results.hits[0].tool_kind, Some(ToolKind::Search));
    assert!(results.hits[0].snippet[1].is_match);
    assert_eq!(results.next_cursor.as_deref(), Some("55"));

    let kept = client.archive_session("sess-1", false).await.unwrap();
    assert_eq!(kept.worktree.status, WorktreeCleanupStatus::KeptChanges);
    assert_eq!(
        kept.session.archived_at.as_deref(),
        Some("2026-11-26T09:15:00.000Z")
    );

    let forced = client.archive_session("sess-1", true).await.unwrap();
    assert_eq!(forced.worktree.status, WorktreeCleanupStatus::Removed);

    let g = state.lock().await;
    assert_eq!(
        g.search_requests,
        vec![
            "/api/search/transcripts?q=resync&projectId=proj-1&role=agent&includeArchived=false&cursor=10&limit=5"
                .to_string()
        ]
    );
    assert_eq!(
        g.archive_requests,
        vec![
            ("sess-1".to_string(), json!({ "force": false })),
            ("sess-1".to_string(), json!({ "force": true })),
        ]
    );
}

#[tokio::test]
async fn pty_kill_then_drop_is_not_preempted_and_timeout_strict_attach_and_utf8_work() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (url, notify) = spawn_mock_server(state.clone()).await;
    let cfg = DeskConfig::new(&url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let (pty, _rx) = PtyClient::attach_existing(&client, "pty-kill-drop", 80, 24)
        .await
        .unwrap();
    pty.kill().unwrap();
    drop(pty);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if state.lock().await.pty_close_count >= 1 {
            break;
        }
        let _ = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
    }
    assert_eq!(state.lock().await.pty_kill_count, 1);
    assert_eq!(state.lock().await.pty_close_count, 1);

    let timeout_err = PtyClient::attach_existing_with_timeout(
        &client,
        "pty-stall-opened",
        80,
        24,
        Duration::from_millis(120),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        timeout_err,
        DeskError::PtyAttachFailed { ref pty_id, .. } if pty_id == "pty-stall-opened"
    ));

    let (_pty_mismatch, mut mismatch_rx) =
        PtyClient::attach_existing(&client, "pty-loop-mismatch", 80, 24)
            .await
            .unwrap();
    let mut saw_error = false;
    let mut saw_closed = false;
    while let Some(ev) = tokio::time::timeout(Duration::from_secs(2), mismatch_rx.recv())
        .await
        .unwrap()
    {
        match ev {
            PtyEvent::Error { message } if message.contains("unexpected opened") => {
                saw_error = true;
            }
            PtyEvent::Closed => {
                saw_closed = true;
                break;
            }
            _ => {}
        }
    }
    assert!(saw_error && saw_closed);

    let (_pty_utf8, mut utf8_rx) = PtyClient::attach_existing(&client, "pty-split-utf8", 80, 24)
        .await
        .unwrap();
    let mut combined = String::new();
    while let Some(ev) = tokio::time::timeout(Duration::from_secs(2), utf8_rx.recv())
        .await
        .unwrap()
    {
        match ev {
            PtyEvent::Output { data, .. } => combined.push_str(&data),
            PtyEvent::Closed => break,
            _ => {}
        }
    }
    assert_eq!(combined, "한글 테스트");
    assert!(!combined.contains('\u{FFFD}'));
}

#[tokio::test]
async fn probe_health_times_out_fast_on_stalled_loopback_socket() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accept_task = tokio::spawn(async move {
        let (_socket, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(6)).await;
    });

    let started = std::time::Instant::now();
    let url = format!("http://127.0.0.1:{}", addr.port());
    let err = DeskClient::probe_health(&url).await.unwrap_err();
    let elapsed = started.elapsed();

    accept_task.abort();
    assert!(
        matches!(err, DeskError::Transport(_)),
        "unexpected err: {err:?}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "probe_health took too long on hung socket: {elapsed:?}"
    );
}

#[tokio::test]
async fn attach_retry_posts_project_and_card_and_parses_cleared() {
    let state = Arc::new(Mutex::new(MockServerState::default()));
    let (base_url, _notify) = spawn_mock_server(state.clone()).await;
    let config = DeskConfig::new(&base_url, TEST_TOKEN).unwrap();
    let client = DeskClient::new(config).unwrap();

    let resp = client
        .retry_af_attach(&AfAttachRetryRequest {
            project: "proj-1".to_string(),
            card: "card:42".to_string(),
        })
        .await
        .unwrap();
    assert!(resp.ok);
    assert_eq!(resp.cleared, vec![AfAttachRetryCleared::Stalled]);

    let empty_resp = client
        .retry_af_attach(&AfAttachRetryRequest {
            project: "proj-1".to_string(),
            card: "card:empty".to_string(),
        })
        .await
        .unwrap();
    assert!(empty_resp.ok);
    assert!(empty_resp.cleared.is_empty());

    let hold_err = client
        .retry_af_attach(&AfAttachRetryRequest {
            project: "boot-hold".to_string(),
            card: "card:42".to_string(),
        })
        .await
        .unwrap_err();
    assert!(hold_err.is_host_boot_hold());

    let loop_err = client
        .retry_af_attach(&AfAttachRetryRequest {
            project: "stopped-loop".to_string(),
            card: "card:42".to_string(),
        })
        .await
        .unwrap_err();
    assert!(loop_err.is_attach_loop_not_running());

    let empty_err = client
        .retry_af_attach(&AfAttachRetryRequest {
            project: " ".to_string(),
            card: "card:42".to_string(),
        })
        .await
        .unwrap_err();
    assert!(matches!(empty_err, DeskError::InvalidConfig(_)));

    let recorded = state.lock().await.attach_retry_requests.clone();
    assert_eq!(recorded.len(), 4);
    assert_eq!(
        recorded[0],
        json!({ "project": "proj-1", "card": "card:42" })
    );
    assert_eq!(
        recorded[1],
        json!({ "project": "proj-1", "card": "card:empty" })
    );
}

#[tokio::test]
async fn agent_config_get_diff_endpoint_roundtrips_ok_payload_g69() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let n = socket.read(&mut buf).await.expect("read");
        let req = String::from_utf8_lossy(&buf[..n]);
        assert!(req.starts_with("GET /api/agent-config/diff HTTP/1.1"));
        let body = serde_json::to_string(&json!({
            "ok": true,
            "diff": "--- a/CLAUDE.md\n+++ b/CLAUDE.md\n+sync line\n",
            "changed": true,
            "items": [{ "target": "claude", "changed": true }]
        }))
        .expect("json");
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.expect("write");
    });

    let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").expect("cfg");
    let client = DeskClient::new(cfg).expect("client");
    let diff = client
        .get_agent_config_diff(None)
        .await
        .expect("get_agent_config_diff must succeed");
    assert!(diff.ok);
    assert!(diff.changed);
    assert!(diff.diff.contains("+sync line"));
    server.await.expect("server join");
}

#[tokio::test]
async fn slash_commands_side_chat_and_compact_endpoints_roundtrip_g54() {
    use desk_protocol::{SlashCommandKind, StartSideChatRequest};

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for _ in 0..7 {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 4096];
            let n = socket.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first_line = req.lines().next().unwrap_or("").to_string();
            requests.push(first_line.clone());

            let (status, body) = if first_line.starts_with("GET /api/commands") {
                (
                    "200 OK",
                    serde_json::to_string(&json!([
                        { "name": "code-review", "description": "Review", "kind": "skill", "argumentHint": "[ref]" }
                    ]))
                    .expect("json"),
                )
            } else if first_line.starts_with("GET /api/projects/p-1/commands") {
                (
                    "200 OK",
                    serde_json::to_string(&json!([
                        { "name": "deploy-check", "description": "Check", "kind": "command" }
                    ]))
                    .expect("json"),
                )
            } else if first_line.starts_with("GET /api/sessions/s-1/commands") {
                (
                    "200 OK",
                    serde_json::to_string(&json!([
                        { "name": "triage", "description": "Triage", "kind": "skill" }
                    ]))
                    .expect("json"),
                )
            } else if first_line.starts_with("POST /api/sessions/s-1/side-chat") {
                (
                    "201 Created",
                    serde_json::to_string(&json!({
                        "sessionId": "s-side-1",
                        "seq": 42,
                        "session": {
                            "id": "s-side-1",
                            "projectId": null,
                            "parentSessionId": "s-1",
                            "forkedFrom": { "sessionId": "s-1", "kind": "side_chat" },
                            "workItemId": null,
                            "roomId": null,
                            "role": "coding",
                            "provider": "claude",
                            "model": null,
                            "effort": null,
                            "accountId": null,
                            "cwd": "/tmp/ws",
                            "branch": null,
                            "worktreePath": null,
                            "status": "running",
                            "autonomy": "read_only",
                            "createdAt": "2026-12-07T00:00:00Z",
                            "updatedAt": "2026-12-07T00:00:00Z",
                            "archived": false
                        }
                    }))
                    .expect("json"),
                )
            } else if first_line.starts_with("POST /api/sessions/s-1/compact") {
                (
                    "200 OK",
                    serde_json::to_string(&json!({ "ok": true })).expect("json"),
                )
            } else {
                ("404 Not Found", "{}".to_string())
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            socket.write_all(resp.as_bytes()).await.expect("write");
        }
        requests
    });

    let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").expect("cfg");
    let client = DeskClient::new(cfg).expect("client");

    let global_cmds = client
        .list_global_slash_commands(Some("claude"))
        .await
        .expect("global commands");
    assert_eq!(global_cmds.len(), 1);
    assert_eq!(global_cmds[0].name, "code-review");
    assert_eq!(global_cmds[0].kind, SlashCommandKind::Skill);

    let proj_cmds = client
        .list_project_slash_commands("p-1", Some("codex"))
        .await
        .expect("project commands");
    assert_eq!(proj_cmds[0].name, "deploy-check");
    assert_eq!(proj_cmds[0].kind, SlashCommandKind::Command);

    let sess_cmds = client
        .list_session_slash_commands("s-1", None)
        .await
        .expect("session commands");
    assert_eq!(sess_cmds[0].name, "triage");

    let sess_override = client
        .list_session_slash_commands("s-1", Some("codex"))
        .await
        .expect("session commands with provider override");
    assert_eq!(sess_override[0].name, "triage");

    let proj_encoded = client
        .list_project_slash_commands("p-1", Some("custom provider/v1"))
        .await
        .expect("project commands encoded");
    assert_eq!(proj_encoded[0].name, "deploy-check");

    let side = client
        .start_side_chat(
            "s-1",
            &StartSideChatRequest {
                question: Some("why?".to_string()),
                turn_id: None,
            },
        )
        .await
        .expect("side chat");
    assert_eq!(side.session_id, "s-side-1");

    client.compact_session("s-1").await.expect("compact");

    let seen = server.await.expect("server join");
    assert!(seen[0].starts_with("GET /api/commands?provider=claude"));
    assert!(seen[1].starts_with("GET /api/projects/p-1/commands?provider=codex"));
    assert!(seen[2].starts_with("GET /api/sessions/s-1/commands "));
    assert!(seen[3].starts_with("GET /api/sessions/s-1/commands?provider=codex"));
    assert!(seen[4].starts_with("GET /api/projects/p-1/commands?provider=custom+provider%2Fv1"));
    assert!(seen[5].starts_with("POST /api/sessions/s-1/side-chat"));
    assert!(seen[6].starts_with("POST /api/sessions/s-1/compact"));
}

#[tokio::test]
async fn realtime_ws_hello_connection_id_binds_clears_on_disconnect_and_rebinds_on_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ws_round = Arc::new(AtomicUsize::new(0));
    let ws_round_srv = ws_round.clone();
    let drop_first = Arc::new(Notify::new());
    let drop_first_srv = drop_first.clone();

    let server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut peek_buf = [0u8; 2048];
            let Ok(n) = stream.peek(&mut peek_buf).await else {
                continue;
            };
            let head = String::from_utf8_lossy(&peek_buf[..n]).into_owned();
            if head.starts_with("GET /api/snapshot ") {
                let mut discard = vec![0u8; n];
                let _ = stream.read(&mut discard).await;
                let body = json!({
                    "seq": 10,
                    "runner": { "state": "connected" },
                    "projects": [],
                    "sessions": [],
                    "inbox": []
                })
                .to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
                continue;
            }
            if head.starts_with("GET /ws ") {
                let round = ws_round_srv.fetch_add(1, Ordering::SeqCst);
                let drop_notify = drop_first_srv.clone();
                tokio::spawn(async move {
                    let Ok(mut ws) = accept_async(stream).await else {
                        return;
                    };
                    let hello = match round {
                        0 => json!({
                            "type": "hello",
                            "protocolVersion": 1,
                            "serverVersion": "0.1.0",
                            "seq": 10,
                            "connectionId": "wsc_11111111111111111111111111111111"
                        }),
                        1 => json!({
                            "type": "hello",
                            "protocolVersion": 1,
                            "serverVersion": "0.1.0",
                            "seq": 10,
                            "connectionId": "wsc_22222222222222222222222222222222"
                        }),
                        _ => json!({
                            "type": "hello",
                            "protocolVersion": 1,
                            "serverVersion": "0.1.0",
                            "seq": 10
                        }),
                    };
                    let _ = ws.send(Message::Text(hello.to_string().into())).await;
                    let _ = ws.next().await;
                    if round == 0 {
                        drop_notify.notified().await;
                        let _ = ws.send(Message::Close(None)).await;
                        return;
                    }
                    while let Some(Ok(msg)) = ws.next().await {
                        if matches!(msg, Message::Close(_)) {
                            break;
                        }
                    }
                });
            }
        }
    });

    let cfg = DeskConfig::new(format!("http://{addr}"), TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();
    let options = RealtimeOptions {
        initial_backoff: Duration::from_millis(20),
        max_backoff: Duration::from_millis(50),
        agent_events: None,
        heartbeat_interval: Duration::from_secs(30),
    };
    let handle = RealtimeClient::with_options(client.clone(), options)
        .start()
        .await
        .unwrap();
    let mut notices = handle.subscribe_notices();

    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(notices.recv().await, Ok(RealtimeNotice::ConnectionBound)) {
                break;
            }
        }
    })
    .await
    .expect("initial ConnectionBound notice");
    assert_eq!(
        client.ws_connection_id().as_deref(),
        Some("wsc_11111111111111111111111111111111")
    );

    drop_first.notify_one();

    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(
                notices.recv().await,
                Ok(RealtimeNotice::ConnectionChanged(
                    ConnectionState::Disconnected
                ))
            ) {
                break;
            }
        }
    })
    .await
    .expect("disconnect notice");
    assert_eq!(client.ws_connection_id(), None);

    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(notices.recv().await, Ok(RealtimeNotice::ConnectionBound)) {
                break;
            }
        }
    })
    .await
    .expect("reconnect ConnectionBound notice");
    assert_eq!(
        client.ws_connection_id().as_deref(),
        Some("wsc_22222222222222222222222222222222")
    );

    handle.shutdown().await;
    assert_eq!(client.ws_connection_id(), None);

    let client_compat =
        DeskClient::new(DeskConfig::new(format!("http://{addr}"), TEST_TOKEN).unwrap()).unwrap();
    let handle_compat = RealtimeClient::with_options(client_compat.clone(), options)
        .start()
        .await
        .unwrap();
    let mut notices_compat = handle_compat.subscribe_notices();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match notices_compat.recv().await {
                Ok(RealtimeNotice::ConnectionChanged(ConnectionState::Open)) => break,
                Ok(RealtimeNotice::ConnectionBound) => {
                    panic!("ConnectionBound must not fire when hello.connectionId is absent");
                }
                _ => {}
            }
        }
    })
    .await
    .expect("open notice without connectionId");
    assert_eq!(client_compat.ws_connection_id(), None);

    handle_compat.shutdown().await;
    server.abort();
}

#[tokio::test]
async fn session_question_respond_receipt_and_ws_reconciliation_contract() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for _ in 0..5 {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let mut reader = BufReader::new(stream);
            let mut content_length = 0usize;
            let mut header_ok = true;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                    header_ok = false;
                    break;
                }
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
            if !header_ok {
                continue;
            }
            let mut body = vec![0u8; content_length];
            if content_length > 0 && reader.read_exact(&mut body).await.is_err() {
                continue;
            }
            let mut stream = reader.into_inner();
            let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let req_id = parsed
                .get("requestId")
                .and_then(Value::as_str)
                .unwrap_or("");
            let kind = parsed
                .get("response")
                .and_then(|r| r.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let (status, payload) = match (req_id, kind) {
                ("req-q1", "answer") => (
                    200,
                    json!({
                        "ok": true,
                        "status": "resolved",
                        "seq": 12,
                        "sessionId": "sess-q",
                        "requestId": "req-q1",
                        "idempotentReplay": false,
                        "settledInboxCount": 1,
                        "runtimeResumed": false
                    }),
                ),
                ("req-q2", "cancel") => (
                    200,
                    json!({
                        "ok": true,
                        "status": "dismissed",
                        "seq": 13,
                        "sessionId": "sess-q",
                        "requestId": "req-q2",
                        "idempotentReplay": true,
                        "settledInboxCount": 0,
                        "runtimeResumed": false
                    }),
                ),
                ("req-conflict", _) => (
                    409,
                    json!({
                        "error": {
                            "code": "request_already_settled",
                            "message": "already settled"
                        }
                    }),
                ),
                ("req-missing", _) => (
                    404,
                    json!({
                        "error": {
                            "code": "request_not_found",
                            "message": "not found"
                        }
                    }),
                ),
                _ => (
                    403,
                    json!({
                        "error": {
                            "code": "forbidden",
                            "message": "read-only actor"
                        }
                    }),
                ),
            };
            let _ = write_http_response(&mut stream, status, &payload).await;
        }
    });

    let cfg = DeskConfig::new(format!("http://{addr}"), TEST_TOKEN).unwrap();
    let client = DeskClient::new(cfg).unwrap();

    let mut answers = std::collections::BTreeMap::new();
    answers.insert("q0".to_string(), vec!["q0_o0".to_string()]);
    let receipt = client
        .respond_session_request_receipt("sess-q", "req-q1", RuntimeResponse::Answer { answers })
        .await
        .unwrap();
    assert!(receipt.ok);
    assert_eq!(receipt.status, InboxItemStatus::Resolved);
    assert_eq!(receipt.seq, 12);
    assert_eq!(receipt.settled_inbox_count, 1);
    assert!(!receipt.idempotent_replay);
    assert!(!receipt.runtime_resumed);

    let cancel_receipt = client
        .respond_session_request_receipt("sess-q", "req-q2", RuntimeResponse::Cancel)
        .await
        .unwrap();
    assert_eq!(cancel_receipt.status, InboxItemStatus::Dismissed);
    assert!(cancel_receipt.idempotent_replay);
    assert_eq!(cancel_receipt.settled_inbox_count, 0);
    assert!(!cancel_receipt.runtime_resumed);

    let conflict_err = client
        .respond_session_request_receipt("sess-q", "req-conflict", RuntimeResponse::Cancel)
        .await
        .unwrap_err();
    assert!(conflict_err.is_request_already_settled());

    let missing_err = client
        .respond_session_request_receipt("sess-q", "req-missing", RuntimeResponse::Cancel)
        .await
        .unwrap_err();
    assert!(missing_err.is_request_not_found());

    let forbidden_err = client
        .respond_session_request_receipt("sess-q", "req-ro", RuntimeResponse::Cancel)
        .await
        .unwrap_err();
    assert!(forbidden_err.is_forbidden());

    server.abort();

    let mut snap: desk_protocol::Snapshot = serde_json::from_value(json!({
        "seq": 10,
        "runner": {
            "state": "connected",
            "providers": []
        },
        "inbox": [
            {
                "id": "inb-q1",
                "kind": "question",
                "status": "open",
                "title": "설정 변경",
                "sessionId": "sess-q",
                "itemId": "item-q1",
                "requestId": "req-q1",
                "questions": [{
                    "id": "q0",
                    "question": "기존 설정을 유지할까요?",
                    "options": [{ "id": "q0_o0", "label": "유지" }],
                    "multiSelect": false,
                    "allowFreeText": true
                }]
            },
            {
                "id": "af:proj:card-1",
                "kind": "question",
                "status": "open",
                "title": "AF Managed",
                "sessionId": "sess-q",
                "requestId": "req-q1"
            }
        ]
    }))
    .unwrap();
    let event = desk_protocol::RawEventEnvelope {
        seq: 11,
        event_type: "session.request.responded".to_string(),
        session_id: Some("sess-q".to_string()),
        payload: json!({
            "sessionId": "sess-q",
            "requestId": "req-q1",
            "inboxId": "inb-q1",
            "itemId": "item-q1",
            "response": { "kind": "answer", "answers": { "q0": ["q0_o0"] } },
            "settledInboxCount": 1,
            "runtimeResumed": false
        }),
        ts: String::new(),
    };
    let applied = desk_protocol::apply_domain_event(&mut snap, &event);
    assert_eq!(applied, desk_protocol::AppliedEvent::Applied);
    assert_eq!(snap.inbox[0].status, InboxItemStatus::Resolved);
    assert_eq!(snap.inbox[1].status, InboxItemStatus::Open);
}
