use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, COOKIE, HOST, ORIGIN};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, oneshot};

use af_desk_server::boot_hold::is_boot_hold_blocked_start_path;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_wave0::{HostResumeResponse, ResumeHandler};
use af_desk_server::server::{serve_http1_connection, spawn_server};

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
    }
}

async fn send_http(
    port: u16,
    method: Method,
    path_and_query: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> (u16, Option<String>, Vec<u8>) {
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

    let payload = body.map(|b| Bytes::from(b.as_bytes().to_vec())).unwrap_or_default();
    let req = builder.body(Full::new(payload)).expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status().as_u16();
    let content_type = res
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let collected = res.into_body().collect().await.expect("collect body").to_bytes();
    (status, content_type, collected.to_vec())
}

fn temp_jsonl_path(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "af-desk-server-{tag}-{}-{nanos}.jsonl",
        std::process::id()
    ))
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

#[tokio::test]
async fn auth_and_security_match_ts_byte_for_byte() {
    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let (status, ct, body) = send_http(port, Method::GET, "/api/host/status", &[], None).await;
    assert_eq!(status, 401);
    assert_eq!(ct.as_deref(), Some("application/json"));
    let parsed: Value = serde_json::from_slice(&body).expect("parse 401 json");
    assert_eq!(
        parsed,
        json!({
            "error": {
                "code": "unauthorized",
                "message": "Missing or invalid token"
            }
        })
    );

    let (status_bad_bearer, _, body_bad_bearer) = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), "Bearer wrong-token")],
        None,
    )
    .await;
    assert_eq!(status_bad_bearer, 401);
    assert_eq!(
        serde_json::from_slice::<Value>(&body_bad_bearer).expect("parse json"),
        parsed
    );

    let (status_html, ct_html, body_html) = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(ACCEPT.as_str(), "text/html")],
        None,
    )
    .await;
    assert_eq!(status_html, 401);
    assert!(ct_html.as_deref().unwrap_or("").contains("text/html"));
    assert!(String::from_utf8_lossy(&body_html).contains("AgentFlow is locked"));

    let (status_proxy_hdr, _, body_proxy_hdr) = send_http(
        port,
        Method::GET,
        "/api/health",
        &[("x-forwarded-for", "1.2.3.4")],
        None,
    )
    .await;
    assert_eq!(status_proxy_hdr, 403);
    assert_eq!(
        String::from_utf8_lossy(&body_proxy_hdr),
        "Forbidden proxy header"
    );

    let (status_host, _, body_host) = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(HOST.as_str(), "evil.example:4317")],
        None,
    )
    .await;
    assert_eq!(status_host, 403);
    assert_eq!(String::from_utf8_lossy(&body_host), "Forbidden host");

    let (status_origin, _, body_origin) = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(ORIGIN.as_str(), "http://evil.example")],
        None,
    )
    .await;
    assert_eq!(status_origin, 403);
    assert_eq!(String::from_utf8_lossy(&body_origin), "Forbidden origin");

    let (status_mcp, _, _) = send_http(port, Method::POST, "/mcp", &[], None).await;
    assert_eq!(status_mcp, 404);

    let (status_wk, _, _) =
        send_http(port, Method::GET, "/.well-known/afdesk/environment", &[], None).await;
    assert_eq!(status_wk, 404);

    let (status_bad_q, _, body_bad_q) =
        send_http(port, Method::GET, "/api/host/status?token=wrong", &[], None).await;
    assert_eq!(status_bad_q, 401);
    assert_eq!(String::from_utf8_lossy(&body_bad_q), "Invalid token");

    let (status_good_q, _, _) = send_http(
        port,
        Method::GET,
        "/api/host/status?token=wave0-test-token",
        &[],
        None,
    )
    .await;
    assert_eq!(status_good_q, 200);

    let cookie_header = format!("codeden_token_{port}=wave0-test-token");
    let (status_cookie, _, _) = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(COOKIE.as_str(), cookie_header.as_str())],
        None,
    )
    .await;
    assert_eq!(status_cookie, 200);

    let (status_unmigrated, ct_unmigrated, body_unmigrated) = send_http(
        port,
        Method::GET,
        "/api/bots/status",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status_unmigrated, 404);
    assert_eq!(ct_unmigrated.as_deref(), Some("application/json"));
    assert_eq!(
        serde_json::from_slice::<Value>(&body_unmigrated).expect("parse 404 json"),
        json!({
            "error": {
                "code": "not_found",
                "message": "Not found"
            }
        })
    );

    server.shutdown().await;
}

#[tokio::test]
async fn wave0_routes_boot_hold_and_resume_guard() {
    let normal_server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn normal server");
    let normal_port = normal_server.port();

    let (status, ct, body) = send_http(normal_port, Method::GET, "/api/health", &[], None).await;
    assert_eq!(status, 200);
    assert_eq!(ct.as_deref(), Some("application/json"));
    let health: Value = serde_json::from_slice(&body).expect("parse health");
    assert_eq!(health["ok"], json!(true));
    assert_eq!(health["name"], json!("agentflow"));
    assert_eq!(health["version"], json!("0.7.10-test"));
    assert_eq!(health["instanceId"], json!("inst-wave0"));
    assert_eq!(health["hostMode"], json!("normal"));
    assert!(health["uptimeSec"].as_f64().is_some_and(|v| v >= 0.0));

    let (status, _, body) = send_http(
        normal_port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("parse status"),
        json!({
            "mode": "normal",
            "headlessHost": true,
            "canResume": false,
            "instanceId": "inst-wave0"
        })
    );

    let (status, _, body) = send_http(
        normal_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("parse resume forbidden"),
        json!({
            "error": {
                "code": "host_resume_forbidden",
                "message": "Host cannot resume from mode \"normal\""
            }
        })
    );

    normal_server.shutdown().await;

    let hold_server = spawn_server(test_config(0, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold server");
    let hold_port = hold_server.port();

    let (status, _, body) = send_http(
        hold_port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("parse boot-hold status"),
        json!({
            "mode": "boot-hold",
            "headlessHost": true,
            "canResume": true,
            "instanceId": "inst-wave0"
        })
    );

    let (status, _, body) = send_http(
        hold_port,
        Method::POST,
        "/api/bots/bot-1/workflows/wf-1/run",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("parse boot-hold block"),
        json!({
            "error": {
                "code": "host_boot_hold",
                "message": "Host is in boot-hold mode; resume the host before starting new work."
            }
        })
    );

    let (status, _, body) = send_http(
        hold_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status, 500);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("parse resume unavailable"),
        json!({
            "error": {
                "code": "host_resume_unavailable",
                "message": "Host resume handler is not configured"
            }
        })
    );

    hold_server.shutdown().await;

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
    let (status, _, body) = send_http(
        hooked_server.port(),
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer wave0-test-token")],
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("parse resume ok"),
        json!({
            "ok": true,
            "mode": "normal",
            "restarting": true
        })
    );
    hooked_server.shutdown().await;
}

#[derive(Debug)]
struct CapturedUpstreamRequest {
    method: String,
    uri: String,
    auth: Option<String>,
    custom: Option<String>,
    body: String,
}

#[tokio::test]
async fn reverse_proxy_forwards_unmigrated_routes_and_shadow_logs_redacted() {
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
                    let Ok((stream, _)) = accepted else { continue; };
                    let cap = Arc::clone(&captured_clone);
                    tokio::spawn(async move {
                        serve_http1_connection(stream, move |req: Request<Full<Bytes>>| {
                            let cap_inner = Arc::clone(&cap);
                            async move {
                                let (parts, body) = req.into_parts();
                                let body_bytes = body.into_inner().unwrap_or_default();
                                let entry = CapturedUpstreamRequest {
                                    method: parts.method.to_string(),
                                    uri: parts.uri.to_string(),
                                    auth: parts
                                        .headers
                                        .get(AUTHORIZATION)
                                        .and_then(|v| v.to_str().ok())
                                        .map(|s| s.to_string()),
                                    custom: parts
                                        .headers
                                        .get("x-trace-id")
                                        .and_then(|v| v.to_str().ok())
                                        .map(|s| s.to_string()),
                                    body: String::from_utf8_lossy(&body_bytes).into_owned(),
                                };
                                cap_inner.lock().await.push(entry);

                                let resp_json = json!({
                                    "proxied": true,
                                    "echoPath": parts.uri.to_string()
                                });
                                let encoded = serde_json::to_vec(&resp_json).unwrap();
                                Response::builder()
                                    .status(StatusCode::CREATED)
                                    .header(CONTENT_TYPE, "application/json")
                                    .header("x-upstream-tag", "legacy-ts")
                                    .body(Full::new(Bytes::from(encoded)))
                                    .unwrap()
                            }
                        })
                        .await;
                    });
                }
            }
        }
    });

    let shadow_path = temp_jsonl_path("shadow");
    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    cfg.shadow_log = Some(shadow_path.clone());

    let server = spawn_server(cfg, None).await.expect("spawn proxy server");
    let port = server.port();

    let (status, ct, body) = send_http(
        port,
        Method::POST,
        "/api/bots/status?limit=5",
        &[
            (AUTHORIZATION.as_str(), "Bearer wave0-test-token"),
            (COOKIE.as_str(), "codeden_session=super-secret-cookie"),
            ("x-api-key", "super-secret-api-key"),
            ("x-trace-id", "trace-42"),
            (CONTENT_TYPE.as_str(), "application/json"),
        ],
        Some("{\"action\":\"ping\"}"),
    )
    .await;

    assert_eq!(status, 201);
    assert_eq!(ct.as_deref(), Some("application/json"));
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("parse proxied json"),
        json!({
            "proxied": true,
            "echoPath": "/api/bots/status?limit=5"
        })
    );

    let recorded_upstream = captured.lock().await;
    assert_eq!(recorded_upstream.len(), 1);
    assert_eq!(recorded_upstream[0].method, "POST");
    assert_eq!(recorded_upstream[0].uri, "/api/bots/status?limit=5");
    assert_eq!(
        recorded_upstream[0].auth.as_deref(),
        Some("Bearer wave0-test-token")
    );
    assert_eq!(recorded_upstream[0].custom.as_deref(), Some("trace-42"));
    assert_eq!(recorded_upstream[0].body, "{\"action\":\"ping\"}");
    drop(recorded_upstream);

    let raw_log = std::fs::read_to_string(&shadow_path).expect("read shadow log");
    assert!(!raw_log.contains("wave0-test-token"));
    assert!(!raw_log.contains("super-secret-cookie"));
    assert!(!raw_log.contains("super-secret-api-key"));
    let lines: Vec<&str> = raw_log.lines().collect();
    assert_eq!(lines.len(), 1);
    let log_entry: Value = serde_json::from_str(lines[0]).expect("parse shadow log jsonl");
    assert!(log_entry["id"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(log_entry["method"], json!("POST"));
    assert_eq!(log_entry["path"], json!("/api/bots/status?limit=5"));
    assert_eq!(log_entry["headers"]["authorization"], json!("[REDACTED]"));
    assert_eq!(log_entry["headers"]["cookie"], json!("[REDACTED]"));
    assert_eq!(log_entry["headers"]["x-api-key"], json!("[REDACTED]"));
    assert_eq!(log_entry["headers"]["x-trace-id"], json!("trace-42"));
    assert_eq!(log_entry["body"], json!("{\"action\":\"ping\"}"));

    let _ = std::fs::remove_file(&shadow_path);
    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn cli_prints_ready_json_and_serves_health() {
    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = Command::new(bin)
        .args([
            "--port",
            "0",
            "--host",
            "127.0.0.1",
            "--token",
            "cli-secret-token",
            "--version",
            "0.7.10-cli",
            "--host-mode",
            "normal",
            "--headless-host",
            "--instance-id",
            "cli-inst-1",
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
    assert_eq!(ready_json["ready"], json!(true));
    let bound_port = ready_json["port"].as_u64().expect("port number") as u16;
    assert!(bound_port > 0);
    assert_eq!(
        ready_json["url"],
        json!(format!("http://127.0.0.1:{bound_port}"))
    );

    let (status, _, body) = send_http(bound_port, Method::GET, "/api/health", &[], None).await;
    assert_eq!(status, 200);
    let health: Value = serde_json::from_slice(&body).expect("parse cli health");
    assert_eq!(health["ok"], json!(true));
    assert_eq!(health["version"], json!("0.7.10-cli"));
    assert_eq!(health["instanceId"], json!("cli-inst-1"));
    assert_eq!(health["hostMode"], json!("normal"));

    let _ = child.kill();
    let _ = child.wait();
}
