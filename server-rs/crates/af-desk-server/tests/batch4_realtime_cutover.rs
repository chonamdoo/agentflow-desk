#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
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
    let dir = std::env::temp_dir().join(format!("af-desk-b4-{label}-{nanos}"));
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
    if !token.is_empty() {
        builder = builder.header("authorization", format!("Bearer {token}"));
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
    token: Option<&str>,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    StatusCode,
> {
    let mut req = url.into_client_request().expect("client req");
    if let Some(tok) = token {
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {tok}").parse().expect("header"),
        );
    }
    match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => Err(resp.status()),
        Err(err) => panic!("ws connect unexpected error: {err}"),
    }
}

#[tokio::test]
async fn batch4_standalone_ws_sse_mcp_runner_and_exclusive_lock() {
    let temp = unique_temp_dir("realtime");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let token = "batch4-test-token-0123456789abcdef";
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
        version: "0.2.0-b4".to_string(),
        instance_id: "b4-inst".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(cfg.clone(), None).await.expect("spawn server");
    let port = srv.port();

    assert!(lock_home.join("desk.server.lock").exists());

    let second = spawn_server(cfg, None).await;
    assert!(second.is_err());

    let (st, ticket_resp, _) =
        http_req(port, token, Method::POST, "/api/auth/ws-ticket", None).await;
    assert_eq!(st, StatusCode::OK);
    let ticket = ticket_resp["ticket"].as_str().expect("ticket").to_string();

    let mut ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws?ticket={ticket}"), None)
        .await
        .expect("ws ticket connect");
    let welcome = ws.next().await.expect("welcome frame").expect("msg");
    let welcome_json: Value = serde_json::from_str(welcome.to_text().expect("text")).expect("json");
    assert_eq!(welcome_json["type"], "hello");
    assert_eq!(welcome_json["protocolVersion"], 1);
    assert_eq!(welcome_json["serverVersion"], "0.2.0-b4");

    let replay_status = connect_ws(&format!("ws://127.0.0.1:{port}/ws?ticket={ticket}"), None)
        .await
        .expect_err("replayed single-use ws ticket must fail");
    assert_eq!(replay_status, StatusCode::UNAUTHORIZED);

    ws.send(Message::Text(
        json!({ "type": "ping", "id": "hb-test-1" })
            .to_string()
            .into(),
    ))
    .await
    .expect("send ping");
    let pong = ws.next().await.expect("pong").expect("msg");
    let pong_json: Value = serde_json::from_str(pong.to_text().expect("text")).expect("json");
    assert_eq!(pong_json["type"], "pong");
    assert_eq!(pong_json["id"], "hb-test-1");

    let (st, proj_resp, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "B4 Proj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(proj_resp["project"]["name"], "B4 Proj");

    let ev_frame = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("ws event timeout")
        .expect("ws event")
        .expect("ws ok");
    let ev_json: Value = serde_json::from_str(ev_frame.to_text().expect("text")).expect("json");
    assert_eq!(ev_json["type"], "events");
    assert_eq!(ev_json["events"][0]["type"], "project.created");
    assert_eq!(
        ev_json["events"][0]["payload"]["project"]["name"],
        "B4 Proj"
    );
    let live_seq = ev_json["events"][0]["seq"].as_i64().expect("event seq");
    assert!(live_seq >= 1);
    let _ = ws.close(None).await;

    let mut catchup_ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), Some(token))
        .await
        .expect("catchup ws");
    let catchup_hello = catchup_ws.next().await.expect("hello").expect("msg");
    let catchup_hello_json: Value =
        serde_json::from_str(catchup_hello.to_text().expect("text")).expect("json");
    assert_eq!(catchup_hello_json["type"], "hello");
    assert_eq!(catchup_hello_json["seq"], live_seq);
    catchup_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "fromSeq": 0 })
                .to_string()
                .into(),
        ))
        .await
        .expect("send subscribe");
    let replay_frame = tokio::time::timeout(Duration::from_secs(2), catchup_ws.next())
        .await
        .expect("catchup timeout")
        .expect("catchup frame")
        .expect("msg");
    let replay_json: Value =
        serde_json::from_str(replay_frame.to_text().expect("text")).expect("json");
    assert_eq!(replay_json["type"], "events");
    assert_eq!(replay_json["events"][0]["seq"], live_seq);
    assert_eq!(replay_json["events"][0]["type"], "project.created");
    let _ = catchup_ws.close(None).await;

    let mut pty_ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws/pty"), Some(token))
        .await
        .expect("pty ws");
    let pty_ready = pty_ws.next().await.expect("pty ready").expect("msg");
    assert!(pty_ready.to_text().expect("txt").contains("pty.ready"));
    pty_ws
        .send(Message::Text(
            json!({ "type": "input", "data": "echo hi" })
                .to_string()
                .into(),
        ))
        .await
        .expect("pty input");
    let pty_out = pty_ws.next().await.expect("pty out").expect("msg");
    assert!(pty_out.to_text().expect("txt").contains("echo hi"));
    let _ = pty_ws.close(None).await;

    let host_rejected = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/browser-host"),
        Some(token),
    )
    .await
    .err();
    assert_eq!(host_rejected, Some(StatusCode::NOT_IMPLEMENTED));
    match connect_ws(&format!("ws://127.0.0.1:{port}/ws/browser"), Some(token)).await {
        Ok(mut browser_ws) => {
            let err_frame = tokio::time::timeout(Duration::from_secs(2), browser_ws.next())
                .await
                .expect("browser ws err timeout")
                .expect("browser ws err frame")
                .expect("ws ok");
            let err_json: Value =
                serde_json::from_str(err_frame.to_text().expect("text")).expect("json");
            assert_eq!(err_json["type"], "error");
            assert_eq!(err_json["code"], "invalid_session_id");
            let _ = browser_ws.close(None).await;
        }
        Err(status) => {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        }
    }

    let (st, bot_resp, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({ "slug": "b4-bot", "displayName": "B4 Bot", "kind": "specialist", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, _) = (
        http_req(
            port,
            token,
            Method::POST,
            &format!("/api/bots/{bot_id}/runs"),
            Some(json!({ "domain": "custom" })),
        )
        .await
        .0,
        (),
    );
    assert_eq!(st, StatusCode::CREATED);

    let (st, _, agui_sse) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/ag-ui/bots/{bot_id}/stream?once=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(agui_sse.contains("event: STATE_SNAPSHOT"));
    assert!(agui_sse.contains("event: bot.run.started"));

    let (st, _, comp_sse) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/computer/stream?once=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(comp_sse.contains("event: status"));

    let (st, _, _) = http_req(
        port,
        "wrong-token",
        Method::POST,
        "/mcp",
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    for proto in ["2025-11-25", "2026-07-28"] {
        let (st, init_resp, _) = http_req(
            port,
            token,
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": proto }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(init_resp["result"]["protocolVersion"], proto);
    }

    let (st, call_resp, _) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "desk.bots.list", "arguments": {} }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(call_resp["result"]["isError"], false);

    let mut runner_ws = connect_ws(&format!("ws://127.0.0.1:{port}/runner"), Some(token))
        .await
        .expect("runner ws");
    runner_ws
        .send(Message::Text(
            json!({
                "type": "welcome",
                "id": "home",
                "runnerId": "r-home-1",
                "backend": "local",
                "isHome": true,
                "version": "0.2.0"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send welcome");
    let w_ack = runner_ws.next().await.expect("w_ack").expect("msg");
    assert!(w_ack.to_text().expect("txt").contains("welcome_ack"));
    runner_ws
        .send(Message::Text(
            json!({ "type": "heartbeat", "runnerId": "r-home-1" })
                .to_string()
                .into(),
        ))
        .await
        .expect("send hb");
    let h_ack = runner_ws.next().await.expect("h_ack").expect("msg");
    assert!(h_ack.to_text().expect("txt").contains("heartbeat_ack"));
    runner_ws
        .send(Message::Text(
            json!({ "type": "ack", "runnerId": "r-home-1", "seq": 42 })
                .to_string()
                .into(),
        ))
        .await
        .expect("send ack");
    let a_ack = runner_ws.next().await.expect("a_ack").expect("msg");
    assert!(a_ack.to_text().expect("txt").contains("ack_recorded"));
    let _ = runner_ws.close(None).await;

    let verify_db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("reopen db");
    let runners = verify_db.list_runners().expect("list runners");
    assert_eq!(runners.len(), 1);
    assert_eq!(runners[0].runner_id.as_deref(), Some("r-home-1"));

    let (st, shutdown_resp, _) =
        http_req(port, token, Method::POST, "/api/shutdown", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(shutdown_resp["ok"], true);
    srv.wait().await.expect("server clean exit");

    assert!(!lock_home.join("desk.server.lock").exists());
    let _ = fs::remove_dir_all(&temp);
}
