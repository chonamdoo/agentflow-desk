#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-desk-678-685-{label}-{nanos}"));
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
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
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

async fn http_get_with_etag(
    port: u16,
    token: &str,
    path: &str,
    if_none_match: Option<&str>,
) -> (StatusCode, Option<String>, Value) {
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
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"));
    if let Some(tag) = if_none_match {
        builder = builder.header("if-none-match", tag);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::new()))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, etag, parsed)
}

async fn wait_ws_session_updated(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    session_id: &str,
    expected_pinned_at: Option<&str>,
    expected_updated_at: &str,
    min_seq: i64,
) -> i64 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let next = tokio::time::timeout(Duration::from_millis(500), ws.next()).await;
        if let Ok(Some(Ok(Message::Text(text)))) = next
            && let Ok(parsed) = serde_json::from_str::<Value>(&text)
            && let Some(events) = parsed["events"].as_array()
        {
            for ev in events {
                let seq = ev["seq"].as_i64().unwrap_or(0);
                let session = &ev["payload"]["session"];
                let pinned_matches = match expected_pinned_at {
                    Some(ts) => session["pinnedAt"].as_str() == Some(ts),
                    None => session.get("pinnedAt") == Some(&Value::Null),
                };
                if seq > min_seq
                    && ev["type"] == "session.updated"
                    && session["id"] == session_id
                    && pinned_matches
                    && session["updatedAt"].as_str() == Some(expected_updated_at)
                {
                    return seq;
                }
            }
        }
    }
    panic!(
        "timed out waiting for session.updated id={session_id} pinnedAt={expected_pinned_at:?} updatedAt={expected_updated_at} min_seq={min_seq}"
    );
}

fn sorted_session_ids(sessions: &[Value], wanted: &[&str]) -> Vec<String> {
    let mut rows: Vec<(String, String)> = sessions
        .iter()
        .filter_map(|s| {
            let id = s["id"].as_str()?;
            if wanted.contains(&id) {
                Some((
                    s["updatedAt"].as_str().unwrap_or_default().to_string(),
                    id.to_string(),
                ))
            } else {
                None
            }
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, id)| id).collect()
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

#[tokio::test]
async fn http_and_ws_triage_dedup_and_runner_session_idle_lifecycle() {
    let temp = unique_temp_dir("http-ws");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let token = "codeden-678-685-test-token-0123456789";
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-678-685".to_string(),
        instance_id: "inst-678-685".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let fake_cli = temp.join("fake-provider");
    fs::write(
        &fake_cli,
        "#!/bin/sh\nsleep 5\necho '{\"result\":\"ok\"}'\n",
    )
    .expect("write fake cli");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "TriageProj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, report1) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations/triage/report",
        Some(json!({
            "projectId": project_id,
            "issueNumber": 42,
            "title": "Fix stuck orchestrator",
            "summary": "Reproducible bug"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(report1["status"], "inbox");
    let inbox_42_id = report1["item"]["id"]
        .as_str()
        .expect("inbox id")
        .to_string();

    let (st, sess_resp) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "workKey": "issue:42",
            "status": "running",
            "title": "#42 Fix stuck orchestrator"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let active_sid = sess_resp["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (st, report_dedup) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations/triage/report",
        Some(json!({
            "projectId": project_id,
            "issueNumber": 42,
            "title": "Fix stuck orchestrator"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(report_dedup["status"], "already_running");
    assert_eq!(report_dedup["existing"]["id"], active_sid);
    assert_eq!(report_dedup["settledCount"], 1);

    let (st, inbox_42) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/inbox/{inbox_42_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(inbox_42["status"], "resolved");

    let (st, report_77) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations/triage/report",
        Some(json!({
            "projectId": project_id,
            "issueNumber": 77,
            "title": "Race on accept"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let inbox_77_id = report_77["item"]["id"]
        .as_str()
        .expect("inbox 77 id")
        .to_string();

    let (st, sess_77) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "workKey": "issue:77",
            "status": "waiting",
            "title": "#77 Race on accept"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid_77 = sess_77["sessionId"].as_str().expect("sid 77").to_string();

    let (st, accept_resp) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/automations/triage/{inbox_77_id}/accept"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(accept_resp["item"]["status"], "resolved");
    assert_eq!(accept_resp["start"]["status"], "conflict");
    assert_eq!(accept_resp["start"]["existing"]["id"], sid_77);

    let (st, conflicts_resp) = http_req(port, token, Method::GET, "/api/conflicts", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        conflicts_resp["conflicts"]
            .as_array()
            .expect("conflicts array")
            .len(),
        0
    );

    let mut ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), token).await;
    let hello = ws.next().await.expect("hello").expect("msg");
    assert!(hello.to_text().expect("txt").contains("\"hello\""));

    let (st, orch_msg) = http_req(
        port,
        token,
        Method::POST,
        "/api/orchestration/orchestrator/messages",
        Some(json!({ "text": "Run diagnostic" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let orch_id = orch_msg["sessionId"]
        .as_str()
        .expect("orch sessionId")
        .to_string();
    assert_eq!(orch_msg["status"], "running");

    let mut runner_ws = connect_ws(&format!("ws://127.0.0.1:{port}/runner"), token).await;
    runner_ws
        .send(Message::Text(
            json!({
                "type": "turn.completed",
                "sessionId": orch_id,
                "turnId": orch_msg["turnId"]
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send turn.completed");

    let lifecycle_reply = tokio::time::timeout(Duration::from_secs(2), runner_ws.next())
        .await
        .expect("runner reply timeout")
        .expect("runner reply")
        .expect("runner ok");
    let lifecycle_json: Value =
        serde_json::from_str(lifecycle_reply.to_text().expect("txt")).expect("json");
    assert_eq!(lifecycle_json["type"], "lifecycle_recorded");
    assert_eq!(lifecycle_json["recorded"], true);
    assert_eq!(lifecycle_json["status"], "idle");
    assert_eq!(lifecycle_json["sessionId"], orch_id);

    let mut saw_orch_idle = false;
    for _ in 0..5 {
        let frame = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("ws event timeout")
            .expect("ws frame")
            .expect("ws ok");
        let parsed: Value = serde_json::from_str(frame.to_text().expect("txt")).expect("json");
        if let Some(events) = parsed["events"].as_array()
            && events.iter().any(|ev| {
                ev["type"] == "session.updated"
                    && ev["payload"]["session"]["id"] == orch_id
                    && ev["payload"]["session"]["status"] == "idle"
            })
        {
            saw_orch_idle = true;
            break;
        }
    }
    assert!(
        saw_orch_idle,
        "expected realtime session.updated idle event"
    );

    let (st, orch_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{orch_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(orch_get["session"]["status"], "idle");
    assert!(orch_get["session"]["endedAt"].is_null());

    let (st, orch_msg2) = http_req(
        port,
        token,
        Method::POST,
        "/api/orchestration/orchestrator/messages",
        Some(json!({ "text": "Second turn" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(orch_msg2["status"], "running");

    runner_ws
        .send(Message::Text(
            json!({
                "type": "SessionEnd",
                "session_id": orch_id
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send SessionEnd");
    let end_reply = tokio::time::timeout(Duration::from_secs(2), runner_ws.next())
        .await
        .expect("SessionEnd reply timeout")
        .expect("SessionEnd reply")
        .expect("runner ok");
    let end_json: Value = serde_json::from_str(end_reply.to_text().expect("txt")).expect("json");
    assert_eq!(end_json["type"], "lifecycle_recorded");
    assert_eq!(end_json["recorded"], true);
    assert_eq!(end_json["status"], "idle");

    let (st, orch_after_end) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{orch_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(orch_after_end["session"]["status"], "idle");
    assert!(orch_after_end["session"]["endedAt"].is_null());

    let _ = ws.close(None).await;
    let _ = runner_ws.close(None).await;
    let (st, _) = http_req(port, token, Method::POST, "/api/shutdown", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    srv.wait().await.expect("server clean exit");
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn http_triage_accept_and_decline_decode_percent_encoded_item_id_and_populate_issue_url() {
    let temp = unique_temp_dir("triage-percent");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let token = "codeden-triage-percent-token-0123456789";
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-triage-percent".to_string(),
        instance_id: "inst-triage-percent".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "EncodedTriageProj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, report_73) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations/triage/report",
        Some(json!({
            "projectId": project_id,
            "issueNumber": 73,
            "title": "Encoded accept conflict"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "report_73={report_73}");
    let url_73 = report_73["item"]["issue"]["url"]
        .as_str()
        .expect("issue.url must always be populated as a string");
    assert!(
        url_73.starts_with("https://issue.invalid/"),
        "issue.url must use RFC 2606 issue.invalid fallback for Zod GitHubIssueRef, got: {url_73:?}"
    );
    let encoded_73 = format!("triage%3A{project_id}%3A73");

    let (st, sess_73) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "workKey": "issue:73",
            "status": "running",
            "title": "#73 Active work"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid_73 = sess_73["sessionId"].as_str().expect("sid 73").to_string();

    let (st, conflict_resp) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/automations/triage/{encoded_73}/accept"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "conflict_resp={conflict_resp}");
    assert_eq!(conflict_resp["start"]["status"], "conflict");
    assert_eq!(conflict_resp["start"]["existing"]["id"], sid_73);

    let (st, join_resp) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/automations/triage/{encoded_73}/accept"),
        Some(json!({ "conflict": { "action": "join", "sessionId": sid_73 } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "join_resp={join_resp}");
    assert_eq!(join_resp["start"]["status"], "joined");
    assert_eq!(join_resp["start"]["sessionId"], sid_73);

    let (st, report_74) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations/triage/report",
        Some(json!({
            "projectId": project_id,
            "issueNumber": 74,
            "title": "Encoded skip conflict"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "report_74={report_74}");
    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "workKey": "issue:74",
            "status": "running",
            "title": "#74 Active work"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let encoded_74 = format!("triage%3A{project_id}%3A74");
    let (st, conflict_74) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/automations/triage/{encoded_74}/accept"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "conflict_74={conflict_74}");
    assert_eq!(conflict_74["start"]["status"], "conflict");

    let (st, skip_74) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/automations/triage/{encoded_74}/accept"),
        Some(json!({ "conflict": { "action": "skip" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "skip_74={skip_74}");
    assert_eq!(skip_74["start"]["status"], "skipped");

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations/triage/report",
        Some(json!({
            "projectId": project_id,
            "issueNumber": 75,
            "title": "Encoded decline"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let encoded_75 = format!("triage%3A{project_id}%3A75");
    let (st, decline_75) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/automations/triage/{encoded_75}/decline"),
        Some(json!({ "reason": "defer to backlog" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "decline_75={decline_75}");
    assert_eq!(decline_75["item"]["status"], "dismissed");
    assert!(decline_75["start"].is_null());

    for bad_id in ["%ZZ", "%FF", "%20", "a%2Fb", "a..b", "a%2E%2Eb"] {
        let (st, err_resp) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/automations/triage/{bad_id}/accept"),
            Some(json!({})),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "expected 400 for bad_id={bad_id}, got {err_resp}"
        );
        assert_eq!(err_resp["error"]["code"], "invalid_request");
    }
    let (st_dotdot, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations/triage/%2E%2E/accept",
        Some(json!({})),
    )
    .await;
    assert!(
        matches!(st_dotdot, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND),
        "expected 400 or 404 for %2E%2E, got {st_dotdot}"
    );

    let (st, _) = http_req(port, token, Method::POST, "/api/shutdown", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    srv.wait().await.expect("server clean exit");
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn http_session_create_rejects_inline_conflict_without_conflict_id() {
    let temp = unique_temp_dir("conflict-id-required");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let token = "codeden-conflict-id-test-token-0123456789";
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-conflict-id".to_string(),
        instance_id: "inst-conflict-id".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "ConflictIdProj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "workKey": "issue:78",
            "status": "running",
            "title": "#78 Active work"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, err_resp) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "workKey": "issue:78",
            "conflict": {
                "action": "force",
                "reason": "inline decision"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "err_resp={err_resp}");
    assert_eq!(err_resp["error"]["code"], "conflict_id_required");

    let (st, _) = http_req(port, token, Method::POST, "/api/shutdown", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    srv.wait().await.expect("server clean exit");
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn patch_session_pin_persists_broadcasts_and_clears_on_archive() {
    let temp = unique_temp_dir("session-pin");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&lock_home).expect("mkdir home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");

    let token = "session-pin-token-0123456789abcdef";
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_home.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "session-pin-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let free_updated_at = "2026-12-02T00:00:00Z";
    let proj_updated_at = "2026-12-01T00:00:00Z";
    let tie_updated_at = "2026-11-30T00:00:00Z";
    let conn = af_desk_db::rusqlite::Connection::open(data_dir.join("agentflow.db"))
        .expect("open database");
    conn.execute_batch(&format!(
        "PRAGMA busy_timeout = 5000;
         INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at)
         VALUES ('p-pin', 'coding', 'Pin', 'pin', '{}', 0, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO sessions
             (id, project_id, role, started_by, purpose, title, work_key, scope, provider,
              autonomy, status, cwd, created_at, updated_at)
         VALUES
             ('s-pin-free', NULL, 'agent', 'user', 'Free', 'Free', 'k-free', 'write',
              'never-seen-provider', 'standard', 'idle', '/tmp',
              '2026-12-02T00:00:00Z', '{free_updated_at}'),
             ('s-pin-proj', 'p-pin', 'agent', 'user', 'Proj', 'Proj', 'k-proj', 'write',
              'never-seen-provider', 'standard', 'idle', '{}',
              '2026-12-01T00:00:00Z', '{proj_updated_at}'),
             ('s-pin-tie-a', NULL, 'agent', 'user', 'TieA', 'TieA', 'k-tie-a', 'write',
              'never-seen-provider', 'standard', 'idle', '/tmp',
              '2026-11-30T00:00:00Z', '{tie_updated_at}'),
             ('s-pin-tie-b', NULL, 'agent', 'user', 'TieB', 'TieB', 'k-tie-b', 'write',
              'never-seen-provider', 'standard', 'idle', '/tmp',
              '2026-11-30T00:00:00Z', '{tie_updated_at}');",
        proj_dir.display(),
        proj_dir.display()
    ))
    .expect("seed sessions");

    let mut ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), token).await;
    let hello = ws.next().await.expect("hello").expect("msg");
    assert!(hello.to_text().expect("txt").contains("\"hello\""));
    let (snap_st0, snap_etag0, _) = http_get_with_etag(port, token, "/api/snapshot", None).await;
    assert_eq!(snap_st0, StatusCode::OK);
    let snap_etag0 = snap_etag0.expect("snapshot etag");

    let (status, pinned_free) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned_free}");
    let free_pinned_at = pinned_free["pinnedAt"]
        .as_str()
        .expect("pinnedAt string")
        .to_string();
    assert_eq!(pinned_free["updatedAt"].as_str(), Some(free_updated_at));
    assert!(chrono::DateTime::parse_from_rfc3339(&free_pinned_at).is_ok());

    let mut last_seq = wait_ws_session_updated(
        &mut ws,
        "s-pin-free",
        Some(&free_pinned_at),
        free_updated_at,
        0,
    )
    .await;

    let (status, repinned) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{repinned}");
    assert_eq!(repinned["pinnedAt"].as_str(), Some(free_pinned_at.as_str()));
    assert_eq!(repinned["updatedAt"].as_str(), Some(free_updated_at));
    last_seq = wait_ws_session_updated(
        &mut ws,
        "s-pin-free",
        Some(&free_pinned_at),
        free_updated_at,
        last_seq,
    )
    .await;

    let (status, fetched) =
        http_req(port, token, Method::GET, "/api/sessions/s-pin-free", None).await;
    assert_eq!(status, StatusCode::OK, "{fetched}");
    assert_eq!(
        fetched["session"]["pinnedAt"]
            .as_str()
            .or_else(|| fetched["pinnedAt"].as_str()),
        Some(free_pinned_at.as_str()),
        "{fetched}"
    );
    assert_eq!(
        fetched["session"]["updatedAt"].as_str(),
        Some(free_updated_at)
    );

    let (status, snap_etag1, snap) =
        http_get_with_etag(port, token, "/api/snapshot", Some(&snap_etag0)).await;
    assert_eq!(status, StatusCode::OK, "{snap}");
    let snap_etag1 = snap_etag1.expect("updated snapshot etag");
    let snap_free = snap["sessions"]
        .as_array()
        .expect("snapshot sessions")
        .iter()
        .find(|s| s["id"] == "s-pin-free")
        .expect("free session in snapshot");
    assert_eq!(
        snap_free["pinnedAt"].as_str(),
        Some(free_pinned_at.as_str())
    );
    assert_eq!(snap_free["updatedAt"].as_str(), Some(free_updated_at));

    let (status, list) = http_req(port, token, Method::GET, "/api/sessions", None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let list_free = list["sessions"]
        .as_array()
        .or_else(|| list.as_array())
        .expect("sessions list")
        .iter()
        .find(|s| s["id"] == "s-pin-free")
        .expect("free session in list");
    assert_eq!(
        list_free["pinnedAt"].as_str(),
        Some(free_pinned_at.as_str())
    );
    assert_eq!(list_free["updatedAt"].as_str(), Some(free_updated_at));

    let (status, unpinned) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "pinned": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{unpinned}");
    assert_eq!(unpinned.get("pinnedAt"), Some(&Value::Null), "{unpinned}");
    assert_eq!(unpinned["updatedAt"].as_str(), Some(free_updated_at));
    last_seq =
        wait_ws_session_updated(&mut ws, "s-pin-free", None, free_updated_at, last_seq).await;

    let (status, dup_unpinned) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "pinned": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{dup_unpinned}");
    assert_eq!(dup_unpinned.get("pinnedAt"), Some(&Value::Null));
    assert_eq!(dup_unpinned["updatedAt"].as_str(), Some(free_updated_at));
    last_seq =
        wait_ws_session_updated(&mut ws, "s-pin-free", None, free_updated_at, last_seq).await;

    let (status, snap_etag2, snap_after_free_unpin) =
        http_get_with_etag(port, token, "/api/snapshot", Some(&snap_etag1)).await;
    assert_eq!(status, StatusCode::OK, "{snap_after_free_unpin}");
    let _snap_etag2 = snap_etag2.expect("etag after unpin");

    let (status, bad_pin) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "pinned": "yes" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_pin}");
    assert_eq!(bad_pin["error"]["code"], "invalid_pinned");

    let wanted = ["s-pin-free", "s-pin-proj", "s-pin-tie-a", "s-pin-tie-b"];
    let (status, pinned_lower) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-proj",
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned_lower}");
    let lower_pin_ts = pinned_lower["pinnedAt"]
        .as_str()
        .expect("lower pinnedAt")
        .to_string();
    assert_eq!(pinned_lower["updatedAt"].as_str(), Some(proj_updated_at));
    last_seq = wait_ws_session_updated(
        &mut ws,
        "s-pin-proj",
        Some(&lower_pin_ts),
        proj_updated_at,
        last_seq,
    )
    .await;

    let (status, unpinned_lower) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-proj",
        Some(json!({ "pinned": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{unpinned_lower}");
    assert_eq!(unpinned_lower.get("pinnedAt"), Some(&Value::Null));
    assert_eq!(unpinned_lower["updatedAt"].as_str(), Some(proj_updated_at));
    last_seq =
        wait_ws_session_updated(&mut ws, "s-pin-proj", None, proj_updated_at, last_seq).await;

    let (status, tie_pinned) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-tie-b",
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tie_pinned}");
    let tie_pin_ts = tie_pinned["pinnedAt"]
        .as_str()
        .expect("tie pinnedAt")
        .to_string();
    assert_eq!(tie_pinned["updatedAt"].as_str(), Some(tie_updated_at));
    last_seq = wait_ws_session_updated(
        &mut ws,
        "s-pin-tie-b",
        Some(&tie_pin_ts),
        tie_updated_at,
        last_seq,
    )
    .await;

    let (status, tie_unpinned) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-tie-b",
        Some(json!({ "pinned": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tie_unpinned}");
    assert_eq!(tie_unpinned["updatedAt"].as_str(), Some(tie_updated_at));
    let _ = wait_ws_session_updated(&mut ws, "s-pin-tie-b", None, tie_updated_at, last_seq).await;

    let (status, list_before_restart) =
        http_req(port, token, Method::GET, "/api/sessions", None).await;
    assert_eq!(status, StatusCode::OK);
    let list_rows = list_before_restart["sessions"]
        .as_array()
        .or_else(|| list_before_restart.as_array())
        .expect("sessions array");
    assert_eq!(
        sorted_session_ids(list_rows, &wanted),
        vec!["s-pin-free", "s-pin-proj", "s-pin-tie-a", "s-pin-tie-b"]
    );

    drop(ws);
    let (st, _) = http_req(port, token, Method::POST, "/api/shutdown", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    srv.wait().await.expect("server clean exit before restart");

    let cfg_restarted = Config {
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
        version: "0.2.0-test".to_string(),
        instance_id: "session-pin-inst-restart".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg_restarted, None)
        .await
        .expect("respawn server");
    let port = srv.port();
    let ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), token).await;

    let (status, restarted_snap) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK, "{restarted_snap}");
    assert_eq!(
        sorted_session_ids(
            restarted_snap["sessions"]
                .as_array()
                .expect("snap sessions"),
            &wanted
        ),
        vec!["s-pin-free", "s-pin-proj", "s-pin-tie-a", "s-pin-tie-b"]
    );

    let (status, edited_tie_b) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-tie-b",
        Some(json!({ "title": "Edited TieB" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited_tie_b}");
    assert!(
        edited_tie_b["updatedAt"].as_str().unwrap_or_default() > free_updated_at,
        "{edited_tie_b}"
    );
    let (status, edited_snap) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK, "{edited_snap}");
    assert_eq!(
        sorted_session_ids(
            edited_snap["sessions"].as_array().expect("snap sessions"),
            &wanted
        ),
        vec!["s-pin-tie-b", "s-pin-free", "s-pin-proj", "s-pin-tie-a"]
    );

    let (status, edited_pin_tie_a) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-tie-a",
        Some(json!({ "pinned": true, "title": "Edited TieA" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited_pin_tie_a}");
    assert!(
        edited_pin_tie_a["pinnedAt"].is_string(),
        "{edited_pin_tie_a}"
    );
    assert!(
        edited_pin_tie_a["updatedAt"].as_str().unwrap_or_default() > free_updated_at,
        "{edited_pin_tie_a}"
    );

    let (status, pinned_proj) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-proj",
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned_proj}");
    assert!(pinned_proj["pinnedAt"].is_string(), "{pinned_proj}");
    assert_eq!(pinned_proj["updatedAt"].as_str(), Some(proj_updated_at));

    let (status, archived) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions/s-pin-proj/archive",
        Some(json!({ "force": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{archived}");
    assert_eq!(
        archived["session"].get("pinnedAt"),
        Some(&Value::Null),
        "{archived}"
    );
    let cleared: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE id = 's-pin-proj' AND pinned_at IS NULL AND archived_at IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .expect("count archived unpinned");
    assert_eq!(cleared, 1);

    let (status, rejected) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-proj",
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "session_archived");

    let (status, pinned_again) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned_again}");
    let free_repin_ts = pinned_again["pinnedAt"]
        .as_str()
        .expect("re-pinned free timestamp")
        .to_string();

    let (status, archive_and_pin) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "status": "archived", "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{archive_and_pin}");
    assert_eq!(archive_and_pin["error"]["code"], "session_archived");
    let (status, still_free) =
        http_req(port, token, Method::GET, "/api/sessions/s-pin-free", None).await;
    assert_eq!(status, StatusCode::OK, "{still_free}");
    let still_free_obj = still_free.get("session").unwrap_or(&still_free);
    assert_eq!(
        still_free_obj["pinnedAt"].as_str(),
        Some(free_repin_ts.as_str()),
        "{still_free}"
    );
    assert_eq!(still_free_obj["updatedAt"].as_str(), Some(free_updated_at));

    let (status, status_archived) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/sessions/s-pin-free",
        Some(json!({ "status": "archived" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{status_archived}");
    assert_eq!(status_archived["status"], "archived");
    assert_eq!(
        status_archived.get("pinnedAt"),
        Some(&Value::Null),
        "{status_archived}"
    );
    assert!(
        status_archived["updatedAt"].as_str().unwrap_or_default() > free_updated_at,
        "{status_archived}"
    );

    drop(ws);
    let (st, _) = http_req(port, token, Method::POST, "/api/shutdown", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    srv.wait().await.expect("server clean exit");
    let _ = fs::remove_dir_all(&temp);
}
