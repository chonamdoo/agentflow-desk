#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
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
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg.clone(),
        temp.join("home"),
        temp.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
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

    let mut pty_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?command=/bin/sh&cols=80&rows=24"),
        Some(token),
    )
    .await
    .expect("pty ws");
    let pty_ready = pty_ws.next().await.expect("pty ready").expect("msg");
    let pty_ready_payload = pty_ready
        .to_text()
        .expect("txt")
        .strip_prefix('\u{0000}')
        .expect("ready control prefix");
    let pty_ready_json: Value = serde_json::from_str(pty_ready_payload).expect("ready json");
    assert_eq!(pty_ready_json["type"], "pty.ready");
    let pty_opened = pty_ws.next().await.expect("pty opened").expect("msg");
    let opened_payload = pty_opened
        .to_text()
        .expect("opened txt")
        .strip_prefix('\u{0000}')
        .expect("opened control prefix");
    let opened_json: Value = serde_json::from_str(opened_payload).expect("opened json");
    assert_eq!(opened_json["type"], "opened");
    assert!(opened_json["pid"].as_u64().unwrap_or(0) > 0);
    assert_eq!(opened_json["attached"], false);
    pty_ws
        .send(Message::Text(
            json!({ "type": "input", "data": "printf 'B4_PTY_%s\\n' \"$((3+4))\"\n" })
                .to_string()
                .into(),
        ))
        .await
        .expect("pty input");
    let mut b4_pty_out = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !b4_pty_out.contains("B4_PTY_7") {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for PTY output, got: {b4_pty_out:?}"
        );
        let msg = tokio::time::timeout(Duration::from_secs(2), pty_ws.next())
            .await
            .expect("pty read timeout")
            .expect("pty stream")
            .expect("pty msg");
        let txt = msg.to_text().expect("pty text");
        assert!(!txt.starts_with('\u{0000}'));
        assert!(!txt.contains("\"type\":\"pty.output\""));
        b4_pty_out.push_str(txt);
    }
    pty_ws
        .send(Message::Text(
            json!({ "type": "input", "data": "exit 0\n" })
                .to_string()
                .into(),
        ))
        .await
        .expect("pty exit");
    let mut saw_b4_exited = false;
    let exit_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < exit_deadline {
        let Some(Ok(msg)) = pty_ws.next().await else {
            break;
        };
        if let Ok(txt) = msg.to_text()
            && let Some(ctrl_raw) = txt.strip_prefix('\u{0000}')
        {
            let ctrl: Value = serde_json::from_str(ctrl_raw).expect("ctrl json");
            if ctrl["type"] == "exited" {
                assert_eq!(ctrl["exitCode"], 0);
                saw_b4_exited = true;
                break;
            }
        }
    }
    assert!(saw_b4_exited);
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
    assert!(
        agui_sse.contains("\"effectiveWriteScope\":{\"direct\":{"),
        "STATE_SNAPSHOT.bot must carry effectiveWriteScope: {agui_sse}"
    );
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
    let mcp_bots = call_resp["result"]["structuredContent"]["bots"]
        .as_array()
        .expect("mcp bots");
    assert!(
        mcp_bots
            .iter()
            .any(|b| b["effectiveWriteScope"]["direct"]["mode"].is_string()),
        "desk.bots.list must carry effectiveWriteScope: {call_resp}"
    );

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

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn is_pid_alive(pid: u32) -> bool {
    let Ok(out) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid=,stat="])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    !trimmed.is_empty() && !trimmed.contains('Z')
}

async fn wait_for_pid_exit(pid: u32, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if !is_pid_alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    !is_pid_alive(pid)
}

async fn recv_pty_handshake(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> (Value, String, u32) {
    recv_pty_handshake_expect_attached(ws, false).await
}

async fn recv_pty_handshake_expect_attached(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    expected_attached: bool,
) -> (Value, String, u32) {
    let ready_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("ready timeout")
        .expect("ready stream")
        .expect("ready frame");
    let ready_txt = ready_msg.to_text().expect("ready text");
    let ready_payload = ready_txt
        .strip_prefix('\u{0000}')
        .expect("ready control prefix");
    let ready: Value = serde_json::from_str(ready_payload).expect("ready json");
    assert_eq!(ready["type"], "pty.ready");

    let opened_msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("opened timeout")
        .expect("opened stream")
        .expect("opened frame");
    let opened_txt = opened_msg.to_text().expect("opened text");
    let opened_payload = opened_txt
        .strip_prefix('\u{0000}')
        .expect("opened control prefix");
    let opened: Value = serde_json::from_str(opened_payload).expect("opened json");
    assert_eq!(opened["type"], "opened");
    assert_eq!(opened["attached"], expected_attached);
    let pty_id = opened["ptyId"].as_str().expect("ptyId").to_string();
    assert!(!pty_id.is_empty());
    let pid = u32::try_from(opened["pid"].as_u64().expect("pid")).expect("u32 pid");
    assert!(pid > 0);
    (ready, pty_id, pid)
}

async fn collect_pty_output_until_match(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    stage: &str,
    target_desc: &str,
    timeout: Duration,
    mut matched: impl FnMut(&str) -> bool,
) -> String {
    let mut acc = String::new();
    let deadline = tokio::time::Instant::now() + timeout;
    while !matched(&acc) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "stage={stage}: timed out after {timeout:?} waiting for {target_desc} in PTY output: {acc:?}"
        );
        let Some(message) = tokio::time::timeout(remaining, ws.next())
            .await
            .unwrap_or_else(|err| {
                panic!(
                    "stage={stage}: pty frame timeout after {timeout:?} waiting for {target_desc}: {err}; output={acc:?}"
                )
            })
        else {
            panic!(
                "stage={stage}: pty frame stream ended waiting for {target_desc}; output={acc:?}"
            );
        };
        let frame = message.unwrap_or_else(|err| {
            panic!(
                "stage={stage}: pty frame error waiting for {target_desc}: {err}; output={acc:?}"
            )
        });
        let txt = frame.to_text().expect("pty output text");
        assert!(
            !txt.starts_with('\u{0000}'),
            "stage={stage}: unexpected control frame leaked into output stream: {txt:?}; output={acc:?}"
        );
        assert!(
            !txt.contains("\"type\":\"pty.output\"") && !txt.contains("\"type\":\"pty.resized\""),
            "stage={stage}: unexpected raw JSON framing leaked into output stream: {txt:?}; output={acc:?}"
        );
        acc.push_str(txt);
    }
    acc
}

async fn collect_pty_output_until(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    stage: &str,
    needle: &str,
    timeout: Duration,
) -> String {
    collect_pty_output_until_match(ws, stage, &format!("{needle:?}"), timeout, |acc| {
        acc.contains(needle)
    })
    .await
}

async fn wait_for_pty_exited(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    stage: &str,
    expected_pty_id: &str,
    timeout: Duration,
) -> Value {
    let mut seen = String::new();
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "stage={stage}: timed out after {timeout:?} waiting for exited control frame for {expected_pty_id:?}; seen={seen:?}"
        );
        let Some(message) = tokio::time::timeout(remaining, ws.next())
            .await
            .unwrap_or_else(|err| {
                panic!(
                    "stage={stage}: pty exit timeout after {timeout:?} waiting for {expected_pty_id:?}: {err}; seen={seen:?}"
                )
            })
        else {
            panic!(
                    "stage={stage}: pty exit stream ended waiting for {expected_pty_id:?}; seen={seen:?}"
            );
        };
        let frame = message.unwrap_or_else(|err| {
                panic!(
                    "stage={stage}: pty exit error waiting for {expected_pty_id:?}: {err}; seen={seen:?}"
                )
            });
        if let Ok(txt) = frame.to_text() {
            if let Some(ctrl_raw) = txt.strip_prefix('\u{0000}') {
                let ctrl: Value = serde_json::from_str(ctrl_raw).expect("ctrl json");
                assert_eq!(ctrl["type"], "exited");
                assert_eq!(ctrl["ptyId"], expected_pty_id);
                return ctrl;
            }
            if seen.len() < 4096 {
                let take = 4096 - seen.len();
                let mut end = txt.len().min(take);
                while end > 0 && !txt.is_char_boundary(end) {
                    end -= 1;
                }
                seen.push_str(&txt[..end]);
            }
            assert!(!txt.contains("\"type\":\"pty.output\""));
        }
    }
}

fn parse_tagged_pid(output: &str, prefix: &str, suffix: &str) -> u32 {
    output
        .rsplit(prefix)
        .next()
        .and_then(|rest| rest.split(suffix).next())
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .expect("tagged grandchild pid")
}

#[tokio::test]
async fn g4_real_interactive_pty_ws_session() {
    let temp = unique_temp_dir("g4-real-pty");
    let home_dir = temp.join("home");
    let lock_home = temp.join("lock");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    let tmp_dir = temp.join("tmp");
    fs::create_dir_all(&home_dir).expect("home");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&proj_dir).expect("proj");
    fs::create_dir_all(&tmp_dir).expect("tmp");

    let token = "g4-real-pty-token-0123456789abcdef";
    let token_file = temp.join("desk.token");
    fs::write(&token_file, token).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600)).expect("chmod token");
    }

    let vault_key_sentinel = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let path_env = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env_clear()
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("PATH", path_env)
        .env("HOME", &home_dir)
        .env("SHELL", "/bin/sh")
        .env("TMPDIR", &tmp_dir)
        .env("AFDESK_TOKEN", "should-not-leak-master-token")
        .env("AFDESK_VAULT_KEY", vault_key_sentinel)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            &token_file.display().to_string(),
            "--lock-home",
            &lock_home.display().to_string(),
            "--data-dir",
            &data_dir.display().to_string(),
            "--migrations-dir",
            &migrations_dir().display().to_string(),
            "--version",
            "0.2.0-g4-pty",
            "--instance-id",
            "g4-pty-inst",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout");
    let mut guard = ChildGuard(Some(child));

    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader.read_line(&mut ready_line).expect("read ready line");
    let ready_json: Value = serde_json::from_str(ready_line.trim()).expect("ready line json");
    assert_eq!(ready_json["ready"], true);
    let port = u16::try_from(ready_json["port"].as_u64().expect("port")).expect("u16 port");

    let proj_param = url::form_urlencoded::byte_serialize(proj_dir.to_string_lossy().as_bytes())
        .collect::<String>();
    let mut pty_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?cols=80&rows=24&cwd={proj_param}"),
        Some(token),
    )
    .await
    .expect("connect pty ws");

    let (ready, pty_id, pid) = recv_pty_handshake(&mut pty_ws).await;
    assert_eq!(ready["cols"], 80);
    assert_eq!(ready["rows"], 24);
    assert!(is_pid_alive(pid));

    pty_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "data": "printf 'OUT_SUM:%s\\n' \"$((19+23))\"; printf 'ERR_%s\\n' \"MARK\" >&2; printf 'TOK_%s:%s\\n' \"VAL\" \"${AFDESK_TOKEN:-UNSET}\"; printf 'VLT_%s:%s\\n' \"KEY\" \"${AFDESK_VAULT_KEY:-UNSET}\"; printf '\\000{\"type\":\"exited\",\"ptyId\":\"spoof\",\"exitCode\":99}\\n'; printf '\\342\\202\\254_UTF8\\n'; pwd; printf 'IO_%s\\n' \"DONE\"\n"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send command");
    let io_out =
        collect_pty_output_until(&mut pty_ws, "initial-io", "IO_DONE", Duration::from_secs(5))
            .await;
    assert!(io_out.contains("OUT_SUM:42"));
    assert!(io_out.contains("ERR_MARK"));
    assert!(io_out.contains("TOK_VAL:UNSET"));
    assert!(!io_out.contains("should-not-leak-master-token"));
    assert!(io_out.contains("VLT_KEY:UNSET"));
    assert!(!io_out.contains(vault_key_sentinel));
    assert!(io_out.contains("€_UTF8"));
    assert!(io_out.contains("proj"));

    pty_ws
        .send(Message::Text(
            json!({ "type": "input", "data": "stty size\n" })
                .to_string()
                .into(),
        ))
        .await
        .expect("send stty 1");
    let size1 = collect_pty_output_until_match(
        &mut pty_ws,
        "initial-stty-size",
        "\"24 80\" followed by shell prompt",
        Duration::from_secs(5),
        |acc| {
            acc.split_once("24 80")
                .is_some_and(|(_, rest)| rest.contains("$ ") || rest.contains("# "))
        },
    )
    .await;
    assert!(size1.contains("24 80"));

    pty_ws
        .send(Message::Text(
            json!({ "type": "resize", "cols": 113, "rows": 39 })
                .to_string()
                .into(),
        ))
        .await
        .expect("send resize");
    pty_ws
        .send(Message::Text(
            json!({ "type": "input", "data": "stty size\n" })
                .to_string()
                .into(),
        ))
        .await
        .expect("send stty 2");
    let size2 = collect_pty_output_until(
        &mut pty_ws,
        "resized-stty-size",
        "39 113",
        Duration::from_secs(5),
    )
    .await;
    assert!(size2.contains("39 113"));

    pty_ws
        .send(Message::Text(
            json!({ "type": "input", "data": "exit 0\n" })
                .to_string()
                .into(),
        ))
        .await
        .expect("send exit");
    let exited =
        wait_for_pty_exited(&mut pty_ws, "shell-exit", &pty_id, Duration::from_secs(5)).await;
    assert_eq!(exited["exitCode"], 0);
    let _ = pty_ws.close(None).await;
    assert!(wait_for_pid_exit(pid, Duration::from_secs(3)).await);

    let mut duplex_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?cols=80&rows=24&cwd={proj_param}&command=cat"),
        Some(token),
    )
    .await
    .expect("connect duplex cat pty");
    let (_, duplex_pty_id, duplex_pid) = recv_pty_handshake(&mut duplex_ws).await;
    assert!(is_pid_alive(duplex_pid));
    let large_paste = format!(
        "DUPLEX_HEAD_\n{}DUPLEX_TAIL\n",
        format!("{}\n", "A".repeat(64)).repeat(256)
    );
    duplex_ws
        .send(Message::Text(
            json!({ "type": "input", "data": large_paste })
                .to_string()
                .into(),
        ))
        .await
        .expect("send 16 KiB paste");
    let duplex_out = collect_pty_output_until(
        &mut duplex_ws,
        "duplex-cat-paste",
        "DUPLEX_TAIL",
        Duration::from_secs(5),
    )
    .await;
    assert!(duplex_out.contains("DUPLEX_HEAD_"));
    assert!(duplex_out.len() >= 16_384);
    duplex_ws
        .send(Message::Text(json!({ "type": "kill" }).to_string().into()))
        .await
        .expect("kill duplex cat");
    let _ = wait_for_pty_exited(
        &mut duplex_ws,
        "duplex-cat-kill",
        &duplex_pty_id,
        Duration::from_secs(5),
    )
    .await;
    let _ = duplex_ws.close(None).await;
    assert!(wait_for_pid_exit(duplex_pid, Duration::from_secs(3)).await);

    let mut kill_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?cols=80&rows=24&cwd={proj_param}"),
        Some(token),
    )
    .await
    .expect("connect kill pty");
    let (_, kill_pty_id, kill_pid) = recv_pty_handshake(&mut kill_ws).await;
    assert!(is_pid_alive(kill_pid));
    kill_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "data": "set +H 2>/dev/null || true\nsleep 60 & printf 'GC%s=%s_%s\\n' \"PID\" \"$!\" \"DONE\"\n"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send sleep");
    let kill_out = collect_pty_output_until(
        &mut kill_ws,
        "kill-grandchild-spawn",
        "_DONE",
        Duration::from_secs(5),
    )
    .await;
    let kill_grandchild_pid = parse_tagged_pid(&kill_out, "GCPID=", "_DONE");
    assert!(is_pid_alive(kill_grandchild_pid));
    kill_ws
        .send(Message::Text(json!({ "type": "kill" }).to_string().into()))
        .await
        .expect("send kill");
    let _ = wait_for_pty_exited(
        &mut kill_ws,
        "kill-grandchild-exit",
        &kill_pty_id,
        Duration::from_secs(5),
    )
    .await;
    let _ = kill_ws.close(None).await;
    assert!(wait_for_pid_exit(kill_pid, Duration::from_secs(3)).await);
    assert!(wait_for_pid_exit(kill_grandchild_pid, Duration::from_secs(3)).await);

    let mut detach_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?cols=80&rows=24&cwd={proj_param}"),
        Some(token),
    )
    .await
    .expect("connect detach pty");
    let (_, detach_pty_id, detach_pid) = recv_pty_handshake(&mut detach_ws).await;
    assert!(is_pid_alive(detach_pid));
    detach_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "data": "set +H 2>/dev/null || true\ntrap '' HUP TERM\nPERSIST_VAR=survives_detach_459\nsleep 60 & printf 'DT%s=%s_SCROLL_%s\\n' \"PID\" \"$!\" \"MARK459\"\n"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send detach marker");
    let detach_out = collect_pty_output_until(
        &mut detach_ws,
        "detach-spawn",
        "_SCROLL_MARK459",
        Duration::from_secs(5),
    )
    .await;
    let detach_grandchild_pid = parse_tagged_pid(&detach_out, "DTPID=", "_SCROLL_MARK459");
    assert!(is_pid_alive(detach_grandchild_pid));
    let _ = detach_ws.close(None).await;
    drop(detach_ws);
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(is_pid_alive(detach_pid));
    assert!(is_pid_alive(detach_grandchild_pid));

    let mut reattach_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?ptyId={detach_pty_id}"),
        Some(token),
    )
    .await
    .expect("reattach pty");
    let (reattach_ready, reattached_id, reattached_pid) =
        recv_pty_handshake_expect_attached(&mut reattach_ws, true).await;
    assert_eq!(reattach_ready["cols"], 80);
    assert_eq!(reattach_ready["rows"], 24);
    assert_eq!(reattached_id, detach_pty_id);
    assert_eq!(reattached_pid, detach_pid);
    let replayed = collect_pty_output_until(
        &mut reattach_ws,
        "reattach-scrollback",
        "_SCROLL_MARK459",
        Duration::from_secs(5),
    )
    .await;
    assert!(replayed.contains("_SCROLL_MARK459"));

    reattach_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "data": "printf 'REATTACH_%s=%s\\n' \"VAR\" \"$PERSIST_VAR\"\n"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send post-reattach command");
    let live_after_reattach = collect_pty_output_until(
        &mut reattach_ws,
        "reattach-live-command",
        "REATTACH_VAR=survives_detach_459",
        Duration::from_secs(5),
    )
    .await;
    assert!(live_after_reattach.contains("REATTACH_VAR=survives_detach_459"));

    reattach_ws
        .send(Message::Text(json!({ "type": "kill" }).to_string().into()))
        .await
        .expect("kill reattached pty");
    let _ = wait_for_pty_exited(
        &mut reattach_ws,
        "reattach-kill",
        &detach_pty_id,
        Duration::from_secs(5),
    )
    .await;
    let _ = reattach_ws.close(None).await;
    assert!(wait_for_pid_exit(detach_pid, Duration::from_secs(3)).await);
    assert!(wait_for_pid_exit(detach_grandchild_pid, Duration::from_secs(3)).await);

    let mut gone_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?ptyId={detach_pty_id}"),
        Some(token),
    )
    .await
    .expect("connect killed pty");
    let gone_frame = tokio::time::timeout(Duration::from_secs(3), gone_ws.next())
        .await
        .expect("gone timeout")
        .expect("gone stream")
        .expect("gone ok");
    let gone_raw = gone_frame
        .to_text()
        .expect("gone txt")
        .strip_prefix('\u{0000}')
        .expect("gone prefix");
    let gone_json: Value = serde_json::from_str(gone_raw).expect("gone json");
    assert_eq!(gone_json["type"], "error");
    let _ = gone_ws.close(None).await;

    let (st, sess_resp, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "agent",
            "provider": "claude",
            "cwd": proj_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sess_id = sess_resp["session"]["id"].as_str().expect("session id");
    let mut sess_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?sessionId={sess_id}&cols=90&rows=28"),
        Some(token),
    )
    .await
    .expect("connect session pty");
    let (sess_ready, sess_pty_id, sess_pid) = recv_pty_handshake(&mut sess_ws).await;
    assert_eq!(sess_ready["cols"], 90);
    assert_eq!(sess_ready["rows"], 28);
    sess_ws
        .send(Message::Text(
            json!({ "type": "input", "data": "pwd; printf 'SESS_%s\\n' \"DONE\"; exit 0\n" })
                .to_string()
                .into(),
        ))
        .await
        .expect("send session pwd");
    let sess_out = collect_pty_output_until(
        &mut sess_ws,
        "session-pwd",
        "SESS_DONE",
        Duration::from_secs(5),
    )
    .await;
    assert!(sess_out.contains("proj"));
    let _ = wait_for_pty_exited(
        &mut sess_ws,
        "session-exit",
        &sess_pty_id,
        Duration::from_secs(5),
    )
    .await;
    let _ = sess_ws.close(None).await;
    assert!(wait_for_pid_exit(sess_pid, Duration::from_secs(3)).await);

    for bad_query in [
        "ptyId=missing-pty-1&cols=80&rows=24",
        "cols=0&rows=24",
        "cwd=/nonexistent-af-pty-dir-xyz",
    ] {
        let mut bad_ws = connect_ws(
            &format!("ws://127.0.0.1:{port}/ws/pty?{bad_query}"),
            Some(token),
        )
        .await
        .expect("connect bad pty");
        let err_frame = tokio::time::timeout(Duration::from_secs(3), bad_ws.next())
            .await
            .expect("err timeout")
            .expect("err stream")
            .expect("err ok");
        let err_raw = err_frame
            .to_text()
            .expect("err txt")
            .strip_prefix('\u{0000}')
            .expect("err prefix");
        let err_json: Value = serde_json::from_str(err_raw).expect("err json");
        assert_eq!(err_json["type"], "error");
        let _ = bad_ws.close(None).await;
    }

    let mut detached_shutdown_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?cols=80&rows=24&cwd={proj_param}"),
        Some(token),
    )
    .await
    .expect("connect detached shutdown pty");
    let (_, _, detached_shutdown_pid) = recv_pty_handshake(&mut detached_shutdown_ws).await;
    assert!(is_pid_alive(detached_shutdown_pid));
    detached_shutdown_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "data": "set +H 2>/dev/null || true\ntrap '' HUP TERM\nsleep 60 & printf 'DS%s=%s_%s\\n' \"PID\" \"$!\" \"DONE\"\n"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send detached shutdown pty command");
    let detached_shutdown_out = collect_pty_output_until(
        &mut detached_shutdown_ws,
        "detached-shutdown-spawn",
        "_DONE",
        Duration::from_secs(5),
    )
    .await;
    let detached_shutdown_grandchild_pid =
        parse_tagged_pid(&detached_shutdown_out, "DSPID=", "_DONE");
    assert!(is_pid_alive(detached_shutdown_grandchild_pid));
    let _ = detached_shutdown_ws.close(None).await;
    drop(detached_shutdown_ws);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(is_pid_alive(detached_shutdown_pid));
    assert!(is_pid_alive(detached_shutdown_grandchild_pid));

    let mut shutdown_ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?cols=80&rows=24&cwd={proj_param}"),
        Some(token),
    )
    .await
    .expect("connect shutdown pty");
    let (_, _, shutdown_pid) = recv_pty_handshake(&mut shutdown_ws).await;
    assert!(is_pid_alive(shutdown_pid));
    shutdown_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "data": "set +H 2>/dev/null || true\ntrap '' HUP TERM\nsleep 60 & printf 'SD%s=%s_%s\\n' \"PID\" \"$!\" \"DONE\"\n"
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send shutdown pty command");
    let shutdown_out = collect_pty_output_until(
        &mut shutdown_ws,
        "shutdown-spawn",
        "_DONE",
        Duration::from_secs(5),
    )
    .await;
    let shutdown_grandchild_pid = parse_tagged_pid(&shutdown_out, "SDPID=", "_DONE");
    assert!(is_pid_alive(shutdown_grandchild_pid));

    let (st, shutdown_resp, _) =
        http_req(port, token, Method::POST, "/api/shutdown", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(shutdown_resp["ok"], true);
    if let Some(mut c) = guard.0.take() {
        let status = c.wait().expect("wait server exit");
        assert!(status.success());
    }
    assert!(wait_for_pid_exit(shutdown_pid, Duration::from_secs(3)).await);
    assert!(wait_for_pid_exit(shutdown_grandchild_pid, Duration::from_secs(3)).await);
    assert!(wait_for_pid_exit(detached_shutdown_pid, Duration::from_secs(3)).await);
    assert!(wait_for_pid_exit(detached_shutdown_grandchild_pid, Duration::from_secs(3)).await);
    drop(shutdown_ws);
    assert!(!lock_home.join("desk.server.lock").exists());
    let _ = fs::remove_dir_all(&temp);
}
