#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::canonical_json_string;
use af_desk_db::write_realtime::{
    RUNNER_DIGEST_RETENTION_WINDOW, RunnerBotMeta, RunnerCommitOutcome, RunnerStructuredEventInput,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::{Batch4State, sync_db_events_and_notify};
use af_desk_server::routes_batch4::{ReadyzContext, handle_readyz};
use af_desk_server::routes_wave0::HostRuntimeState;
use af_desk_server::server::{spawn_server, spawn_server_with_isolated_discovery};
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
        "af-desk-stream-drain-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn make_config(
    lock_home: PathBuf,
    data_dir: Option<PathBuf>,
    token: &str,
    host_mode: HostMode,
) -> Config {
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir,
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.3-p0".to_string(),
        instance_id: "p0-stream-drain".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode,
        resume_cmd: None,
    }
}

async fn http_req_with_headers(
    port: u16,
    token: Option<&str>,
    method: Method,
    path: &str,
    extra_headers: &[(&str, &str)],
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = builder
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
    let frame = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("ws recv timeout")
        .expect("ws frame")
        .expect("ws ok");
    serde_json::from_str(frame.to_text().expect("text frame")).expect("json frame")
}

#[derive(Debug)]
struct ParsedSseFrame {
    id: Option<String>,
    event: Option<String>,
    data: Value,
}

fn parse_sse_frames(raw: &str) -> Vec<ParsedSseFrame> {
    let mut out = Vec::new();
    for block in raw.split("\n\n") {
        let mut id = None;
        let mut event = None;
        let mut data_lines = Vec::new();
        for line in block.lines() {
            if line.starts_with(':') || line.trim().is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("id:") {
                id = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("event:") {
                event = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.trim());
            }
        }
        if !data_lines.is_empty() {
            let joined = data_lines.join("\n");
            let data = serde_json::from_str::<Value>(&joined).unwrap_or(Value::String(joined));
            out.push(ParsedSseFrame { id, event, data });
        }
    }
    out
}

fn bulk_insert_events(db: &DeskDb, count: usize, bot_id: Option<&str>, event_type: &str) {
    db.with_conn(|conn| {
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let mut stmt = conn.prepare(
            "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, ?1, ?2, '2026-11-30T00:00:00Z')",
        )?;
        for idx in 0..count {
            let payload = match bot_id {
                Some(bid) => json!({ "botId": bid, "idx": idx }),
                None => json!({ "idx": idx }),
            };
            stmt.execute(af_desk_db::rusqlite::params![event_type, payload.to_string()])?;
        }
        drop(stmt);
        conn.execute_batch("COMMIT;")?;
        Ok(())
    })
    .expect("bulk insert events");
}

#[tokio::test]
async fn ws_subscribe_and_single_wake_drain_over_500_events_without_drops() {
    let temp = unique_temp_dir("ws-drain");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "ws-drain-token-0123456789abcdef";
    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, Some(data_dir.clone()), token, HostMode::Normal),
        temp.join("discovery-home"),
        temp.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = srv.port();

    let writer_db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    bulk_insert_events(&writer_db, 1501, None, "test.burst.initial");
    let head_after_initial = writer_db.head_seq().expect("head_seq");
    assert_eq!(head_after_initial, 1501);

    let mut ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), token).await;
    let hello = ws.next().await.expect("hello").expect("ok");
    let hello_json: Value = serde_json::from_str(hello.to_text().expect("txt")).expect("json");
    assert_eq!(hello_json["type"], "hello");
    assert_eq!(hello_json["seq"], 1501);

    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": 0 })
            .to_string()
            .into(),
    ))
    .await
    .expect("send subscribe");

    let mut seen_seqs = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while seen_seqs.len() < 1501 {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remain.is_zero(), "timed out at {} events", seen_seqs.len());
        let frame = tokio::time::timeout(remain, ws.next())
            .await
            .expect("frame timeout")
            .expect("frame")
            .expect("ok");
        let parsed: Value = serde_json::from_str(frame.to_text().expect("txt")).expect("json");
        assert_eq!(parsed["type"], "events");
        for ev in parsed["events"].as_array().expect("events array") {
            seen_seqs.push(ev["seq"].as_i64().expect("seq"));
        }
    }
    let expected: Vec<i64> = (1..=1501).collect();
    assert_eq!(seen_seqs, expected);

    bulk_insert_events(&writer_db, 1100, None, "test.burst.live");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&proj_dir).expect("proj dir");
    let (st, _, _) = http_req_with_headers(
        port,
        Some(token),
        Method::POST,
        "/api/projects",
        &[],
        Some(json!({ "name": "Wake Trigger", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let final_head = writer_db.head_seq().expect("final head");
    assert_eq!(final_head, 1501 + 1100 + 1);

    let mut live_seqs = Vec::new();
    let live_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while live_seqs.len() < 1101 {
        let remain = live_deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remain.is_zero(),
            "timed out draining live burst at {} events",
            live_seqs.len()
        );
        let frame = tokio::time::timeout(remain, ws.next())
            .await
            .expect("live frame timeout")
            .expect("live frame")
            .expect("ok");
        let parsed: Value = serde_json::from_str(frame.to_text().expect("txt")).expect("json");
        assert_eq!(parsed["type"], "events");
        for ev in parsed["events"].as_array().expect("events array") {
            live_seqs.push(ev["seq"].as_i64().expect("seq"));
        }
    }
    let expected_live: Vec<i64> = (1502..=final_head).collect();
    assert_eq!(live_seqs, expected_live);

    let _ = ws.close(None).await;
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn ws_retention_gap_emits_explicit_resync_required_frame() {
    let temp = unique_temp_dir("ws-resync");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "ws-resync-token-0123456789abcdef";
    let srv = spawn_server_with_isolated_discovery(
        make_config(lock_home, Some(data_dir.clone()), token, HostMode::Normal),
        temp.join("discovery-home"),
        temp.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = srv.port();

    let writer_db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    bulk_insert_events(&writer_db, 20, None, "test.retention");
    writer_db
        .with_conn(|conn| {
            conn.execute("DELETE FROM events WHERE seq <= 10", [])?;
            Ok(())
        })
        .expect("prune old events");

    let mut ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), token).await;
    let _ = ws.next().await.expect("hello").expect("ok");

    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": 3 })
            .to_string()
            .into(),
    ))
    .await
    .expect("send subscribe");

    let first = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("resync timeout")
        .expect("frame")
        .expect("ok");
    let resync_json: Value = serde_json::from_str(first.to_text().expect("txt")).expect("json");
    assert_eq!(resync_json["type"], "resync");
    assert_eq!(resync_json["reason"], "gap");
    assert_eq!(resync_json["seq"], 20);
    assert_eq!(resync_json["requestedFromSeq"], 3);
    assert_eq!(resync_json["minAvailableSeq"], 11);
    assert_eq!(resync_json["headSeq"], 20);

    let second = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("events timeout")
        .expect("frame")
        .expect("ok");
    let events_json: Value = serde_json::from_str(second.to_text().expect("txt")).expect("json");
    assert_eq!(events_json["type"], "events");
    let seqs: Vec<i64> = events_json["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|e| e["seq"].as_i64().expect("seq"))
        .collect();
    assert_eq!(seqs, (11..=20).collect::<Vec<i64>>());

    let _ = ws.close(None).await;
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn sse_agui_separates_per_run_and_global_cursors_across_two_runs_and_large_backlog() {
    let temp = unique_temp_dir("sse-cursors");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "sse-cursor-token-0123456789abcdef";
    let srv = spawn_server(
        make_config(lock_home, Some(data_dir.clone()), token, HostMode::Normal),
        None,
    )
    .await
    .expect("spawn server");
    let port = srv.port();

    let (st, bot_resp, _) = http_req_with_headers(
        port,
        Some(token),
        Method::POST,
        "/api/bots",
        &[],
        Some(json!({
            "botId": "bot-cursor-1",
            "slug": "bot-cursor-1",
            "displayName": "Cursor Bot",
            "kind": "specialist",
            "role": "ops"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, run1_resp, _) = http_req_with_headers(
        port,
        Some(token),
        Method::POST,
        &format!("/api/bots/{bot_id}/runs"),
        &[],
        Some(json!({ "domain": "custom" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run1_id = run1_resp["run"]["runId"]
        .as_str()
        .expect("run1 id")
        .to_string();

    let writer_db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    for i in 0..300 {
        writer_db
            .append_bot_run_event(&run1_id, "bot.run.progress", &json!({ "step": i }), None)
            .expect("append run1 event");
    }
    let run1_end_rowid = writer_db
        .head_bot_run_event_rowid(&bot_id)
        .expect("run1 end rowid");

    let (st, run2_resp, _) = http_req_with_headers(
        port,
        Some(token),
        Method::POST,
        &format!("/api/bots/{bot_id}/runs"),
        &[],
        Some(json!({ "domain": "custom" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run2_id = run2_resp["run"]["runId"]
        .as_str()
        .expect("run2 id")
        .to_string();

    for i in 0..250 {
        writer_db
            .append_bot_run_event(&run2_id, "bot.run.progress", &json!({ "step": i }), None)
            .expect("append run2 event");
    }
    bulk_insert_events(&writer_db, 550, Some(&bot_id), "bot.custom.tick");
    let global_head = writer_db.head_seq().expect("global head");
    assert!(global_head > 550);

    let (st, _, full_sse) = http_req_with_headers(
        port,
        Some(token),
        Method::GET,
        &format!("/api/ag-ui/bots/{bot_id}/stream?once=1"),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let frames = parse_sse_frames(&full_sse);
    assert_eq!(frames[0].event.as_deref(), Some("STATE_SNAPSHOT"));
    assert!(
        frames[0].id.is_none(),
        "STATE_SNAPSHOT must omit SSE id so disconnect after snapshot never skips replay"
    );

    let run_frames: Vec<&ParsedSseFrame> = frames
        .iter()
        .filter(|f| {
            matches!(
                f.event.as_deref(),
                Some("bot.run.started" | "bot.run.progress")
            )
        })
        .collect();
    assert_eq!(run_frames.len(), 1 + 300 + 1 + 250);
    let started_runs: HashSet<String> = run_frames
        .iter()
        .filter(|f| f.event.as_deref() == Some("bot.run.started"))
        .map(|f| {
            assert_eq!(f.data["seq"], 1);
            f.data["runId"].as_str().expect("runId").to_string()
        })
        .collect();
    assert!(started_runs.contains(&run1_id));
    assert!(started_runs.contains(&run2_id));

    let custom_frames: Vec<&ParsedSseFrame> = frames
        .iter()
        .filter(|f| f.event.as_deref() == Some("CUSTOM"))
        .collect();
    assert!(custom_frames.len() >= 550);

    let resume_cursor = format!("r:{run1_end_rowid},g:{global_head}");
    let (st, _, resumed_sse) = http_req_with_headers(
        port,
        Some(token),
        Method::GET,
        &format!("/api/ag-ui/bots/{bot_id}/stream?once=1"),
        &[("last-event-id", &resume_cursor)],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let resumed_frames = parse_sse_frames(&resumed_sse);
    let resumed_run_frames: Vec<&ParsedSseFrame> = resumed_frames
        .iter()
        .filter(|f| {
            matches!(
                f.event.as_deref(),
                Some("bot.run.started" | "bot.run.progress")
            )
        })
        .collect();
    assert_eq!(resumed_run_frames.len(), 1 + 250);
    assert_eq!(resumed_run_frames[0].data["runId"], run2_id);
    assert_eq!(resumed_run_frames[0].data["seq"], 1);
    let resumed_custom_count = resumed_frames
        .iter()
        .filter(|f| f.event.as_deref() == Some("CUSTOM"))
        .count();
    assert_eq!(
        resumed_custom_count, 0,
        "global cursor at head must skip already-received global events while still delivering run2 events"
    );

    let bare_global_header = global_head.to_string();
    let (st, _, bare_sse) = http_req_with_headers(
        port,
        Some(token),
        Method::GET,
        &format!("/api/ag-ui/bots/{bot_id}/stream?once=1"),
        &[("last-event-id", &bare_global_header)],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let bare_frames = parse_sse_frames(&bare_sse);
    let bare_run_count = bare_frames
        .iter()
        .filter(|f| {
            matches!(
                f.event.as_deref(),
                Some("bot.run.started" | "bot.run.progress")
            )
        })
        .count();
    assert_eq!(
        bare_run_count,
        1 + 300 + 1 + 250,
        "bare global Last-Event-ID must never clobber per-run bot_run_events cursor"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn sse_lag_beyond_256_and_500_recovers_cleanly_from_db_and_computer_reflects_live_estop() {
    let temp = unique_temp_dir("sse-lag");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "sse-lag-token-0123456789abcdef";
    let srv = spawn_server(
        make_config(lock_home, Some(data_dir.clone()), token, HostMode::Normal),
        None,
    )
    .await
    .expect("spawn server");
    let port = srv.port();

    let (st, bot_resp, _) = http_req_with_headers(
        port,
        Some(token),
        Method::POST,
        "/api/bots",
        &[],
        Some(json!({
            "botId": "bot-lag-1",
            "slug": "bot-lag-1",
            "displayName": "Lag Bot",
            "kind": "specialist",
            "role": "ops"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let writer_db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    writer_db.set_estop(true).expect("enable estop");

    let (st, _, comp_estop_sse) = http_req_with_headers(
        port,
        Some(token),
        Method::GET,
        &format!("/api/bots/{bot_id}/computer/stream?once=1"),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let comp_frames = parse_sse_frames(&comp_estop_sse);
    assert_eq!(comp_frames[0].event.as_deref(), Some("status"));
    assert!(comp_frames[0].id.is_none());
    assert_eq!(comp_frames[0].data["estop"], true);
    assert_eq!(comp_frames[0].data["computerState"], "estopped");

    writer_db.set_estop(false).expect("clear estop");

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
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/ag-ui/bots/{bot_id}/stream"))
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("sse req");
    let mut resp = sender.send_request(req).await.expect("send sse req");
    assert_eq!(resp.status(), StatusCode::OK);

    let first_chunk = tokio::time::timeout(Duration::from_secs(2), resp.body_mut().frame())
        .await
        .expect("initial snapshot timeout")
        .expect("frame opt")
        .expect("frame ok")
        .into_data()
        .expect("data frame");
    let initial_text = String::from_utf8_lossy(&first_chunk);
    assert!(initial_text.contains("event: STATE_SNAPSHOT"));

    bulk_insert_events(&writer_db, 600, Some(&bot_id), "bot.lag.burst");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&proj_dir).expect("proj dir");
    let (st, _, _) = http_req_with_headers(
        port,
        Some(token),
        Method::POST,
        "/api/projects",
        &[],
        Some(json!({ "name": "Lag Wake", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let mut buffer = String::new();
    let mut burst_indices = Vec::new();
    let mut last_seq = 0i64;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while burst_indices.len() < 600 {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remain.is_zero(),
            "timed out waiting for SSE lag recovery at {} of 600 events",
            burst_indices.len()
        );
        let chunk = tokio::time::timeout(remain, resp.body_mut().frame())
            .await
            .expect("chunk timeout")
            .expect("chunk opt")
            .expect("chunk ok")
            .into_data()
            .expect("data bytes");
        buffer.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(pos) = buffer.find("\n\n") {
            let block = buffer[..pos].to_string();
            buffer.drain(..pos + 2);
            for frame in parse_sse_frames(&block) {
                if frame.event.as_deref() == Some("CUSTOM")
                    && frame.data["name"].as_str() == Some("bot.lag.burst")
                {
                    let seq = frame.data["seq"].as_i64().expect("global seq");
                    assert!(seq > last_seq, "SSE global seq must be strictly increasing");
                    last_seq = seq;
                    burst_indices.push(frame.data["value"]["idx"].as_u64().expect("idx"));
                }
            }
        }
    }
    let expected: Vec<u64> = (0..600).collect();
    assert_eq!(burst_indices, expected);

    let db_unit = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("mem db"));
    let realtime = Arc::new(Batch4State::default());
    let mut rx = realtime.subscribe();
    bulk_insert_events(&db_unit, 700, None, "unit.paginated.publish");
    sync_db_events_and_notify(&db_unit, &realtime).await;
    assert_eq!(
        realtime
            .last_broadcast_seq
            .load(std::sync::atomic::Ordering::Acquire),
        700
    );
    assert!(matches!(
        rx.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_))
    ));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn runner_hub_handles_over_4096_frames_without_eviction_wrap_and_persists_ack_across_restart()
{
    let temp = unique_temp_dir("runner-4096");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let db_path = data_dir.join("agentflow.db");
    let seed_db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open seed db");
    seed_db
        .create_bot(&json!({
            "botId": "bot-r4096",
            "slug": "bot-r4096",
            "displayName": "Runner 4096 Bot",
            "kind": "specialist",
            "role": "ops"
        }))
        .expect("create bot");

    let total_seeded = RUNNER_DIGEST_RETENTION_WINDOW + 9;
    let mut first_frame = Value::Null;
    let mut last_frame = Value::Null;
    for seq in 1..=total_seeded {
        let frame = json!({
            "type": "tool.observed",
            "streamEpoch": 1,
            "seq": seq,
            "botId": "bot-r4096",
            "bindingGeneration": 1,
            "policyEpoch": 1,
            "payload": { "step": seq }
        });
        let sha = sha256_lower_hex(canonical_json_string(&frame).as_bytes());
        let outcome = seed_db
            .commit_runner_structured_event(RunnerStructuredEventInput {
                runner_id: "runner-wrap-1",
                stream_epoch: 1,
                seq,
                payload_sha256: &sha,
                event_type: "runner.tool.observed",
                raw_event: &frame,
                bot_meta: Ok(RunnerBotMeta {
                    bot_id_raw: "bot-r4096",
                    binding_generation: 1,
                    policy_epoch: 1,
                }),
            })
            .expect("commit seeded runner event");
        assert!(matches!(outcome, RunnerCommitOutcome::Committed { .. }));
        if seq == 1 {
            first_frame = frame;
        } else if seq == total_seeded {
            last_frame = frame;
        }
    }
    assert_eq!(
        seed_db
            .get_runner_stream_checkpoint("runner-wrap-1", 1)
            .expect("checkpoint"),
        total_seeded
    );
    let head_before_ws = seed_db.head_seq().expect("head before ws");
    drop(seed_db);

    let token = "runner-4096-token-0123456789abcdef";
    let srv1 = spawn_server(
        make_config(
            lock_home.clone(),
            Some(data_dir.clone()),
            token,
            HostMode::Normal,
        ),
        None,
    )
    .await
    .expect("spawn server 1");
    let port1 = srv1.port();

    let mut ws1 = connect_ws(&format!("ws://127.0.0.1:{port1}/runner"), token).await;
    let w1 = send_and_recv(
        &mut ws1,
        json!({
            "type": "welcome",
            "id": "home",
            "runnerId": "runner-wrap-1",
            "backend": "local",
            "isHome": true,
            "version": "0.2.3"
        }),
    )
    .await;
    assert_eq!(w1["type"], "welcome_ack");
    assert_eq!(w1["lastAckedSeq"], 0);

    let evicted_replay = send_and_recv(&mut ws1, first_frame.clone()).await;
    assert_eq!(evicted_replay["type"], "event_rejected");
    assert_eq!(evicted_replay["code"], "resume_required");
    assert_eq!(evicted_replay["seq"], 1);
    assert_eq!(evicted_replay["lastSeq"], total_seeded);

    let in_window_dup = send_and_recv(&mut ws1, last_frame.clone()).await;
    assert_eq!(in_window_dup["type"], "event_ack");
    assert_eq!(in_window_dup["seq"], total_seeded);
    assert_eq!(in_window_dup["duplicate"], true);

    let mut conflicting = last_frame.clone();
    conflicting["payload"] = json!({ "step": "tampered" });
    let conflict_resp = send_and_recv(&mut ws1, conflicting).await;
    assert_eq!(conflict_resp["type"], "event_rejected");
    assert_eq!(conflict_resp["code"], "runner_seq_payload_conflict");

    let ack_resp = send_and_recv(
        &mut ws1,
        json!({ "type": "ack", "runnerId": "runner-wrap-1", "seq": total_seeded }),
    )
    .await;
    assert_eq!(ack_resp["type"], "ack_recorded");
    assert_eq!(ack_resp["lastAckedSeq"], total_seeded);

    let _ = ws1.close(None).await;
    srv1.shutdown().await;

    let srv2 = spawn_server(
        make_config(lock_home, Some(data_dir.clone()), token, HostMode::Normal),
        None,
    )
    .await
    .expect("spawn server 2 after restart");
    let port2 = srv2.port();

    let mut ws2 = connect_ws(&format!("ws://127.0.0.1:{port2}/runner"), token).await;
    let w2 = send_and_recv(
        &mut ws2,
        json!({
            "type": "welcome",
            "id": "home",
            "runnerId": "runner-wrap-1",
            "backend": "local",
            "isHome": true,
            "version": "0.2.3"
        }),
    )
    .await;
    assert_eq!(w2["type"], "welcome_ack");
    assert_eq!(w2["lastAckedSeq"], total_seeded);

    let post_restart_evicted = send_and_recv(&mut ws2, first_frame).await;
    assert_eq!(post_restart_evicted["type"], "event_rejected");
    assert_eq!(post_restart_evicted["code"], "resume_required");
    assert_eq!(post_restart_evicted["lastSeq"], total_seeded);

    let post_restart_dup = send_and_recv(&mut ws2, last_frame).await;
    assert_eq!(post_restart_dup["type"], "event_ack");
    assert_eq!(post_restart_dup["duplicate"], true);

    let next_seq = total_seeded + 1;
    let next_frame = json!({
        "type": "tool.observed",
        "streamEpoch": 1,
        "seq": next_seq,
        "botId": "bot-r4096",
        "bindingGeneration": 1,
        "policyEpoch": 1,
        "payload": { "step": next_seq }
    });
    let mut ws3 = connect_ws(&format!("ws://127.0.0.1:{port2}/runner"), token).await;
    let _ = send_and_recv(
        &mut ws3,
        json!({
            "type": "welcome",
            "id": "home-2",
            "runnerId": "runner-wrap-1",
            "backend": "local",
            "isHome": false,
            "version": "0.2.3"
        }),
    )
    .await;

    let (r_a, r_b) = tokio::join!(
        send_and_recv(&mut ws2, next_frame.clone()),
        send_and_recv(&mut ws3, next_frame)
    );
    assert_eq!(r_a["type"], "event_ack");
    assert_eq!(r_b["type"], "event_ack");
    let dup_flags = [
        r_a.get("duplicate")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        r_b.get("duplicate")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    ];
    assert_eq!(
        dup_flags.iter().filter(|&&d| d).count(),
        1,
        "parallel submission of same seq must commit once and ack the other as duplicate"
    );

    let _ = ws2.close(None).await;
    let _ = ws3.close(None).await;
    srv2.shutdown().await;

    let verify_db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("verify db");
    let committed_runner_events: i64 = verify_db
        .with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'runner.tool.observed'",
                [],
                |r| r.get(0),
            )?;
            Ok(count)
        })
        .expect("count runner events");
    assert_eq!(committed_runner_events, next_seq);
    assert!(verify_db.head_seq().expect("head") > head_before_ws);

    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn readyz_checks_live_sqlite_and_event_store_and_preserves_api_health() {
    let temp = unique_temp_dir("readyz");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "readyz-token-0123456789abcdef";
    let srv = spawn_server(
        make_config(lock_home, Some(data_dir), token, HostMode::Normal),
        None,
    )
    .await
    .expect("spawn server");
    let port = srv.port();

    let (st_no_auth, ready_no_auth, _) =
        http_req_with_headers(port, None, Method::GET, "/readyz", &[], None).await;
    assert_eq!(st_no_auth, StatusCode::OK);
    assert_eq!(ready_no_auth["ok"], true);
    assert_eq!(ready_no_auth["ready"], true);
    assert_eq!(ready_no_auth["checks"]["sqlite"], true);
    assert_eq!(ready_no_auth["checks"]["eventStore"], true);

    let (st_auth, ready_auth, _) =
        http_req_with_headers(port, Some(token), Method::GET, "/readyz", &[], None).await;
    assert_eq!(st_auth, StatusCode::OK);
    assert_eq!(ready_auth["ok"], true);

    let (st_health, health, _) =
        http_req_with_headers(port, None, Method::GET, "/api/health", &[], None).await;
    assert_eq!(st_health, StatusCode::OK);
    assert_eq!(health["ok"], true);
    assert_eq!(health["name"], "agentflow");
    assert_eq!(health["instanceId"], "p0-stream-drain");

    srv.shutdown().await;

    let hold_lock = temp.join("hold-home");
    let hold_data = temp.join("hold-data");
    fs::create_dir_all(&hold_lock).expect("hold lock");
    fs::create_dir_all(&hold_data).expect("hold data");
    let hold_srv = spawn_server(
        make_config(hold_lock, Some(hold_data), token, HostMode::BootHold),
        None,
    )
    .await
    .expect("spawn boot-hold server");
    let (st_hold, ready_hold, _) =
        http_req_with_headers(hold_srv.port(), None, Method::GET, "/readyz", &[], None).await;
    assert_eq!(st_hold, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(ready_hold["ok"], false);
    assert_eq!(ready_hold["reason"], "boot_hold");
    hold_srv.shutdown().await;

    let realtime = Arc::new(Batch4State::default());
    let host_state = HostRuntimeState::new(HostMode::Normal);
    let no_db_resp = handle_readyz(&ReadyzContext {
        db: None,
        realtime: &realtime,
        host_state: &host_state,
        version: "0.2.3-p0",
        instance_id: "unit",
        csp_host: None,
        skip_csp: true,
    })
    .await;
    assert_eq!(no_db_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

    let broken_db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("mem db"));
    broken_db
        .with_conn(|conn| {
            conn.execute_batch("DROP TABLE events;")?;
            Ok(())
        })
        .expect("drop events");
    let broken_resp = handle_readyz(&ReadyzContext {
        db: Some(&broken_db),
        realtime: &realtime,
        host_state: &host_state,
        version: "0.2.3-p0",
        instance_id: "unit",
        csp_host: None,
        skip_csp: true,
    })
    .await;
    assert_eq!(broken_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let broken_bytes = broken_resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let broken_json: Value = serde_json::from_slice(&broken_bytes).expect("json");
    assert_eq!(broken_json["ok"], false);
    assert_eq!(broken_json["reason"], "database_not_ready");

    let _ = fs::remove_dir_all(&temp);
}
