#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::header::{ACCEPT, AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN, SET_COOKIE};
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, oneshot};

use af_desk_server::boot_hold::is_boot_hold_blocked_start_path;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::http1::{read_http1_body, read_http1_head, write_buffered_response};
use af_desk_server::routes_wave0::{HostResumeResponse, ResumeHandler};
use af_desk_server::server::spawn_server;

fn test_config(port: u16, host_mode: HostMode) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port,
        token: "wave0-test-token".to_string(),
        version: "0.7.10-test".to_string(),
        host_mode,
        headless_host: true,
        instance_id: "inst-wave0".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
    }
}

struct HttpReply {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

async fn send_http(
    port: u16,
    method: Method,
    path_and_query: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> HttpReply {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to server");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut builder = Request::builder().method(method).uri(path_and_query);
    let mut has_host = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        builder = builder.header(*name, *value);
    }
    if !has_host {
        builder = builder.header(HOST, format!("127.0.0.1:{port}"));
    }

    let payload = body.map(|b| Bytes::from(b.to_vec())).unwrap_or_default();
    let req = builder.body(Full::new(payload)).expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status().as_u16();
    let resp_headers = res.headers().clone();
    let collected = res.into_body().collect().await.expect("collect body").to_bytes();
    HttpReply {
        status,
        headers: resp_headers,
        body: collected.to_vec(),
    }
}

async fn send_raw_http(port: u16, raw: &[u8]) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect raw");
    stream.write_all(raw).await.expect("write raw");
    stream.flush().await.expect("flush raw");
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

fn temp_path(tag: &str, ext: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "af-desk-server-{tag}-{}-{nanos}.{ext}",
        std::process::id()
    ))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[test]
fn boot_hold_matches_all_14_ts_route_patterns() {
    let blocked = [
        "/api/sessions",
        "/api/sessions/",
        "/api/af/start",
        "/api/af/publish",
        "/api/bots/tickets/dispatch",
        "/api/bots/workflows",
        "/api/bots/watches",
        "/api/automations/auto-1/run",
        "/api/sessions/sess-1/fork",
        "/api/sessions/sess-1/handoff",
        "/api/sessions/sess-1/review",
        "/api/sessions/sess-1/side-chat",
        "/api/sessions/sess-1/messages",
        "/api/sessions/sess-1/compact",
        "/api/sessions/sess-1/queue/q-9/send-now",
        "/api/bots/bot-1/runs",
        "/api/bots/bot-1/messages",
        "/api/bots/bot-1/routines/rt-1/run",
        "/api/bots/bot-1/workflows/wf-1/run",
        "/api/bots/bot-1/approvals/ap-1/execute",
        "/api/orchestration/orchestrator",
        "/api/orchestration/orchestrator/messages",
        "/api/orchestration/orchestrator/start-fresh",
        "/api/orchestration/home/project-request",
        "/api/orchestration/projects/proj-1/pm",
        "/api/orchestration/projects/proj-1/pm/messages",
        "/api/orchestration/projects/proj-1/pm/start-fresh",
    ];
    for path in blocked {
        assert!(
            is_boot_hold_blocked_start_path("POST", path),
            "expected POST {path} to be blocked"
        );
        assert!(
            !is_boot_hold_blocked_start_path("GET", path),
            "expected GET {path} not to be blocked"
        );
    }

    let allowed = [
        "/api/health",
        "/api/host/status",
        "/api/host/resume",
        "/api/bots/bot-1/routines/rt-1",
        "/api/sessions/sess-1/diff",
        "/api/orchestration/projects/proj-1/pm/unknown",
    ];
    for path in allowed {
        assert!(
            !is_boot_hold_blocked_start_path("POST", path),
            "expected POST {path} to be allowed"
        );
    }
}

#[test]
fn config_startup_guards_and_token_file() {
    let token_path = temp_path("tok", "txt");
    std::fs::write(&token_path, "file-secret-token\n").expect("write token file");
    let mode_path = temp_path("mode", "txt");
    std::fs::write(&mode_path, "boot-hold\n").expect("write mode file");

    let cfg = Config::from_args(vec![
        "af-desk-server".into(),
        "--port".into(),
        "0".into(),
        "--token-file".into(),
        token_path.display().to_string(),
        "--headless-host".into(),
        "--host-mode-file".into(),
        mode_path.display().to_string(),
        "--allowed-origin".into(),
        "http://localhost:5173".into(),
        "--resume-cmd".into(),
        "true".into(),
    ])
    .expect("parse valid config");
    assert_eq!(cfg.token, "file-secret-token");
    assert_eq!(cfg.host_mode, HostMode::BootHold);
    assert_eq!(cfg.allowed_origins, vec!["http://localhost:5173"]);
    assert_eq!(cfg.resume_cmd.as_deref(), Some("true"));

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token".into(),
            "t".into(),
            "--host-mode".into(),
            "boot-hold".into(),
        ])
        .is_err()
    );
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token".into(),
            "t".into(),
            "--headless-host".into(),
            "--host-mode".into(),
            "quarantine".into(),
        ])
        .is_err()
    );
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token".into(),
            "t".into(),
            "--headless-host".into(),
            "--host-mode".into(),
            "adopting".into(),
        ])
        .is_err()
    );

    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_file(mode_path);
}

#[tokio::test]
async fn auth_csp_redirect_and_security_match_ts() {
    let mut cfg = test_config(0, HostMode::Normal);
    cfg.allowed_origins = vec!["http://localhost:5173".to_string()];
    let server = spawn_server(cfg, None).await.expect("spawn server");
    let port = server.port();

    let reply = send_http(port, Method::GET, "/api/host/status", &[], None).await;
    assert_eq!(reply.status, 401);
    assert_eq!(
        reply.headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("application/json")
    );
    assert!(
        reply
            .headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("frame-ancestors 'none'") && v.contains(&format!("ws://127.0.0.1:{port}")))
    );
    let parsed: Value = serde_json::from_slice(&reply.body).expect("parse 401 json");
    assert_eq!(
        parsed,
        json!({
            "error": {
                "code": "unauthorized",
                "message": "Missing or invalid token"
            }
        })
    );

    let ws_ticket_reply = send_http(port, Method::GET, "/ws?ticket=bogus", &[], None).await;
    assert_eq!(ws_ticket_reply.status, 401);
    assert_eq!(
        serde_json::from_slice::<Value>(&ws_ticket_reply.body).expect("parse ws ticket 401"),
        json!({
            "error": {
                "code": "sign_in_required",
                "message": "Missing or invalid WebSocket ticket."
            }
        })
    );

    let bad_bearer = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), "Bearer wrong-token")],
        None,
    )
    .await;
    assert_eq!(bad_bearer.status, 401);
    assert_eq!(
        serde_json::from_slice::<Value>(&bad_bearer.body).expect("parse json"),
        parsed
    );

    let html_unauth = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(ACCEPT.as_str(), "text/html")],
        None,
    )
    .await;
    assert_eq!(html_unauth.status, 401);
    assert!(
        html_unauth
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .contains("text/html")
    );
    assert!(String::from_utf8_lossy(&html_unauth.body).contains("AgentFlow is locked"));

    let proxy_hdr = send_http(
        port,
        Method::GET,
        "/api/health",
        &[("x-forwarded-for", "1.2.3.4")],
        None,
    )
    .await;
    assert_eq!(proxy_hdr.status, 403);
    assert_eq!(
        String::from_utf8_lossy(&proxy_hdr.body),
        "Forbidden proxy header"
    );
    assert!(proxy_hdr.headers.contains_key("content-security-policy"));

    let bad_host = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(HOST.as_str(), "evil.example:4317")],
        None,
    )
    .await;
    assert_eq!(bad_host.status, 403);
    assert_eq!(String::from_utf8_lossy(&bad_host.body), "Forbidden host");

    let bad_origin = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(ORIGIN.as_str(), "http://evil.example")],
        None,
    )
    .await;
    assert_eq!(bad_origin.status, 403);
    assert_eq!(String::from_utf8_lossy(&bad_origin.body), "Forbidden origin");

    let non_ascii_origin_raw = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://\u{80}evil\r\nConnection: close\r\n\r\n"
    );
    let raw_non_ascii_res = send_raw_http(port, non_ascii_origin_raw.as_bytes()).await;
    assert!(raw_non_ascii_res.starts_with("HTTP/1.1 403"));
    assert!(raw_non_ascii_res.contains("Forbidden origin"));

    let custom_origin = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(ORIGIN.as_str(), "http://localhost:5173")],
        None,
    )
    .await;
    assert_eq!(custom_origin.status, 200);

    let redirect_reply = send_http(
        port,
        Method::GET,
        "/dashboard?foo=bar%20baz&token=wave0-test-token",
        &[],
        None,
    )
    .await;
    assert_eq!(redirect_reply.status, 302);
    assert_eq!(
        redirect_reply.headers.get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/dashboard?foo=bar+baz")
    );
    assert!(
        redirect_reply
            .headers
            .get(SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == format!("codeden_token_{port}=wave0-test-token; Path=/; HttpOnly; SameSite=Strict"))
    );

    let cookie_header = format!("codeden_token_{port}=wave0-test-token");
    let cookie_auth = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(COOKIE.as_str(), cookie_header.as_str())],
        None,
    )
    .await;
    assert_eq!(cookie_auth.status, 200);

    let head_health = send_http(port, Method::HEAD, "/api/health", &[], None).await;
    assert_eq!(head_health.status, 200);
    assert!(head_health.body.is_empty());
    let head_cl: usize = head_health
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .expect("HEAD content-length");
    assert!(head_cl > 0);

    server.shutdown().await;
}

#[tokio::test]
async fn wave0_routes_boot_hold_percent_decode_and_resume_transitions() {
    let hold_server = spawn_server(test_config(0, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold server");
    let hold_port = hold_server.port();

    let encoded_blocked = send_http(
        hold_port,
        Method::POST,
        "/api/%73essions",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(encoded_blocked.status, 409);
    assert_eq!(
        serde_json::from_slice::<Value>(&encoded_blocked.body).expect("parse boot-hold block"),
        json!({
            "error": {
                "code": "host_boot_hold",
                "message": "Host is in boot-hold mode; resume the host before starting new work."
            }
        })
    );

    let no_handler = send_http(
        hold_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(no_handler.status, 500);
    hold_server.shutdown().await;

    let mut failing_cfg = test_config(0, HostMode::BootHold);
    failing_cfg.resume_cmd = Some("echo helper boom >&2; exit 2".to_string());
    let fail_server = spawn_server(failing_cfg, None)
        .await
        .expect("spawn failing resume server");
    let fail_res = send_http(
        fail_server.port(),
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(fail_res.status, 502);
    let fail_json: Value = serde_json::from_slice(&fail_res.body).expect("parse 502");
    assert_eq!(fail_json["error"]["code"], json!("host_resume_failed"));
    fail_server.shutdown().await;

    let hook: ResumeHandler = Arc::new(|| {
        Box::pin(async {
            Ok(HostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: true,
            })
        })
    });
    let hooked_server = spawn_server(test_config(0, HostMode::BootHold), Some(hook))
        .await
        .expect("spawn hooked boot-hold server");
    let hooked_port = hooked_server.port();

    let resume_ok = send_http(
        hooked_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(resume_ok.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&resume_ok.body).expect("parse resume ok"),
        json!({
            "ok": true,
            "mode": "normal",
            "restarting": true
        })
    );

    let status_after = send_http(
        hooked_port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status_after.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&status_after.body).expect("parse status after"),
        json!({
            "mode": "normal",
            "headlessHost": true,
            "canResume": false,
            "instanceId": "inst-wave0"
        })
    );

    let second_resume = send_http(
        hooked_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(second_resume.status, 409);
    assert_eq!(
        serde_json::from_slice::<Value>(&second_resume.body).expect("parse second resume"),
        json!({
            "error": {
                "code": "host_resume_forbidden",
                "message": "Host cannot resume from mode \"normal\""
            }
        })
    );

    hooked_server.shutdown().await;
}

#[derive(Debug)]
struct CapturedUpstreamRequest {
    method: String,
    uri: String,
    auth: Option<String>,
    origin: Option<String>,
    cookie: Option<String>,
    body: String,
}

#[tokio::test]
async fn proxy_cookie_origin_head_sse_ws_and_redacted_shadow_log() {
    let captured: Arc<Mutex<Vec<CapturedUpstreamRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock upstream");
    let upstream_port = upstream_listener.local_addr().expect("upstream addr").port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let captured_clone = Arc::clone(&captured);
    let upstream_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { continue; };
                    let cap = Arc::clone(&captured_clone);
                    tokio::spawn(async move {
                        let mut buf = Vec::with_capacity(4096);
                        let Ok(Some(head)) = read_http1_head(&mut stream, &mut buf).await else { return; };

                        if head.parts.headers.get("upgrade").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
                            cap.lock().await.push(CapturedUpstreamRequest {
                                method: head.parts.method.to_string(),
                                uri: head.parts.uri.to_string(),
                                auth: head.parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                origin: head.parts.headers.get(ORIGIN).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                cookie: head.parts.headers.get(COOKIE).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                body: String::new(),
                            });
                            let _ = stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\nhello-ws").await;
                            let _ = stream.flush().await;
                            let mut ping = [0u8; 7];
                            if stream.read_exact(&mut ping).await.is_ok() {
                                let _ = stream.write_all(&ping).await;
                                let _ = stream.flush().await;
                            }
                            return;
                        }

                        let Ok(body_bytes) = read_http1_body(&mut stream, &mut buf, head.framing, 1024 * 1024, None).await else { return; };
                        cap.lock().await.push(CapturedUpstreamRequest {
                            method: head.parts.method.to_string(),
                            uri: head.parts.uri.to_string(),
                            auth: head.parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            origin: head.parts.headers.get(ORIGIN).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            cookie: head.parts.headers.get(COOKIE).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            body: String::from_utf8_lossy(&body_bytes).into_owned(),
                        });

                        if head.parts.uri.path() == "/api/sse" {
                            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").await;
                            let _ = stream.write_all(b"d\r\ndata: event1\n\r\n").await;
                            let _ = stream.flush().await;
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            let _ = stream.write_all(b"d\r\ndata: event2\n\r\n0\r\n\r\n").await;
                            let _ = stream.flush().await;
                            return;
                        }

                        if head.parts.method == Method::HEAD {
                            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 42\r\nConnection: close\r\n\r\n").await;
                            let _ = stream.flush().await;
                            return;
                        }

                        let encoded = serde_json::to_vec(&json!({ "proxied": true })).unwrap();
                        let resp = Response::builder()
                            .status(StatusCode::CREATED)
                            .header(CONTENT_TYPE, "application/json")
                            .header(SET_COOKIE, format!("codeden_token_{upstream_port}=new-tok; Path=/; HttpOnly"))
                            .body(Full::new(Bytes::from(encoded)))
                            .unwrap();
                        let _ = write_buffered_response(&mut stream, resp, false, false).await;
                    });
                }
            }
        }
    });

    let shadow_path = temp_path("shadow", "jsonl");
    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    cfg.shadow_log = Some(shadow_path.clone());

    let server = spawn_server(cfg, None).await.expect("spawn proxy server");
    let port = server.port();

    let unauth_reply = send_http(port, Method::GET, "/api/bots/status", &[], None).await;
    assert_eq!(unauth_reply.status, 401);

    let rust_origin = format!("http://127.0.0.1:{port}");
    let rust_cookie = format!("codeden_token_{port}=wave0-test-token; other=1");
    let payload = b"{\"password\":\"top-secret-pw\"}";
    let proxy_reply = send_http(
        port,
        Method::POST,
        "/api/bots/status?limit=5&ticket=ws-sec&password=pw-sec",
        &[
            (ORIGIN.as_str(), rust_origin.as_str()),
            (COOKIE.as_str(), rust_cookie.as_str()),
            ("x-api-key", "super-secret-api-key"),
            ("x-trace-id", "trace-42"),
            (CONTENT_TYPE.as_str(), "application/json"),
        ],
        Some(payload),
    )
    .await;

    assert_eq!(proxy_reply.status, 201);
    assert_eq!(
        proxy_reply.headers.get(SET_COOKIE).and_then(|v| v.to_str().ok()),
        Some(format!("codeden_token_{port}=new-tok; Path=/; HttpOnly").as_str())
    );

    let head_proxy = send_http(
        port,
        Method::HEAD,
        "/api/bots/status",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(head_proxy.status, 200);
    assert_eq!(
        head_proxy.headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()),
        Some("42")
    );

    let sse_reply = send_http(
        port,
        Method::GET,
        "/api/sse",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(sse_reply.status, 200);
    assert_eq!(
        String::from_utf8_lossy(&sse_reply.body),
        "data: event1\ndata: event2\n"
    );

    let mut ws_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws");
    let ws_req = format!(
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {rust_origin}\r\nCookie: codeden_token_{port}=wave0-test-token\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws_stream.write_all(ws_req.as_bytes()).await.expect("write ws req");
    ws_stream.flush().await.expect("flush ws req");
    let mut ws_buf = Vec::new();
    let mut tmp = [0u8; 256];
    let expected_prefix = b"hello-ws";
    loop {
        let m = ws_stream.read(&mut tmp).await.expect("read ws handshake");
        assert!(m > 0, "unexpected eof during ws handshake");
        ws_buf.extend_from_slice(&tmp[..m]);
        if let Some(pos) = ws_buf.windows(4).position(|w| w == b"\r\n\r\n")
            && ws_buf.len() >= pos + 4 + expected_prefix.len()
        {
            break;
        }
    }
    let ws_head_text = String::from_utf8_lossy(&ws_buf);
    assert!(ws_head_text.starts_with("HTTP/1.1 101"));
    assert!(ws_head_text.contains("hello-ws"));
    ws_stream.write_all(b"ping-ok").await.expect("write ws data");
    ws_stream.flush().await.expect("flush ws data");
    let mut echo = [0u8; 7];
    ws_stream.read_exact(&mut echo).await.expect("read ws echo");
    assert_eq!(&echo, b"ping-ok");
    drop(ws_stream);

    let rec = captured.lock().await;
    assert_eq!(rec[0].method, "POST");
    assert!(rec[0].auth.is_none());
    assert_eq!(rec[0].body, "{\"password\":\"top-secret-pw\"}");
    assert_eq!(rec[0].origin.as_deref(), Some(format!("http://127.0.0.1:{upstream_port}").as_str()));
    assert_eq!(rec[0].cookie.as_deref(), Some(format!("codeden_token_{upstream_port}=wave0-test-token; other=1").as_str()));
    assert_eq!(rec.last().expect("ws record").uri, "/ws");
    assert_eq!(rec.last().expect("ws record").cookie.as_deref(), Some(format!("codeden_token_{upstream_port}=wave0-test-token").as_str()));
    drop(rec);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&shadow_path)
            .expect("shadow metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let raw_log = std::fs::read_to_string(&shadow_path).expect("read shadow log");
    assert!(!raw_log.contains("wave0-test-token"));
    assert!(!raw_log.contains("top-secret-pw"));
    assert!(!raw_log.contains("super-secret-api-key"));
    assert!(!raw_log.contains("ws-sec"));
    assert!(!raw_log.contains("pw-sec"));
    let lines: Vec<&str> = raw_log.lines().collect();
    assert_eq!(lines.len(), 4);
    let first: Value = serde_json::from_str(lines[0]).expect("parse first shadow log");
    assert_eq!(first["method"], json!("POST"));
    assert_eq!(first["path"], json!("/api/bots/status?limit=5&ticket=[REDACTED]&password=[REDACTED]"));
    assert_eq!(first["headers"]["cookie"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-api-key"], json!("[REDACTED]"));
    assert_eq!(first["bodySha256"], json!(sha256_hex(payload)));
    assert_eq!(first["bodyBytes"], json!(payload.len()));
    assert!(first.get("body").is_none());

    let _ = std::fs::remove_file(&shadow_path);
    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn body_limits_after_auth_and_http1_framing_guards() {
    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let big_payload = vec![b'a'; 1_048_577];
    let unauth_big = send_http(port, Method::POST, "/api/bots/status", &[], Some(&big_payload)).await;
    assert_eq!(unauth_big.status, 401);

    let auth_big = send_http(
        port,
        Method::POST,
        "/api/bots/status",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        Some(&big_payload),
    )
    .await;
    assert_eq!(auth_big.status, 413);
    assert_eq!(
        serde_json::from_slice::<Value>(&auth_big.body).expect("parse 413"),
        json!({
            "error": {
                "code": "payload_too_large",
                "message": "Request body exceeds maximum size of 1048576 bytes"
            }
        })
    );

    let session_attachment_ok = send_http(
        port,
        Method::POST,
        "/api/sessions",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        Some(&big_payload),
    )
    .await;
    assert_eq!(session_attachment_ok.status, 404);

    let smuggle_raw = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer wave0-test-token\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n"
    );
    let smuggle_res = send_raw_http(port, smuggle_raw.as_bytes()).await;
    assert!(smuggle_res.starts_with("HTTP/1.1 400"));

    let bad_te_raw = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer wave0-test-token\r\nTransfer-Encoding: gzip\r\nConnection: close\r\n\r\n"
    );
    let bad_te_res = send_raw_http(port, bad_te_raw.as_bytes()).await;
    assert!(bad_te_res.starts_with("HTTP/1.1 501"));

    server.shutdown().await;
}

#[tokio::test]
async fn cli_prints_ready_json_and_resumes_from_boot_hold() {
    let token_path = temp_path("cli-tok", "txt");
    std::fs::write(&token_path, "cli-secret-token\n").expect("write token file");
    let mode_path = temp_path("cli-mode", "txt");
    std::fs::write(&mode_path, "boot-hold\n").expect("write mode file");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = Command::new(bin)
        .args([
            "--port",
            "0",
            "--host",
            "127.0.0.1",
            "--token-file",
            token_path.to_str().unwrap(),
            "--version",
            "0.7.10-cli",
            "--headless-host",
            "--host-mode-file",
            mode_path.to_str().unwrap(),
            "--instance-id",
            "cli-inst-1",
            "--resume-cmd",
            "true",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server binary");

    let stdout = child.stdout.take().expect("capture stdout");
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader
        .read_line(&mut ready_line)
        .expect("read ready line from stdout");

    let ready_json: Value = serde_json::from_str(ready_line.trim()).expect("parse ready json");
    let bound_port = ready_json["port"].as_u64().expect("port number") as u16;
    assert_eq!(ready_json["ready"], json!(true));
    assert_eq!(
        ready_json["url"],
        json!(format!("http://127.0.0.1:{bound_port}"))
    );

    let health_reply = send_http(bound_port, Method::GET, "/api/health", &[], None).await;
    assert_eq!(health_reply.status, 200);
    let health: Value = serde_json::from_slice(&health_reply.body).expect("parse cli health");
    assert_eq!(health["hostMode"], json!("boot-hold"));
    assert_eq!(health["version"], json!("0.7.10-cli"));

    let resume_reply = send_http(
        bound_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer cli-secret-token")],
        None,
    )
    .await;
    assert_eq!(resume_reply.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&resume_reply.body).expect("parse cli resume"),
        json!({
            "ok": true,
            "mode": "normal",
            "restarting": true
        })
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_file(mode_path);
}
