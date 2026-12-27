#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::{DeskDb, EventRecord};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "session-role-policy-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);
const BACKGROUND_EVENT_TYPES: [&str; 2] = ["project.created", "providers.updated"];

fn unique_temp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-role-policy-{label}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn test_config(data_dir: PathBuf, lock_home: PathBuf) -> Config {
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
        version: "0.7.10-role-e2e".to_string(),
        instance_id: "role-policy-e2e".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

fn foreground_events_after(db: &DeskDb, after_seq: i64) -> Vec<EventRecord> {
    db.list_events_after(after_seq, 2000)
        .expect("list events")
        .into_iter()
        .filter(|ev| !BACKGROUND_EVENT_TYPES.contains(&ev.event_type.as_str()))
        .collect()
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value, String) {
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
        .header("authorization", format!("Bearer {TOKEN}"))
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
    let text = String::from_utf8_lossy(&raw).into_owned();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed, text)
}

async fn connect_ws(
    port: u16,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    connect_ws_path(port, "/ws").await
}

async fn connect_ws_path(
    port: u16,
    path: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let url = format!("ws://127.0.0.1:{port}{path}");
    let mut req = url.into_client_request().expect("client req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TOKEN}").parse().expect("header"),
    );
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    ws
}

async fn next_ws_json(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> Value {
    let frame = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("ws timeout")
        .expect("ws stream")
        .expect("ws msg");
    let Message::Text(txt) = frame else {
        panic!("expected text frame, got {frame:?}");
    };
    serde_json::from_str(&txt).expect("parse ws json")
}

async fn wait_for_ws_event<F>(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    predicate: F,
) where
    F: Fn(&Value) -> bool,
{
    for _ in 0..16 {
        let frame = next_ws_json(ws).await;
        if frame["type"] != "events" {
            continue;
        }
        let events = frame["events"].as_array().expect("events array");
        for ev in events {
            if let Some(role) = ev
                .get("payload")
                .and_then(|p| p.get("session"))
                .and_then(|s| s.get("role"))
                .and_then(Value::as_str)
            {
                assert!(
                    matches!(role, "agent" | "worker" | "pm" | "orchestrator"),
                    "ws leaked unknown role: {ev}"
                );
            }
            if predicate(ev) {
                return;
            }
        }
    }
    panic!("timed out waiting for expected ws event");
}

#[tokio::test]
async fn single_session_role_policy_enforced_across_read_write_ws_and_sse() {
    let root = unique_temp_dir("all-surfaces");
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let srv = spawn_server(test_config(data_dir.clone(), lock_home), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "role-proj", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let seq_before_invalid = db.head_seq().expect("head seq");

    for invalid_role in [
        json!("unknown"),
        json!(" worker2 "),
        json!("coder"),
        json!("explorer"),
        json!("researcher"),
        json!("readonly"),
        json!("read-only"),
        json!(42),
        json!({}),
    ] {
        let (st, rejected, _) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({ "role": invalid_role, "cwd": repo_dir.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{rejected}");
        assert_eq!(rejected["error"]["code"], "invalid_session_role");
    }
    let leaked = foreground_events_after(&db, seq_before_invalid);
    assert!(
        leaked.is_empty(),
        "rejected creations wrote events: {leaked:?}"
    );

    let (st, web_session, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "title": "Web Session",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{web_session}");
    assert_eq!(web_session["session"]["role"], "agent");
    let web_id = web_session["session"]["id"]
        .as_str()
        .expect("web id")
        .to_string();

    let (st, worker_seed_session, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": " worker ",
            "title": "Initial Worker",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{worker_seed_session}");
    assert_eq!(worker_seed_session["session"]["role"], "worker");
    let worker_seed_id = worker_seed_session["session"]["id"]
        .as_str()
        .expect("worker seed id")
        .to_string();

    let (st, legacy_seed, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "title": "Keep Legacy Title",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{legacy_seed}");
    let legacy_id = legacy_seed["session"]["id"]
        .as_str()
        .expect("legacy id")
        .to_string();

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET role = 'legacy-custom', title = 'Keep Legacy Title', status = 'interrupted' WHERE id = ?1",
            [&legacy_id],
        )?;
        Ok(())
    })
    .expect("corrupt legacy role");

    let head_before_rejected_writes = db.head_seq().expect("head seq");

    for (method, path, body) in [
        (
            Method::PATCH,
            format!("/api/sessions/{legacy_id}"),
            Some(json!({ "title": "Mutated Legacy Title" })),
        ),
        (
            Method::PATCH,
            format!("/api/sessions/{web_id}"),
            Some(json!({ "role": "unknown", "title": "Should Not Write" })),
        ),
        (
            Method::POST,
            format!("/api/sessions/{legacy_id}/archive"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/sessions/{legacy_id}/fork"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/sessions/{legacy_id}/side-chat"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/sessions/{legacy_id}/resume-recovery"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/sessions/{legacy_id}/queue"),
            Some(json!({ "input": { "text": "blocked" } })),
        ),
        (
            Method::POST,
            format!("/api/sessions/{legacy_id}/stop"),
            Some(json!({})),
        ),
    ] {
        let (st, err, _) = http_req(port, method.clone(), &path, body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{method} {path}: {err}");
        assert_eq!(
            err["error"]["code"], "invalid_session_role",
            "{method} {path}"
        );
    }

    let leaked = foreground_events_after(&db, head_before_rejected_writes);
    assert!(
        leaked.is_empty(),
        "rejected writes wrote events: {leaked:?}"
    );
    let legacy_row = db.get_session(&legacy_id).expect("legacy row preserved");
    assert_eq!(legacy_row.role, "legacy-custom");
    assert_eq!(legacy_row.title.as_deref(), Some("Keep Legacy Title"));
    assert_eq!(legacy_row.archived_at, None);
    let web_row = db.get_session(&web_id).expect("web row preserved");
    assert_eq!(web_row.title.as_deref(), Some("Web Session"));

    let (st, snapshot, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snapshot}");
    let snap_sessions = snapshot["sessions"].as_array().expect("sessions array");
    assert!(snap_sessions.iter().all(|s| s["id"] != legacy_id));
    assert!(
        snap_sessions
            .iter()
            .any(|s| s["id"] == web_id && s["role"] == "agent")
    );
    assert!(
        snap_sessions
            .iter()
            .any(|s| s["id"] == worker_seed_id && s["role"] == "worker")
    );

    let (st, all_list, _) = http_req(port, Method::GET, "/api/sessions", None).await;
    assert_eq!(st, StatusCode::OK, "{all_list}");
    let all_list = all_list.as_array().expect("list array");
    assert!(all_list.iter().all(|s| s["id"] != legacy_id));

    let (st, worker_list, _) = http_req(port, Method::GET, "/api/sessions?role=worker", None).await;
    assert_eq!(st, StatusCode::OK, "{worker_list}");
    let worker_list = worker_list.as_array().expect("worker list");
    assert!(
        worker_list
            .iter()
            .any(|s| s["id"] == worker_seed_id && s["role"] == "worker")
    );
    assert!(
        worker_list
            .iter()
            .all(|s| s["id"] != web_id && s["id"] != legacy_id)
    );

    let (st, bad_filter, _) = http_req(port, Method::GET, "/api/sessions?role=unknown", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_filter}");
    assert_eq!(bad_filter["error"]["code"], "invalid_session_role");

    let (st, resumable, _) = http_req(port, Method::GET, "/api/sessions/resumable", None).await;
    assert_eq!(st, StatusCode::OK, "{resumable}");
    assert!(
        resumable["sessions"]
            .as_array()
            .expect("resumable")
            .iter()
            .all(|s| s["id"] != legacy_id)
    );

    for suffix in ["", "/snapshot?turns=1", "/export", "/queue", "/chat-models"] {
        let path = format!("/api/sessions/{legacy_id}{suffix}");
        let (st, err, _) = http_req(port, Method::GET, &path, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "GET {path}: {err}");
        assert_eq!(err["error"]["code"], "invalid_session_role");
    }

    let (st, exported, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{worker_seed_id}/export"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exported}");
    assert_eq!(exported["json"]["session"]["role"], "worker");

    assert!(serde_json::to_value(&legacy_row).is_err());

    let legacy_event_seq = db
        .append_event(
            Some(&legacy_id),
            "session.updated",
            &json!({
                "session": {
                    "id": legacy_id,
                    "role": "legacy-custom",
                    "title": "Keep Legacy Title"
                }
            }),
        )
        .expect("append legacy event");

    let mut ws1 = connect_ws(port).await;
    let hello1 = next_ws_json(&mut ws1).await;
    assert_eq!(hello1["type"], "hello");
    ws1.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": 0 })
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe ws1");

    let mut seen_events = Vec::new();
    let mut saw_web = false;
    let mut saw_worker_seed = false;
    for _ in 0..4 {
        let frame = next_ws_json(&mut ws1).await;
        if frame["type"] == "events" {
            for ev in frame["events"].as_array().expect("events array") {
                if ev["type"] == "session.created" && ev["payload"]["session"]["id"] == web_id {
                    saw_web = true;
                }
                if ev["type"] == "session.created"
                    && ev["payload"]["session"]["id"] == worker_seed_id
                {
                    assert_eq!(ev["payload"]["session"]["role"], "worker");
                    saw_worker_seed = true;
                }
                seen_events.push(ev.clone());
            }
            if saw_web && saw_worker_seed {
                break;
            }
        }
    }
    assert!(saw_web);
    assert!(saw_worker_seed);
    assert!(
        seen_events.iter().all(|ev| {
            ev.get("payload")
                .and_then(|p| p.get("session"))
                .and_then(|s| s.get("role"))
                .and_then(Value::as_str)
                .is_none_or(|r| matches!(r, "agent" | "worker" | "pm" | "orchestrator"))
        }),
        "ws leaked unknown role: {seen_events:?}"
    );
    assert!(
        db.list_events_after(legacy_event_seq - 1, 1)
            .expect("legacy event preserved")
            .iter()
            .any(
                |ev| ev.seq == legacy_event_seq && ev.payload["session"]["role"] == "legacy-custom"
            )
    );

    let (st, auto_worker, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "title": "Automation Worker",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_worker}");
    let worker_id = auto_worker["session"]["id"]
        .as_str()
        .expect("worker id")
        .to_string();
    let worker_seq = auto_worker["seq"].as_i64().expect("worker seq");

    wait_for_ws_event(&mut ws1, |ev| {
        ev["type"] == "session.created"
            && ev["payload"]["session"]["id"] == worker_id
            && ev["payload"]["session"]["role"] == "worker"
    })
    .await;

    let _ = ws1.close(None).await;

    let mut ws2 = connect_ws(port).await;
    let hello2 = next_ws_json(&mut ws2).await;
    assert_eq!(hello2["type"], "hello");
    ws2.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": worker_seq })
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe ws2");

    let (st, renamed_web, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{web_id}"),
        Some(json!({ "title": "Web Session Still Connected" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{renamed_web}");
    assert_eq!(renamed_web["role"], "agent");
    assert_eq!(renamed_web["title"], "Web Session Still Connected");

    wait_for_ws_event(&mut ws2, |ev| {
        ev["type"] == "session.updated"
            && ev["payload"]["session"]["id"] == web_id
            && ev["payload"]["session"]["role"] == "agent"
            && ev["payload"]["session"]["title"] == "Web Session Still Connected"
    })
    .await;
    let _ = ws2.close(None).await;

    let (st, bot_created, _) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({ "displayName": "SSE Policy Bot", "role": "researcher" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_created}");
    let bot_id = bot_created["bot"]["botId"]
        .as_str()
        .or_else(|| bot_created["botId"].as_str())
        .expect("bot id")
        .to_string();
    let sse_after_seq = db.head_seq().expect("head seq");
    db.append_event(
        Some(&legacy_id),
        "session.updated",
        &json!({ "botId": bot_id, "session": { "id": legacy_id, "role": "legacy-custom" } }),
    )
    .expect("append legacy bot event");
    db.append_event(
        Some(&legacy_id),
        "session.updated",
        &json!({ "botId": bot_id, "session": { "id": "legacy-alias", "role": "explorer" } }),
    )
    .expect("append legacy alias bot event");
    db.append_event(
        Some(&worker_seed_id),
        "session.updated",
        &json!({ "botId": bot_id, "session": { "id": worker_seed_id, "role": "worker" } }),
    )
    .expect("append worker bot event");

    let (st, _, sse_body) = http_req(
        port,
        Method::GET,
        &format!("/api/ag-ui/bots/{bot_id}/stream?once=1&afterGlobalSeq={sse_after_seq}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sse_body}");
    assert!(!sse_body.contains("legacy-custom"), "{sse_body}");
    assert!(!sse_body.contains("legacy-alias"), "{sse_body}");
    assert!(sse_body.contains(&worker_seed_id), "{sse_body}");
    assert!(sse_body.contains(r#""role":"worker""#), "{sse_body}");

    let (st, _, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "automations": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, created_auto, _) = http_req(
        port,
        Method::POST,
        "/api/automations",
        Some(json!({
            "name": "Hourly Check",
            "enabled": true,
            "trigger": { "type": "cron", "cron": "0 * * * *" },
            "action": { "type": "agent", "prompt": "check health" },
            "target": { "type": "project", "projectId": project_id }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_auto}");

    let (st, snap_after_auto, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap_after_auto}");
    let autos = snap_after_auto["automations"]
        .as_array()
        .expect("automations");
    assert_eq!(autos.len(), 1);
    assert_eq!(autos[0]["source"], "database");
    let scheduled = snap_after_auto["scheduled"].as_array().expect("scheduled");
    assert!(!scheduled.is_empty(), "{snap_after_auto}");
    assert_eq!(scheduled[0]["name"], "Hourly Check");
    assert!(scheduled[0]["at"].as_str().is_some_and(|s| !s.is_empty()));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'interrupted' WHERE id = ?1",
            [&worker_seed_id],
        )?;
        Ok(())
    })
    .expect("interrupt worker seed");
    let (st, resumable_with_worker, _) =
        http_req(port, Method::GET, "/api/sessions/resumable", None).await;
    assert_eq!(st, StatusCode::OK, "{resumable_with_worker}");
    let resumable_arr = resumable_with_worker["sessions"]
        .as_array()
        .expect("resumable array");
    assert!(
        resumable_arr
            .iter()
            .any(|s| s["id"] == worker_seed_id && s["role"] == "worker"),
        "{resumable_with_worker}"
    );
    assert!(resumable_arr.iter().all(|s| s["id"] != legacy_id));

    let (st, recovered_worker, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{worker_seed_id}/resume-recovery"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{recovered_worker}");
    assert_eq!(recovered_worker["ok"], json!(true));
    assert_eq!(
        db.get_session(&worker_seed_id).expect("worker row").role,
        "worker"
    );

    db.with_conn(|conn| {
        let now = "2026-12-13T10:00:00.000Z";
        for (sid, tid, turn_id, iid, text) in [
            (
                &web_id,
                "t-search-web",
                "turn-search-web",
                "i-search-web",
                "ROLE_POLICY_SEARCH_NEEDLE web",
            ),
            (
                &worker_seed_id,
                "t-search-worker",
                "turn-search-worker",
                "i-search-worker",
                "ROLE_POLICY_SEARCH_NEEDLE worker",
            ),
            (
                &legacy_id,
                "t-search-legacy",
                "turn-search-legacy",
                "i-search-legacy",
                "ROLE_POLICY_SEARCH_NEEDLE legacy",
            ),
        ] {
            conn.execute(
                "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                af_desk_db::rusqlite::params![sid, tid, now],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO turns (session_id, id, thread_id, status, started_at, kind)
                 VALUES (?1, ?2, ?3, 'completed', ?4, 'user')",
                af_desk_db::rusqlite::params![sid, turn_id, tid, now],
            )?;
            let data = json!({
                "id": iid,
                "kind": "assistant_message",
                "status": "completed",
                "text": text
            })
            .to_string();
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 1, 'assistant_message', 'completed', ?5, ?6, ?6)",
                af_desk_db::rusqlite::params![sid, iid, tid, turn_id, data, now],
            )?;
            conn.execute(
                "INSERT INTO item_search (session_id, item_id, text) VALUES (?1, ?2, ?3)",
                af_desk_db::rusqlite::params![sid, iid, text],
            )?;
        }
        Ok(())
    })
    .expect("seed searchable items");

    let (st, search_all, _) = http_req(
        port,
        Method::GET,
        "/api/search/transcripts?q=ROLE_POLICY_SEARCH_NEEDLE",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{search_all}");
    let all_hits = search_all["hits"].as_array().expect("search hits");
    assert!(all_hits.iter().any(|h| h["sessionId"] == web_id));
    assert!(all_hits.iter().any(|h| h["sessionId"] == worker_seed_id));
    assert!(
        all_hits.iter().all(|h| h["sessionId"] != legacy_id),
        "legacy session must be isolated from search hits: {search_all}"
    );

    let (st, search_agent, _) = http_req(
        port,
        Method::GET,
        "/api/search/transcripts?q=ROLE_POLICY_SEARCH_NEEDLE&role=agent",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{search_agent}");
    let agent_hits = search_agent["hits"].as_array().expect("agent hits");
    assert_eq!(agent_hits.len(), 1, "{search_agent}");
    assert_eq!(agent_hits[0]["sessionId"], web_id);

    for disallowed_search_role in ["worker", "unknown", "explorer"] {
        let (st, search_err, _) = http_req(
            port,
            Method::GET,
            &format!(
                "/api/search/transcripts?q=ROLE_POLICY_SEARCH_NEEDLE&role={disallowed_search_role}"
            ),
            None,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "{disallowed_search_role}: {search_err}"
        );
        assert_eq!(search_err["error"]["code"], "invalid_request");
    }

    let (st, pm_arch_seed, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "pm",
            "title": "Archived PM",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pm_arch_seed}");
    let pm_arch_id = pm_arch_seed["session"]["id"]
        .as_str()
        .expect("pm arch id")
        .to_string();

    let (st, worker_arch_seed, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "title": "Archived Worker",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{worker_arch_seed}");
    let worker_arch_id = worker_arch_seed["session"]["id"]
        .as_str()
        .expect("worker arch id")
        .to_string();

    for sid in [&pm_arch_id, &worker_arch_id] {
        let (st, archived_resp, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/archive"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{archived_resp}");
    }

    db.with_conn(|conn| {
        let arch_ts = "2026-12-13T11:00:00.000Z";
        for (sid, bad_role) in [
            ("legacy-arch-1", "legacy-custom"),
            ("legacy-arch-2", "explorer"),
        ] {
            conn.execute(
                "INSERT INTO sessions (
                    id, project_id, role, started_by, purpose, work_key, scope, title,
                    provider, autonomy, status, cwd, created_at, updated_at, archived_at
                ) VALUES (
                    ?1, ?2, ?3, 'user', 'legacy-archived', ?1, '{}', ?1,
                    'codex', 'ask', 'archived', ?4, ?5, ?5, ?5
                )",
                af_desk_db::rusqlite::params![
                    sid,
                    &project_id,
                    bad_role,
                    repo_dir.display().to_string(),
                    arch_ts
                ],
            )?;
        }
        Ok(())
    })
    .expect("seed archived legacy roles");

    let (st, snap_counts, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap_counts}");
    let archived_count = snap_counts["archivedSessionCounts"][&project_id]
        .as_i64()
        .expect("archivedSessionCounts entry");
    assert_eq!(archived_count, 2, "{snap_counts}");

    let (st, archived_list, _) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/sessions/archived"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{archived_list}");
    let archived_sessions = archived_list["sessions"].as_array().expect("archived list");
    assert_eq!(
        archived_sessions.len() as i64,
        archived_count,
        "{archived_list}"
    );
    assert!(
        archived_sessions
            .iter()
            .any(|s| s["id"] == worker_arch_id && s["role"] == "worker")
    );
    assert!(
        archived_sessions
            .iter()
            .any(|s| s["id"] == pm_arch_id && s["role"] == "pm")
    );
    assert!(
        archived_sessions
            .iter()
            .all(|s| s["id"] != "legacy-arch-1" && s["id"] != "legacy-arch-2")
    );

    let (st, page1, _) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/sessions/archived?limit=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page1}");
    assert_eq!(page1["sessions"].as_array().expect("page1").len(), 1);
    let next_cursor = page1["nextCursor"].as_str().expect("nextCursor");
    let encoded_cursor =
        url::form_urlencoded::byte_serialize(next_cursor.as_bytes()).collect::<String>();
    let (st, page2, _) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/sessions/archived?limit=1&cursor={encoded_cursor}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page2}");
    assert_eq!(page2["sessions"].as_array().expect("page2").len(), 1);
    assert!(page2["nextCursor"].is_null(), "{page2}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runner_lifecycle_rejects_legacy_role_before_writes_and_keeps_normal_sessions_healthy() {
    let root = unique_temp_dir("runner-lifecycle-legacy");
    let data_dir = root.join("data");
    let lock_home = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let srv = spawn_server(test_config(data_dir.clone(), lock_home), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "RunnerLifecycleLegacy",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, created, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "title": "Normal runner lifecycle regression",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let normal_id = created["session"]["id"]
        .as_str()
        .expect("normal session id")
        .to_string();

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let ts = "2026-12-14T00:00:00.000Z";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (
                id, project_id, role, started_by, purpose, title, scope, work_key,
                provider, autonomy, status, cwd, created_at, updated_at
            ) VALUES (
                'legacy-runner-running', ?1, 'coder', '{\"kind\":\"user\"}', 'legacy', 'legacy',
                '{\"kind\":\"repo\"}', 'legacy:runner:1', 'claude', 'ask', 'running', ?2, ?3, ?3
            )",
            af_desk_db::rusqlite::params![&project_id, repo_dir.display().to_string(), ts],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES ('legacy-runner-running', 'legacy-runner-turn-1', 'main', 'running', ?1)",
            af_desk_db::rusqlite::params![ts],
        )?;
        conn.execute(
            "UPDATE sessions SET status = 'running', updated_at = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![&normal_id, ts],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES (?1, 'normal-runner-turn-1', 'main', 'running', ?2)",
            af_desk_db::rusqlite::params![&normal_id, ts],
        )?;
        Ok(())
    })
    .expect("seed runner lifecycle sessions");

    let mut runner_ws = connect_ws_path(port, "/runner").await;

    for ev_type in ["turn.completed", "session.idle"] {
        runner_ws
            .send(Message::Text(
                json!({
                    "type": ev_type,
                    "sessionId": "legacy-runner-running",
                    "turnId": "legacy-runner-turn-1"
                })
                .to_string()
                .into(),
            ))
            .await
            .expect("send legacy lifecycle");
        let reply = next_ws_json(&mut runner_ws).await;
        assert_eq!(reply["type"], "lifecycle_error", "{reply}");
        assert_eq!(reply["code"], "invalid_session_role", "{reply}");
    }

    db.with_conn(|conn| {
        let s_status: String = conn.query_row(
            "SELECT status FROM sessions WHERE id = 'legacy-runner-running'",
            [],
            |r| r.get(0),
        )?;
        let t_status: String = conn.query_row(
            "SELECT status FROM turns WHERE id = 'legacy-runner-turn-1'",
            [],
            |r| r.get(0),
        )?;
        let ev_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM events WHERE session_id = 'legacy-runner-running'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(s_status, "running");
        assert_eq!(t_status, "running");
        assert_eq!(ev_count, 0);
        Ok(())
    })
    .expect("verify zero partial write on legacy runner lifecycle");

    runner_ws
        .send(Message::Text(
            json!({
                "type": "turn.completed",
                "sessionId": normal_id,
                "turnId": "normal-runner-turn-1"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send normal lifecycle");
    let normal_reply = next_ws_json(&mut runner_ws).await;
    assert_eq!(normal_reply["type"], "lifecycle_recorded", "{normal_reply}");
    assert_eq!(normal_reply["recorded"], true, "{normal_reply}");
    assert_eq!(normal_reply["status"], "idle", "{normal_reply}");
    assert_eq!(normal_reply["sessionId"], normal_id, "{normal_reply}");

    let (st, snap, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    let (st, detail, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{normal_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["session"]["status"], "idle", "{detail}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn pm_open_answers_a_positive_seq_only_when_it_made_the_conversation() {
    let root = unique_temp_dir("pm-open-seq");
    let data_dir = root.join("data");
    let lock_home = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let srv = spawn_server(test_config(data_dir, lock_home), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "PmOpenSeq", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"].as_str().expect("project id");
    let pm_path = format!("/api/orchestration/projects/{project_id}/pm");

    let (st, made, _) = http_req(port, Method::POST, &pm_path, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{made}");
    assert!(made["seq"].as_i64().expect("seq") > 0, "{made}");
    let made_id = made["session"]["id"].as_str().expect("pm id");

    let (st, again, _) = http_req(port, Method::POST, &pm_path, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{again}");
    assert_eq!(again["session"]["id"], made_id, "{again}");
    assert_eq!(again["seq"].as_i64(), Some(0), "{again}");

    let (st, archived, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{made_id}/archive"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{archived}");

    let (st, replaced, _) = http_req(port, Method::POST, &pm_path, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{replaced}");
    assert_ne!(replaced["session"]["id"], made_id, "{replaced}");
    assert!(replaced["seq"].as_i64().expect("seq") > 0, "{replaced}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
