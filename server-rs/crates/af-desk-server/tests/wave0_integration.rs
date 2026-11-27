#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::header::{
    ACCEPT, AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN,
    SET_COOKIE,
};
use http::{HeaderMap, HeaderValue, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, oneshot};

use af_desk_server::auth::{decode_hono_path, resolve_pathname, ui_content_security_policy};
use af_desk_server::boot_hold::is_boot_hold_blocked_start_path;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::http1::{read_http1_body, read_http1_head, write_buffered_response};
use af_desk_server::lock::{DeskServerLock, interpret_kill_probe};
use af_desk_server::routes_wave0::{HostResumeResponse, ResumeHandler};
use af_desk_server::server::spawn_server;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn test_config(port: u16, host_mode: HostMode) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-test".to_string(),
        host_mode,
        headless_host: true,
        instance_id: "inst-wave0".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: None,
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

fn write_token_file(path: &Path, content: &str) {
    std::fs::write(path, content).expect("write token file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .expect("chmod 0600");
    }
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
fn path_resolution_and_hono_decoding_match_ts() {
    assert_eq!(resolve_pathname("/api/sessions//."), "/api/sessions//");
    assert_eq!(resolve_pathname("/api/a//.."), "/api/a/");
    assert_eq!(resolve_pathname("/api/x/../stt"), "/api/stt");
    assert_eq!(resolve_pathname("/api/a/%2e%2e/b"), "/api/b");
    assert_eq!(resolve_pathname("/api/a/%252e/b"), "/api/a/%252e/b");
    assert_eq!(decode_hono_path("/api/a/%252e/b"), "/api/a/%252e/b");
    assert_eq!(decode_hono_path("/api/sessions%2Ffork"), "/api/sessions%2Ffork");
    assert_eq!(decode_hono_path("/api/%73essions"), "/api/sessions");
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
    write_token_file(&token_path, &format!("{TEST_TOKEN}\n"));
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
    assert_eq!(cfg.token, TEST_TOKEN);
    assert_eq!(cfg.host_mode, HostMode::BootHold);
    assert_eq!(cfg.allowed_origins, vec!["http://localhost:5173"]);
    assert_eq!(cfg.resume_cmd.as_deref(), Some("true"));

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token".into(),
            TEST_TOKEN.into(),
        ])
        .is_err()
    );

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token".into(),
            format!("cds_{TEST_TOKEN}"),
            "--headless-host".into(),
            "--host-mode".into(),
            "normal".into(),
        ])
        .is_err()
    );

    let short_token_path = temp_path("short-tok", "txt");
    write_token_file(&short_token_path, "too-short\n");
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            short_token_path.display().to_string(),
        ])
        .is_err()
    );
    let _ = std::fs::remove_file(short_token_path);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let bad_perm_path = temp_path("perm-tok", "txt");
        std::fs::write(&bad_perm_path, TEST_TOKEN).expect("write bad perm token");
        std::fs::set_permissions(&bad_perm_path, std::fs::Permissions::from_mode(0o640))
            .expect("chmod 0640");
        assert!(
            Config::from_args(vec![
                "af-desk-server".into(),
                "--port".into(),
                "0".into(),
                "--token-file".into(),
                bad_perm_path.display().to_string(),
            ])
            .is_err()
        );
        let _ = std::fs::remove_file(bad_perm_path);
    }

    let missing_mode_path = temp_path("missing-mode", "txt");
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--headless-host".into(),
            "--host-mode-file".into(),
            missing_mode_path.display().to_string(),
        ])
        .is_err()
    );

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--host-mode".into(),
            "boot-hold".into(),
        ])
        .is_err()
    );

    let quarantine_mode_path = temp_path("quarantine-mode", "txt");
    std::fs::write(&quarantine_mode_path, "quarantine\n").expect("write quarantine mode");
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--headless-host".into(),
            "--host-mode-file".into(),
            quarantine_mode_path.display().to_string(),
        ])
        .is_err()
    );
    let _ = std::fs::remove_file(quarantine_mode_path);

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--headless-host".into(),
            "--host-mode".into(),
            "normal".into(),
            "--host-mode-file".into(),
            mode_path.display().to_string(),
        ])
        .is_err()
    );

    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_file(mode_path);
}

#[test]
fn desk_server_lock_fail_closed_eperm_and_inode_guard() {
    assert!(interpret_kill_probe(true, ""));
    assert!(interpret_kill_probe(false, "kill: 1: Operation not permitted"));
    assert!(interpret_kill_probe(false, "unexpected failure"));
    assert!(!interpret_kill_probe(false, "kill: 99999999: No such process"));

    let lock_home = temp_path("lock-home", "dir");
    let mutex_path = lock_home.join("desk.server.lock.mutex");
    let mut lock = DeskServerLock::acquire(&lock_home).expect("acquire lock");
    assert!(lock.lock_path().exists());
    assert!(mutex_path.exists());
    assert!(DeskServerLock::acquire(&lock_home).is_err());

    let replacement = b"1\n";
    let tmp_swap = lock.lock_path().with_file_name("swap-temp");
    std::fs::write(&tmp_swap, replacement).expect("write swap");
    std::fs::rename(&tmp_swap, lock.lock_path()).expect("swap inode");
    lock.release();
    assert!(lock.lock_path().exists());
    assert!(mutex_path.exists());

    std::fs::write(lock.lock_path(), "99999999\n").expect("write stale pid");
    let mut reclaimed = DeskServerLock::acquire(&lock_home).expect("reclaim stale lock");
    reclaimed.release();
    assert!(!reclaimed.lock_path().exists());
    assert!(mutex_path.exists());

    std::fs::write(reclaimed.lock_path(), "1\n").expect("write pid 1 lock");
    assert!(DeskServerLock::acquire(&lock_home).is_err());

    let _ = std::fs::remove_dir_all(&lock_home);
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
    let csp = reply
        .headers
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .expect("csp header");
    assert!(csp.contains(&format!("ws://127.0.0.1:{port}")));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert_eq!(
        serde_json::from_slice::<Value>(&reply.body).expect("parse 401 json"),
        json!({
            "error": {
                "code": "unauthorized",
                "message": "Missing or invalid token"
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

    let ws_ticket_reply = send_http(port, Method::GET, "/ws?ticket=bogus", &[], None).await;
    assert_eq!(ws_ticket_reply.status, 401);
    assert_eq!(
        serde_json::from_slice::<Value>(&ws_ticket_reply.body).expect("parse ws 401 json"),
        json!({
            "error": {
                "code": "sign_in_required",
                "message": "Missing or invalid WebSocket ticket."
            }
        })
    );

    let cds_unauth = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(AUTHORIZATION.as_str(), "Bearer cds_fake")],
        None,
    )
    .await;
    assert_eq!(cds_unauth.status, 401);

    let html_unauth = send_http(
        port,
        Method::GET,
        "/dashboard",
        &[(ACCEPT.as_str(), "text/html")],
        None,
    )
    .await;
    assert_eq!(html_unauth.status, 401);
    assert_eq!(
        html_unauth.headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("text/html; charset=UTF-8")
    );
    assert!(String::from_utf8_lossy(&html_unauth.body).contains("AgentFlow is locked"));

    let xff_forbidden = send_http(
        port,
        Method::GET,
        "/api/health",
        &[("x-forwarded-for", "1.2.3.4")],
        None,
    )
    .await;
    assert_eq!(xff_forbidden.status, 403);

    let bad_host = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(HOST.as_str(), "evil.example:8080")],
        None,
    )
    .await;
    assert_eq!(bad_host.status, 403);

    let cookie_auth = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(COOKIE.as_str(), &format!("codeden_token_{port}={TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(cookie_auth.status, 200);

    let custom_origin = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[
            (AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}")),
            (ORIGIN.as_str(), "http://localhost:5173"),
        ],
        None,
    )
    .await;
    assert_eq!(custom_origin.status, 200);

    let dup_same_origin_raw = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    assert!(
        send_raw_http(port, dup_same_origin_raw.as_bytes())
            .await
            .starts_with("HTTP/1.1 403")
    );

    let non_ascii_origin_raw = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://\u{80}evil\r\nConnection: close\r\n\r\n"
    );
    assert!(
        send_raw_http(port, non_ascii_origin_raw.as_bytes())
            .await
            .starts_with("HTTP/1.1 403")
    );

    let redirect_reply = send_http(
        port,
        Method::GET,
        &format!("/dashboard?foo=bar%20baz&token={TEST_TOKEN}"),
        &[],
        None,
    )
    .await;
    assert_eq!(redirect_reply.status, 302);
    assert_eq!(
        redirect_reply.headers.get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/dashboard?foo=bar+baz")
    );

    let head_health = send_http(port, Method::HEAD, "/api/health", &[], None).await;
    assert_eq!(head_health.status, 200);
    assert!(!head_health.headers.contains_key(CONTENT_LENGTH));

    server.shutdown().await;
}

#[tokio::test]
async fn wave0_routes_boot_hold_and_resume_shutdown() {
    let normal_server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn normal server");
    let normal_resume = send_http(
        normal_server.port(),
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(normal_resume.status, 409);
    normal_server.shutdown().await;

    let hold_server = spawn_server(test_config(0, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold server");
    let hold_port = hold_server.port();

    for path in ["/api/%73essions", "/api/foo/../%73essions", "/api/sessions/%FF/fork"] {
        let reply = send_http(
            hold_port,
            Method::POST,
            path,
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert_eq!(reply.status, 409, "expected 409 on {path}");
    }

    let dot_allowed = send_http(
        hold_port,
        Method::POST,
        "/api/sessions/../bots/status",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(dot_allowed.status, 404);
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
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(fail_res.status, 502);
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
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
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
    tokio::time::timeout(Duration::from_secs(2), hooked_server.wait())
        .await
        .expect("server shuts down cleanly after resume");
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
async fn proxy_cds_token_only_multi_csp_ws_upgrade_and_shadow_log() {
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
                        let (_srx_tx, mut srx) = tokio::sync::watch::channel(false);
                        let Ok(Some(head)) = read_http1_head(&mut stream, &mut buf, false, &mut srx).await else { return; };

                        if head.parts.headers.get("upgrade").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
                            let Ok(ws_body) = read_http1_body(&mut stream, &mut buf, &head.parts, head.framing, 1024 * 1024, None, false).await else { return; };
                            cap.lock().await.push(CapturedUpstreamRequest {
                                method: head.parts.method.to_string(),
                                uri: head.parts.uri.to_string(),
                                auth: head.parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                origin: head.parts.headers.get(ORIGIN).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                cookie: head.parts.headers.get(COOKIE).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                body: String::from_utf8_lossy(&ws_body).into_owned(),
                            });
                            if head.parts.uri.to_string().contains("reject=1") {
                                let reject_resp = format!(
                                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: 18\r\nSet-Cookie: codeden_token_{upstream_port}=up-dup; Path=/\r\nSet-Cookie: codeden_token_other=keep; Path=/\r\n\r\n{{\"rejected\":true}}"
                                );
                                let _ = stream.write_all(reject_resp.as_bytes()).await;
                                let _ = stream.flush().await;
                                return;
                            }
                            let raw_101 = format!(
                                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nContent-Security-Policy: default-src 'self'\r\nSet-Cookie: codeden_token_{upstream_port}=up-dup; Path=/\r\n\r\nhello-ws"
                            );
                            let _ = stream.write_all(raw_101.as_bytes()).await;
                            let _ = stream.flush().await;
                            let mut ping = [0u8; 7];
                            if stream.read_exact(&mut ping).await.is_ok() {
                                let _ = stream.write_all(&ping).await;
                                let _ = stream.flush().await;
                            }
                            return;
                        }

                        let Ok(body_bytes) = read_http1_body(&mut stream, &mut buf, &head.parts, head.framing, 1024 * 1024, None, false).await else { return; };
                        cap.lock().await.push(CapturedUpstreamRequest {
                            method: head.parts.method.to_string(),
                            uri: head.parts.uri.to_string(),
                            auth: head.parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            origin: head.parts.headers.get(ORIGIN).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            cookie: head.parts.headers.get(COOKIE).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            body: String::from_utf8_lossy(&body_bytes).into_owned(),
                        });

                        let uri_str = head.parts.uri.to_string();
                        if uri_str == "/api/no-content" {
                            let resp = Response::builder()
                                .status(StatusCode::NO_CONTENT)
                                .body(Full::new(Bytes::new()))
                                .unwrap();
                            let _ = write_buffered_response(&mut stream, resp, false, false, head.parts.version).await;
                            return;
                        }
                        if uri_str == "/api/head-check" {
                            let head_raw = b"HTTP/1.1 200 OK\r\nContent-Length: 42\r\n\r\n";
                            let _ = stream.write_all(head_raw).await;
                            let _ = stream.flush().await;
                            return;
                        }
                        if uri_str == "/api/events" {
                            let sse = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                            let _ = stream.write_all(sse.as_bytes()).await;
                            let ev1 = b"data: event1\n\n";
                            let ev2 = b"data: event2\n\n";
                            let chunk1 = format!("{:x}\r\n", ev1.len());
                            let chunk2 = format!("{:x}\r\n", ev2.len());
                            let _ = stream.write_all(chunk1.as_bytes()).await;
                            let _ = stream.write_all(ev1).await;
                            let _ = stream.write_all(b"\r\n").await;
                            let _ = stream.flush().await;
                            let _ = stream.write_all(chunk2.as_bytes()).await;
                            let _ = stream.write_all(ev2).await;
                            let _ = stream.write_all(b"\r\n0\r\n\r\n").await;
                            let _ = stream.flush().await;
                            return;
                        }
                        if uri_str == "/api/continue" {
                            let raw_100_200 = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                            let _ = stream.write_all(raw_100_200).await;
                            let _ = stream.flush().await;
                            return;
                        }
                        if uri_str == "/api/non-utf8-csp" {
                            let non_utf8_csp = HeaderValue::from_bytes(b"default-src 'self' \xff").expect("non-utf8 header");
                            let resp = Response::builder()
                                .status(StatusCode::OK)
                                .header("content-security-policy", non_utf8_csp)
                                .body(Full::new(Bytes::from_static(b"ok")))
                                .unwrap();
                            let _ = write_buffered_response(&mut stream, resp, false, false, head.parts.version).await;
                            return;
                        }

                        let upstream_host = format!("127.0.0.1:{upstream_port}");
                        let upstream_csp = ui_content_security_policy(Some(&upstream_host));
                        let encoded = serde_json::to_vec(&json!({ "proxied": true })).unwrap();
                        let resp = Response::builder()
                            .status(StatusCode::CREATED)
                            .header(CONTENT_TYPE, "application/json")
                            .header("content-security-policy", &upstream_csp)
                            .header("content-security-policy", format!("connect-src 'self' ws://{upstream_host}"))
                            .header(SET_COOKIE, format!("codeden_token_{upstream_port}=up-dup; Path=/"))
                            .header(SET_COOKIE, "other_cookie=keep; Path=/")
                            .body(Full::new(Bytes::from(encoded)))
                            .unwrap();
                        let _ = write_buffered_response(&mut stream, resp, false, false, head.parts.version).await;
                    });
                }
            }
        }
    });

    let shadow_path = temp_path("shadow", "jsonl");
    let mut cfg = test_config(0, HostMode::BootHold);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    cfg.shadow_log = Some(shadow_path.clone());
    cfg.resume_cmd = Some("true".to_string());

    let server = spawn_server(cfg, None).await.expect("spawn proxy server");
    let port = server.port();

    let cds_health = send_http(
        port,
        Method::GET,
        &format!("/api/health?token={TEST_TOKEN}"),
        &[(AUTHORIZATION.as_str(), "Bearer cds_mobile_session")],
        None,
    )
    .await;
    assert_eq!(cds_health.status, 201);

    let cds_post_health = send_http(
        port,
        Method::POST,
        &format!("/api/health?token={TEST_TOKEN}"),
        &[(AUTHORIZATION.as_str(), "Bearer cds_mobile_session")],
        None,
    )
    .await;
    assert_eq!(cds_post_health.status, 201);

    let token_only_api = send_http(
        port,
        Method::POST,
        &format!("/api/bots/status?limit=5&hub.verify_token=wa-sec&access_token=acc-1&refresh_token=ref-2&api_key=key-3&client_secret=sec-4&token={TEST_TOKEN}"),
        &[
            (AUTHORIZATION.as_str(), "Bearer wrong-stale-token"),
            ("x-signature-ed25519", "ed-sig"),
            ("x-webhook-signature", "wh-sig"),
            ("x-channel-token", "ch-tok"),
            ("x-telegram-bot-api-secret-token", "tg-sec"),
            ("x-hub-signature-256", "hub-256-val"),
            ("x-slack-signature", "sl-sig"),
            (ORIGIN.as_str(), &format!("http://127.0.0.1:{port}")),
            (COOKIE.as_str(), &format!("codeden_token_{port}={TEST_TOKEN}; extra=1")),
            (CONTENT_TYPE.as_str(), "application/json"),
        ],
        Some(b"{\"password\":\"top-secret-pw\"}"),
    )
    .await;
    assert_eq!(token_only_api.status, 201);
    let set_cookies: Vec<&str> = token_only_api
        .headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert_eq!(set_cookies.len(), 2);
    assert!(set_cookies.contains(&"other_cookie=keep; Path=/"));
    assert!(
        set_cookies
            .iter()
            .filter(|c| c.starts_with("codeden_token_"))
            .count()
            == 1
    );
    let csp_headers: Vec<&str> = token_only_api
        .headers
        .get_all("content-security-policy")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert_eq!(csp_headers.len(), 2);
    assert!(csp_headers.iter().all(|c| c.contains(&format!("ws://127.0.0.1:{port}"))));
    assert!(csp_headers.iter().all(|c| !c.contains(&format!("ws://127.0.0.1:{upstream_port}"))));

    let no_content = send_http(
        port,
        Method::GET,
        "/api/no-content",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(no_content.status, 204);
    assert!(no_content.body.is_empty());
    assert!(!no_content.headers.contains_key("transfer-encoding"));

    let head_check = send_http(
        port,
        Method::HEAD,
        "/api/head-check",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(head_check.status, 200);
    assert_eq!(
        head_check.headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()),
        Some("42")
    );
    assert!(head_check.body.is_empty());

    let sse_reply = send_http(
        port,
        Method::GET,
        "/api/events",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(sse_reply.status, 200);
    assert_eq!(
        String::from_utf8_lossy(&sse_reply.body),
        "data: event1\n\ndata: event2\n\n"
    );

    let cont_reply = send_http(
        port,
        Method::GET,
        "/api/continue",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(cont_reply.status, 200);
    assert_eq!(&cont_reply.body, b"ok");

    let non_utf8_reply = send_http(
        port,
        Method::GET,
        "/api/non-utf8-csp",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(non_utf8_reply.status, 200);
    assert_eq!(
        non_utf8_reply
            .headers
            .get("content-security-policy")
            .map(|v| v.as_bytes()),
        Some(b"default-src 'self' \xff".as_slice())
    );

    let mut ws_reject_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws reject");
    let ws_reject_req = format!(
        "GET /ws?reject=1&token={TEST_TOKEN} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws_reject_stream.write_all(ws_reject_req.as_bytes()).await.expect("write ws reject");
    ws_reject_stream.flush().await.expect("flush ws reject");
    let mut reject_buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), ws_reject_stream.read_to_end(&mut reject_buf)).await;
    let reject_text = String::from_utf8_lossy(&reject_buf);
    assert!(reject_text.starts_with("HTTP/1.1 403"));
    assert!(reject_text.contains(&format!("codeden_token_{port}={TEST_TOKEN}")));
    assert!(reject_text.contains("codeden_token_other=keep; Path=/"));
    assert!(!reject_text.contains("up-dup"));
    drop(ws_reject_stream);

    let mut ws_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws");
    let ws_req = format!(
        "GET /ws?token={TEST_TOKEN} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nContent-Length: 7\r\n\r\nws-init"
    );
    ws_stream.write_all(ws_req.as_bytes()).await.expect("write ws req");
    ws_stream.flush().await.expect("flush ws req");
    let mut ws_buf = Vec::new();
    let mut tmp = [0u8; 512];
    loop {
        let m = ws_stream.read(&mut tmp).await.expect("read ws handshake");
        assert!(m > 0);
        ws_buf.extend_from_slice(&tmp[..m]);
        if let Some(pos) = ws_buf.windows(4).position(|w| w == b"\r\n\r\n")
            && ws_buf.len() >= pos + 4 + 8
        {
            break;
        }
    }
    let ws_text = String::from_utf8_lossy(&ws_buf);
    assert!(ws_text.starts_with("HTTP/1.1 101"));
    assert!(!ws_text.to_ascii_lowercase().contains("content-security-policy"));
    assert!(ws_text.contains(&format!("codeden_token_{port}={TEST_TOKEN}")));
    assert!(!ws_text.contains("up-dup"));
    ws_stream.write_all(b"ping-ok").await.expect("write ws data");
    ws_stream.flush().await.expect("flush ws data");
    let mut echo = [0u8; 7];
    ws_stream.read_exact(&mut echo).await.expect("read ws echo");
    assert_eq!(&echo, b"ping-ok");
    drop(ws_stream);

    let rec = captured.lock().await;
    assert_eq!(rec[0].method, "GET");
    assert_eq!(rec[0].uri, "/api/health");
    assert_eq!(rec[0].auth.as_deref(), Some("Bearer cds_mobile_session"));
    assert!(rec[0].origin.is_none());
    assert!(rec[0].cookie.is_none());
    assert_eq!(rec[1].method, "POST");
    assert_eq!(rec[1].uri, "/api/health");
    assert_eq!(rec[1].auth.as_deref(), Some("Bearer cds_mobile_session"));
    assert_eq!(
        rec[2].uri,
        "/api/bots/status?limit=5&hub.verify_token=wa-sec&access_token=acc-1&refresh_token=ref-2&api_key=key-3&client_secret=sec-4"
    );
    assert_eq!(rec[2].auth.as_deref(), Some(format!("Bearer {TEST_TOKEN}").as_str()));
    assert_eq!(
        rec[2].origin.as_deref(),
        Some(format!("http://127.0.0.1:{upstream_port}").as_str())
    );
    assert_eq!(
        rec[2].cookie.as_deref(),
        Some(format!("codeden_token_{upstream_port}={TEST_TOKEN}; extra=1").as_str())
    );
    assert_eq!(rec[2].body, "{\"password\":\"top-secret-pw\"}");
    let ws_capture = rec.iter().find(|r| r.uri == "/ws").expect("ws capture");
    assert_eq!(ws_capture.auth.as_deref(), Some(format!("Bearer {TEST_TOKEN}").as_str()));
    assert_eq!(ws_capture.body, "ws-init");
    drop(rec);

    let raw_log = std::fs::read_to_string(&shadow_path).expect("read shadow log");
    assert!(!raw_log.contains("cds_mobile_session"));
    assert!(!raw_log.contains("wrong-stale-token"));
    assert!(!raw_log.contains("wa-sec"));
    assert!(!raw_log.contains("acc-1"));
    assert!(!raw_log.contains("ref-2"));
    assert!(!raw_log.contains("key-3"));
    assert!(!raw_log.contains("sec-4"));
    assert!(!raw_log.contains("ed-sig"));
    assert!(!raw_log.contains("wh-sig"));
    assert!(!raw_log.contains("ch-tok"));
    assert!(!raw_log.contains("tg-sec"));
    assert!(!raw_log.contains("hub-256-val"));
    assert!(!raw_log.contains("sl-sig"));
    assert!(!raw_log.contains("top-secret-pw"));
    let lines: Vec<&str> = raw_log.lines().collect();
    assert_eq!(lines.len(), 8);
    let first: Value = serde_json::from_str(lines[0]).expect("parse first shadow log");
    assert_eq!(
        first["path"],
        json!("/api/bots/status?limit=5&hub.verify_token=[REDACTED]&access_token=[REDACTED]&refresh_token=[REDACTED]&api_key=[REDACTED]&client_secret=[REDACTED]&token=[REDACTED]")
    );
    assert_eq!(first["headers"]["x-signature-ed25519"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-webhook-signature"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-channel-token"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-telegram-bot-api-secret-token"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-hub-signature-256"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-slack-signature"], json!("[REDACTED]"));
    assert_eq!(first["bodySha256"], json!(sha256_hex(b"{\"password\":\"top-secret-pw\"}")));

    let _ = std::fs::remove_file(&shadow_path);
    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn body_limits_dot_resolved_and_framing_guards() {
    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let big_payload = vec![b'a'; 1_048_577];
    let stt_via_dot = send_http(
        port,
        Method::POST,
        "/api/x/../stt",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(&big_payload),
    )
    .await;
    assert_eq!(stt_via_dot.status, 404);

    let encoded_sessions = send_http(
        port,
        Method::POST,
        "/api/%73essions",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(&big_payload),
    )
    .await;
    assert_eq!(encoded_sessions.status, 413);

    let ws_big_body_raw = format!(
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nContent-Length: 67108865\r\n\r\n"
    );
    let ws_big_res = send_raw_http(port, ws_big_body_raw.as_bytes()).await;
    assert!(ws_big_res.starts_with("HTTP/1.1 413"));
    assert!(!ws_big_res.to_ascii_lowercase().contains("content-security-policy"));

    let empty_comma_te = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: , chunked\r\nConnection: close\r\n\r\n0\r\n\r\n"
    );
    assert!(send_raw_http(port, empty_comma_te.as_bytes()).await.starts_with("HTTP/1.1 400"));

    let empty_te = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: \r\nConnection: close\r\n\r\n"
    );
    assert!(send_raw_http(port, empty_te.as_bytes()).await.starts_with("HTTP/1.1 400"));

    let plus_cl = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: +5\r\nConnection: close\r\n\r\nhello"
    );
    assert!(send_raw_http(port, plus_cl.as_bytes()).await.starts_with("HTTP/1.1 400"));

    let dup_cl_raw = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: 5\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello"
    );
    assert!(send_raw_http(port, dup_cl_raw.as_bytes()).await.starts_with("HTTP/1.1 400"));

    let ws_bad_framing = format!(
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nContent-Length: +5\r\n\r\nhello"
    );
    let ws_bad_res = send_raw_http(port, ws_bad_framing.as_bytes()).await;
    assert!(ws_bad_res.starts_with("HTTP/1.1 400"));
    assert!(!ws_bad_res.to_ascii_lowercase().contains("content-security-policy"));

    server.shutdown().await;
}

#[tokio::test]
async fn cli_prints_ready_json_locks_home_and_exits_zero_on_resume() {
    let token_path = temp_path("cli-tok", "txt");
    write_token_file(&token_path, &format!("{TEST_TOKEN}\n"));
    let mode_path = temp_path("cli-mode", "txt");
    std::fs::write(&mode_path, "boot-hold\n").expect("write mode file");
    let lock_home = temp_path("cli-lock", "dir");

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
            "--lock-home",
            lock_home.to_str().unwrap(),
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
    assert!(lock_home.join("desk.server.lock").exists());

    let resume_reply = send_http(
        bound_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(resume_reply.status, 200);

    let exit_status = child.wait().expect("wait for server exit");
    assert!(exit_status.success(), "expected exit 0, got {exit_status}");
    assert!(!lock_home.join("desk.server.lock").exists());

    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_file(mode_path);
    let _ = std::fs::remove_dir_all(lock_home);
}
