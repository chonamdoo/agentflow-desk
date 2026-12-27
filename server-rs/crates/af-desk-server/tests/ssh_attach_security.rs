#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, DEFAULT_ATTACH_PORT, HostMode, resolve_attach_port};
use af_desk_server::server::{
    RunningServer, spawn_server, spawn_server_isolated, spawn_server_with_tailscale_bin,
};
use futures_util::{SinkExt, StreamExt};
use http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, COOKIE, HOST, ORIGIN, SET_COOKIE};
use http::{HeaderMap, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "b123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const MAGIC_DNS: &str = "vm-cd4.tail.ts.net";
const MAGIC_ORIGIN: &str = "https://vm-cd4.tail.ts.net";
const FORWARD_HOST: &str = "127.0.0.1:54327";
const FORWARD_ORIGIN: &str = "http://127.0.0.1:54327";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeskProtocolDeviceExchangeResponse {
    session_id: String,
    scope: String,
    bound_origin: String,
    expires_at: String,
    instance_id: String,
    server_version: String,
}

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-cd4-ssh-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn make_config(
    data_dir: &Path,
    lock_dir: &Path,
    headless_host: bool,
    host_mode: HostMode,
    instance_id: &str,
    attach_port: Option<u16>,
    web_dir: Option<PathBuf>,
) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port,
        token: TEST_TOKEN.to_string(),
        version: "0.9.1-cd4".to_string(),
        host_mode,
        headless_host,
        enable_ssh_attach: false,
        instance_id: instance_id.to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir,
        migrations_dir: Some(migrations_dir()),
    }
}

fn write_stateful_stub_tailscale(dir: &Path, host: &str, state_file: &Path) -> PathBuf {
    let script_path = dir.join("tailscale-stub");
    let status_json = format!(
        r#"{{"BackendState":"Running","Self":{{"DNSName":"{host}.","TailscaleIPs":["100.64.10.21"],"CapMap":{{"https":[]}}}}}}"#
    );
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '%s\\n' '{status_json}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"{host}:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
           else\n\
             printf '{{}}\\n'\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
           sp=\"${{4#--https=}}\"\n\
           printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           rm -f \"{state}\"\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        status_json = status_json,
        state = state_file.display(),
        host = host,
    );
    fs::write(&script_path, script).expect("write stub");
    let mut perms = fs::metadata(&script_path).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script_path, perms).expect("chmod");
    script_path
}

struct RawResp {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
    json: Value,
}

async fn send_req(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> RawResp {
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
    let payload = match body {
        Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode json")),
        None => bytes::Bytes::new(),
    };
    let mut builder = Request::builder().method(method).uri(path);
    let mut has_host = false;
    for (name, val) in headers {
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        builder = builder.header(*name, *val);
    }
    if !has_host {
        builder = builder.header(HOST, format!("127.0.0.1:{port}"));
    }
    if body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder.body(Full::new(payload)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let resp_headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let json = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    RawResp {
        status,
        headers: resp_headers,
        text,
        json,
    }
}

fn extract_set_cookie(headers: &HeaderMap, name: &str) -> (String, String) {
    for val in headers.get_all(SET_COOKIE) {
        let Ok(raw) = val.to_str() else {
            continue;
        };
        if raw.starts_with(&format!("{name}=")) {
            let pair = raw.split(';').next().unwrap_or("").to_string();
            return (pair, raw.to_string());
        }
    }
    panic!("missing Set-Cookie {name} in headers: {headers:?}");
}

async fn issue_and_exchange_attach(
    srv: &RunningServer,
    forward_host: &str,
    forward_origin: &str,
) -> (u16, String, DeskProtocolDeviceExchangeResponse, String) {
    let attach_port = srv.ssh_attach_port().expect("ssh_attach_port active");
    let local_auth = format!("Bearer {TEST_TOKEN}");
    let issue = send_req(
        srv.port(),
        "POST",
        "/api/auth/device/issue",
        &[("authorization", &local_auth)],
        Some(&json!({ "label": "MacBook GPUI" })),
    )
    .await;
    assert_eq!(issue.status, StatusCode::OK, "issue body: {}", issue.text);
    assert_eq!(
        issue
            .headers
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert!(!issue.text.contains(TEST_TOKEN));
    let code = issue.json["code"].as_str().expect("code").to_string();
    assert!(code.starts_with("afd_"));
    assert_eq!(issue.json["scope"].as_str(), Some("desktop:attach"));
    assert_eq!(issue.json["instanceId"].as_str(), Some(srv.instance_id()));
    assert_eq!(
        issue.json["hostMode"].as_str(),
        Some(srv.current_host_mode().as_str())
    );
    assert_eq!(issue.json["version"].as_str(), Some("0.9.1-cd4"));
    assert!(issue.json["expiresAt"].as_str().is_some());

    let health = send_req(
        attach_port,
        "GET",
        "/api/health",
        &[("host", forward_host), ("origin", forward_origin)],
        None,
    )
    .await;
    assert_eq!(health.status, StatusCode::OK, "health: {}", health.text);
    assert_eq!(health.json["instanceId"].as_str(), Some(srv.instance_id()));

    let exchange = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[("host", forward_host), ("origin", forward_origin)],
        Some(&json!({
            "code": code,
            "deviceLabel": "MacBook GPUI",
            "instanceId": srv.instance_id(),
        })),
    )
    .await;
    assert_eq!(
        exchange.status,
        StatusCode::OK,
        "exchange body: {}",
        exchange.text
    );
    assert_eq!(
        exchange
            .headers
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let expected_cookie_name = format!("codeden_attach_{attach_port}");
    let (cookie_pair, raw_cookie) = extract_set_cookie(&exchange.headers, &expected_cookie_name);
    assert!(raw_cookie.contains("HttpOnly"), "raw cookie: {raw_cookie}");
    assert!(
        raw_cookie.contains("SameSite=Strict"),
        "raw cookie: {raw_cookie}"
    );
    assert!(raw_cookie.contains("Path=/"), "raw cookie: {raw_cookie}");
    assert!(
        raw_cookie.contains("Max-Age=43200"),
        "raw cookie: {raw_cookie}"
    );

    let parsed: DeskProtocolDeviceExchangeResponse =
        serde_json::from_str(&exchange.text).expect("desk-protocol wire compatibility");
    assert_eq!(parsed.scope, "desktop:attach");
    assert_eq!(parsed.bound_origin, forward_origin);
    assert_eq!(parsed.instance_id, srv.instance_id());
    assert_eq!(parsed.server_version, "0.9.1-cd4");

    (attach_port, code, parsed, cookie_pair)
}

#[tokio::test]
async fn attach_port_resolution_and_headless_gating() {
    assert_eq!(DEFAULT_ATTACH_PORT, 4327);
    assert_eq!(resolve_attach_port(None, None, 4317).unwrap(), 4327);
    assert_eq!(resolve_attach_port(None, None, 0).unwrap(), 0);
    assert_eq!(resolve_attach_port(Some(4427), None, 4317).unwrap(), 4427);
    assert_eq!(resolve_attach_port(Some(0), None, 4317).unwrap(), 0);
    assert_eq!(resolve_attach_port(None, Some("4527"), 4317).unwrap(), 4527);
    assert_eq!(
        resolve_attach_port(Some(4627), Some("4527"), 4317).unwrap(),
        4627
    );
    assert!(resolve_attach_port(None, Some("not-a-port"), 4317).is_err());

    let root = temp_dir("gating");
    let non_headless = spawn_server(
        make_config(
            &root.join("d1"),
            &root.join("l1"),
            false,
            HostMode::Normal,
            "inst-non-headless",
            Some(0),
            None,
        ),
        None,
    )
    .await
    .expect("spawn non-headless");
    assert_eq!(non_headless.ssh_attach_port(), None);
    let local_auth = format!("Bearer {TEST_TOKEN}");
    let issue_disabled = send_req(
        non_headless.port(),
        "POST",
        "/api/auth/device/issue",
        &[("authorization", &local_auth)],
        Some(&json!({})),
    )
    .await;
    assert_eq!(issue_disabled.status, StatusCode::NOT_FOUND);
    non_headless.shutdown().await;

    let probe_listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let free_port = probe_listener.local_addr().expect("addr").port();
    drop(probe_listener);

    let headless = spawn_server(
        make_config(
            &root.join("d2"),
            &root.join("l2"),
            true,
            HostMode::Normal,
            "inst-headless",
            Some(free_port),
            None,
        ),
        None,
    )
    .await
    .expect("spawn headless");
    assert_eq!(headless.ssh_attach_port(), Some(free_port));
    headless.shutdown().await;

    let quarantine = spawn_server(
        make_config(
            &root.join("d3"),
            &root.join("l3"),
            true,
            HostMode::Quarantine,
            "inst-quarantine",
            Some(0),
            None,
        ),
        None,
    )
    .await
    .expect("spawn quarantine");
    assert_eq!(quarantine.ssh_attach_port(), None);
    quarantine.shutdown().await;

    let mut non_headless_attach_cfg = make_config(
        &root.join("d4"),
        &root.join("l4"),
        false,
        HostMode::Normal,
        "inst-non-headless-attach",
        Some(0),
        None,
    );
    non_headless_attach_cfg.enable_ssh_attach = true;
    let non_headless_attach = spawn_server(non_headless_attach_cfg, None)
        .await
        .expect("spawn non-headless with enable_ssh_attach");
    let attach_port = non_headless_attach
        .ssh_attach_port()
        .expect("ssh_attach_port active for non-headless enable_ssh_attach");
    let attach_host = format!("127.0.0.1:{attach_port}");
    let attach_origin = format!("http://127.0.0.1:{attach_port}");
    let (_, _, _, cookie_pair) =
        issue_and_exchange_attach(&non_headless_attach, &attach_host, &attach_origin).await;
    for denied in ["/mcp", "/runner", "/api/secrets"] {
        let resp = send_req(
            attach_port,
            "GET",
            denied,
            &[
                ("host", &attach_host),
                ("origin", &attach_origin),
                ("cookie", &cookie_pair),
            ],
            None,
        )
        .await;
        assert_eq!(
            resp.status,
            StatusCode::NOT_FOUND,
            "expected 404 for {denied}"
        );
    }
    let issue_on_attach = send_req(
        attach_port,
        "POST",
        "/api/auth/device/issue",
        &[
            ("host", &attach_host),
            ("origin", &attach_origin),
            ("cookie", &cookie_pair),
        ],
        Some(&json!({})),
    )
    .await;
    assert_eq!(issue_on_attach.status, StatusCode::FORBIDDEN);
    assert_eq!(
        issue_on_attach.json["error"]["code"],
        "local_ingress_required"
    );
    let token_on_attach = send_req(
        attach_port,
        "GET",
        "/api/snapshot",
        &[
            ("host", &attach_host),
            ("origin", &attach_origin),
            ("authorization", &local_auth),
        ],
        None,
    )
    .await;
    assert_eq!(token_on_attach.status, StatusCode::UNAUTHORIZED);
    let wrong_origin_resp = send_req(
        attach_port,
        "GET",
        "/api/snapshot",
        &[
            ("host", &attach_host),
            ("origin", "http://127.0.0.1:1"),
            ("cookie", &cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(wrong_origin_resp.status, StatusCode::FORBIDDEN);
    let caps_on_attach = send_req(
        attach_port,
        "GET",
        "/api/snapshot",
        &[
            ("host", &attach_host),
            ("origin", &attach_origin),
            ("cookie", &cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(caps_on_attach.status, StatusCode::OK);
    assert_eq!(
        caps_on_attach.json["capabilities"]["sshAttachEnabled"],
        true
    );
    assert_eq!(
        caps_on_attach.json["capabilities"]["os"],
        std::env::consts::OS
    );
    assert_eq!(
        caps_on_attach.json["capabilities"]["arch"],
        std::env::consts::ARCH
    );
    non_headless_attach.shutdown().await;

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ssh_attach_e2e_auth_ws_tailscale_and_sign_out() {
    let root = temp_dir("e2e");
    let web_dir = root.join("web");
    fs::create_dir_all(&web_dir).expect("mkdir web");
    fs::write(
        web_dir.join("index.html"),
        "<!doctype html><h1>AgentFlow</h1>",
    )
    .expect("write index");
    let state_file = root.join("ts-state.txt");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file);

    let srv = spawn_server_with_tailscale_bin(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::BootHold,
            "inst-cd4-e2e",
            Some(0),
            Some(web_dir),
        ),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn server");

    let (attach_port, _code, exchanged, cookie_pair) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;
    let auth_headers = [
        ("host", FORWARD_HOST),
        ("origin", FORWARD_ORIGIN),
        ("cookie", cookie_pair.as_str()),
    ];

    let disable = json!({"personalAssist":{"replyStyleEnabled":false}});
    let disabled = send_req(
        attach_port,
        "PATCH",
        "/api/settings",
        &auth_headers,
        Some(&disable),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK);
    assert_eq!(disabled.json["personalAssist"]["replyStyleEnabled"], false);
    let current = send_req(attach_port, "GET", "/api/settings", &auth_headers, None).await;
    assert_eq!(current.status, StatusCode::OK);
    assert_eq!(current.json["personalAssist"]["replyStyleEnabled"], false);
    let enable = json!({"personalAssist":{"replyStyleEnabled":true}});
    let refused = send_req(
        attach_port,
        "PATCH",
        "/api/settings",
        &auth_headers,
        Some(&enable),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text);
    assert_eq!(refused.json["error"]["code"], "reply_style_unavailable");
    let blocked = send_req(
        attach_port,
        "GET",
        "/api/personal-assist/context",
        &auth_headers,
        None,
    )
    .await;
    assert_eq!(
        blocked.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        blocked.text
    );
    assert_eq!(blocked.json["error"]["code"], "capability_unavailable");
    assert_eq!(blocked.json["error"]["reason"], "disabled");

    let ui = send_req(attach_port, "GET", "/", &auth_headers, None).await;
    assert_eq!(ui.status, StatusCode::OK);
    assert!(ui.text.contains("AgentFlow"));

    let snap = send_req(attach_port, "GET", "/api/snapshot", &auth_headers, None).await;
    assert_eq!(snap.status, StatusCode::OK, "snap: {}", snap.text);

    let host_status = send_req(attach_port, "GET", "/api/host/status", &auth_headers, None).await;
    assert_eq!(host_status.status, StatusCode::OK);
    assert_eq!(host_status.json["mode"].as_str(), Some("boot-hold"));
    assert_eq!(
        host_status.json["instanceId"].as_str(),
        Some("inst-cd4-e2e")
    );

    let net = send_req(attach_port, "GET", "/api/network", &auth_headers, None).await;
    assert_eq!(net.status, StatusCode::OK);
    assert_eq!(net.json["remote"], true, "ssh-attach network: {}", net.text);
    assert_eq!(net.json["listening"], "loopback");
    assert!(!net.json["addresses"].as_array().unwrap().is_empty());
    assert!(!net.json["candidates"].as_array().unwrap().is_empty());

    let local_auth = format!("Bearer {TEST_TOKEN}");
    let local_net = send_req(
        srv.port(),
        "GET",
        "/api/network",
        &[("authorization", &local_auth)],
        None,
    )
    .await;
    assert_eq!(local_net.status, StatusCode::OK);
    assert_eq!(local_net.json["remote"], false);

    let attach_loopback_pair = send_req(
        attach_port,
        "POST",
        "/api/network/mobile-pair",
        &auth_headers,
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(
        attach_loopback_pair.status,
        StatusCode::FORBIDDEN,
        "remote ssh-attach must refuse allowLoopback: {}",
        attach_loopback_pair.text
    );
    assert_eq!(
        attach_loopback_pair.json["error"]["code"],
        "local_ingress_required"
    );

    let devices = net.json["devices"].as_array().expect("devices array");
    assert!(
        devices.iter().any(|d| {
            d["id"].as_str() == Some(exchanged.session_id.as_str())
                && d["current"].as_bool() == Some(true)
                && d.get("tokenHash").is_none()
        }),
        "expected current attach session in devices: {}",
        net.text
    );

    let ts_enable = send_req(
        attach_port,
        "POST",
        "/api/network/tailscale/enable",
        &auth_headers,
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        ts_enable.status,
        StatusCode::OK,
        "ts enable: {}",
        ts_enable.text
    );
    let ts_pair = send_req(
        attach_port,
        "POST",
        "/api/network/tailscale/pair",
        &auth_headers,
        Some(&json!({ "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(ts_pair.status, StatusCode::OK, "ts pair: {}", ts_pair.text);

    let mut ws_req = format!("ws://127.0.0.1:{attach_port}/ws")
        .into_client_request()
        .expect("ws req");
    ws_req
        .headers_mut()
        .insert(HOST, FORWARD_HOST.parse().expect("host"));
    ws_req
        .headers_mut()
        .insert(ORIGIN, FORWARD_ORIGIN.parse().expect("origin"));
    ws_req
        .headers_mut()
        .insert(COOKIE, cookie_pair.parse().expect("cookie"));
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect on ssh-attach");
    let first_msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("ws hello timeout")
        .expect("ws frame")
        .expect("ws ok");
    let hello: Value = serde_json::from_str(&first_msg.into_text().expect("text")).expect("json");
    assert_eq!(hello["type"].as_str(), Some("hello"));

    ws.send(Message::Text(
        json!({ "type": "ping", "id": "cd4-ping" })
            .to_string()
            .into(),
    ))
    .await
    .expect("send ping");
    let pong_msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("ws pong timeout")
        .expect("ws frame")
        .expect("ws ok");
    let pong: Value = serde_json::from_str(&pong_msg.into_text().expect("text")).expect("json");
    assert_eq!(pong["type"].as_str(), Some("pong"));

    let sign_out = send_req(
        attach_port,
        "POST",
        "/api/auth/sign-out",
        &auth_headers,
        Some(&json!({})),
    )
    .await;
    assert_eq!(sign_out.status, StatusCode::OK);
    let (_, clear_cookie) =
        extract_set_cookie(&sign_out.headers, &format!("codeden_attach_{attach_port}"));
    assert!(clear_cookie.contains("Max-Age=0"), "clear: {clear_cookie}");

    let ws_closed = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(frame) = ws.next().await {
            match frame {
                Ok(Message::Close(_)) | Err(_) => return true,
                _ => {}
            }
        }
        true
    })
    .await;
    assert!(ws_closed.is_ok(), "ws should close after sign-out");

    let after_sign_out = send_req(attach_port, "GET", "/api/snapshot", &auth_headers, None).await;
    assert_eq!(after_sign_out.status, StatusCode::UNAUTHORIZED);
    let denied = send_req(
        attach_port,
        "PATCH",
        "/api/settings",
        &auth_headers,
        Some(&disable),
    )
    .await;
    assert_eq!(denied.status, StatusCode::UNAUTHORIZED);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ssh_attach_rejects_install_token_replay_expiry_bad_origin_wrong_instance_and_post_restart_cookie()
 {
    let root = temp_dir("negatives");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");

    let probe = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let pinned_attach_port = probe.local_addr().expect("addr").port();
    drop(probe);

    let srv1 = spawn_server(
        make_config(
            &data_dir,
            &lock_dir,
            true,
            HostMode::Normal,
            "inst-srv-1",
            Some(pinned_attach_port),
            None,
        ),
        None,
    )
    .await
    .expect("spawn srv1");
    let (attach_port, used_code, _exchanged1, cookie_pair) =
        issue_and_exchange_attach(&srv1, FORWARD_HOST, FORWARD_ORIGIN).await;
    let local_auth = format!("Bearer {TEST_TOKEN}");
    let install_cookie = format!("codeden_token_{}={TEST_TOKEN}", srv1.port());

    let unauth_issue = send_req(
        srv1.port(),
        "POST",
        "/api/auth/device/issue",
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(unauth_issue.status, StatusCode::UNAUTHORIZED);

    for (path, headers) in [
        (
            "/api/snapshot".to_string(),
            vec![
                ("host", FORWARD_HOST),
                ("origin", FORWARD_ORIGIN),
                ("authorization", local_auth.as_str()),
            ],
        ),
        (
            "/api/snapshot".to_string(),
            vec![
                ("host", FORWARD_HOST),
                ("origin", FORWARD_ORIGIN),
                ("cookie", install_cookie.as_str()),
            ],
        ),
        (
            format!("/api/snapshot?token={TEST_TOKEN}"),
            vec![("host", FORWARD_HOST), ("origin", FORWARD_ORIGIN)],
        ),
    ] {
        let res = send_req(attach_port, "GET", &path, &headers, None).await;
        assert_eq!(
            res.status,
            StatusCode::UNAUTHORIZED,
            "install token on {path}"
        );
        assert!(res.headers.get(SET_COOKIE).is_none());
    }

    let issue_for_tok_reject = send_req(
        srv1.port(),
        "POST",
        "/api/auth/device/issue",
        &[("authorization", &local_auth)],
        Some(&json!({})),
    )
    .await;
    let code_tok_reject = issue_for_tok_reject.json["code"]
        .as_str()
        .unwrap()
        .to_string();

    let ex_with_bearer = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[
            ("host", FORWARD_HOST),
            ("origin", FORWARD_ORIGIN),
            ("authorization", &local_auth),
        ],
        Some(&json!({ "code": code_tok_reject, "instanceId": "inst-srv-1" })),
    )
    .await;
    assert_eq!(ex_with_bearer.status, StatusCode::UNAUTHORIZED);

    let ex_with_cookie = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[
            ("host", FORWARD_HOST),
            ("origin", FORWARD_ORIGIN),
            ("cookie", &install_cookie),
        ],
        Some(&json!({ "code": code_tok_reject, "instanceId": "inst-srv-1" })),
    )
    .await;
    assert_eq!(ex_with_cookie.status, StatusCode::UNAUTHORIZED);

    let replay = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[("host", FORWARD_HOST), ("origin", FORWARD_ORIGIN)],
        Some(&json!({ "code": used_code, "instanceId": "inst-srv-1" })),
    )
    .await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);

    let missing_origin = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[("host", FORWARD_HOST)],
        Some(&json!({ "code": code_tok_reject, "instanceId": "inst-srv-1" })),
    )
    .await;
    assert_eq!(missing_origin.status, StatusCode::FORBIDDEN);

    let bad_origin = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[
            ("host", FORWARD_HOST),
            ("origin", "http://evil.example:54327"),
        ],
        Some(&json!({ "code": code_tok_reject, "instanceId": "inst-srv-1" })),
    )
    .await;
    assert_eq!(bad_origin.status, StatusCode::FORBIDDEN);

    let wrong_inst = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[("host", FORWARD_HOST), ("origin", FORWARD_ORIGIN)],
        Some(&json!({ "code": code_tok_reject, "instanceId": "wrong-instance" })),
    )
    .await;
    assert_eq!(wrong_inst.status, StatusCode::CONFLICT);

    let short_ttl_issue = send_req(
        srv1.port(),
        "POST",
        "/api/auth/device/issue",
        &[("authorization", &local_auth)],
        Some(&json!({ "ttlSeconds": 1 })),
    )
    .await;
    assert_eq!(short_ttl_issue.status, StatusCode::OK);
    let short_code = short_ttl_issue.json["code"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(1150)).await;
    let expired = send_req(
        attach_port,
        "POST",
        "/api/auth/device/exchange",
        &[("host", FORWARD_HOST), ("origin", FORWARD_ORIGIN)],
        Some(&json!({ "code": short_code, "instanceId": "inst-srv-1" })),
    )
    .await;
    assert_eq!(expired.status, StatusCode::UNAUTHORIZED);

    let bad_origin_api = send_req(
        attach_port,
        "GET",
        "/api/snapshot",
        &[
            ("host", FORWARD_HOST),
            ("origin", "http://127.0.0.1:59999"),
            ("cookie", &cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(bad_origin_api.status, StatusCode::FORBIDDEN);

    let mut bad_ws_req = format!("ws://127.0.0.1:{attach_port}/ws")
        .into_client_request()
        .expect("ws req");
    bad_ws_req
        .headers_mut()
        .insert(HOST, FORWARD_HOST.parse().unwrap());
    bad_ws_req
        .headers_mut()
        .insert(ORIGIN, "http://127.0.0.1:59999".parse().unwrap());
    bad_ws_req
        .headers_mut()
        .insert(COOKIE, cookie_pair.parse().unwrap());
    match tokio_tungstenite::connect_async(bad_ws_req).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }
        other => panic!("expected 403 on bad Origin WS upgrade, got {other:?}"),
    }

    let mut unauth_ws_req = format!("ws://127.0.0.1:{attach_port}/ws")
        .into_client_request()
        .expect("ws req");
    unauth_ws_req
        .headers_mut()
        .insert(HOST, FORWARD_HOST.parse().unwrap());
    unauth_ws_req
        .headers_mut()
        .insert(ORIGIN, FORWARD_ORIGIN.parse().unwrap());
    unauth_ws_req
        .headers_mut()
        .insert(AUTHORIZATION, local_auth.parse().unwrap());
    match tokio_tungstenite::connect_async(unauth_ws_req).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }
        other => panic!("expected 401 on install-token WS upgrade, got {other:?}"),
    }

    let (_, _, exchanged2, cookie_pair2) =
        issue_and_exchange_attach(&srv1, FORWARD_HOST, FORWARD_ORIGIN).await;
    let revoke = send_req(
        srv1.port(),
        "DELETE",
        &format!("/api/network/devices/{}", exchanged2.session_id),
        &[("authorization", &local_auth)],
        None,
    )
    .await;
    assert_eq!(revoke.status, StatusCode::OK);
    let after_revoke = send_req(
        attach_port,
        "GET",
        "/api/snapshot",
        &[
            ("host", FORWARD_HOST),
            ("origin", FORWARD_ORIGIN),
            ("cookie", &cookie_pair2),
        ],
        None,
    )
    .await;
    assert_eq!(after_revoke.status, StatusCode::UNAUTHORIZED);

    srv1.shutdown().await;

    let srv2 = spawn_server(
        make_config(
            &data_dir,
            &lock_dir,
            true,
            HostMode::Normal,
            "inst-srv-2",
            Some(pinned_attach_port),
            None,
        ),
        None,
    )
    .await
    .expect("spawn srv2");
    assert_eq!(srv2.ssh_attach_port(), Some(pinned_attach_port));

    let post_restart = send_req(
        pinned_attach_port,
        "GET",
        "/api/snapshot",
        &[
            ("host", FORWARD_HOST),
            ("origin", FORWARD_ORIGIN),
            ("cookie", &cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(post_restart.status, StatusCode::UNAUTHORIZED);

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn per_ingress_security_matrix_across_local_ssh_attach_and_tailscale_remote() {
    let root = temp_dir("matrix");
    let state_file = root.join("ts-state.txt");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file);

    let srv = spawn_server_with_tailscale_bin(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::Normal,
            "inst-matrix",
            Some(0),
            None,
        ),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn server");

    let local_auth = format!("Bearer {TEST_TOKEN}");
    let (attach_port, _code, _exchanged, cookie_pair) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;

    let ts_enable = send_req(
        srv.port(),
        "POST",
        "/api/network/tailscale/enable",
        &[("authorization", &local_auth)],
        Some(&json!({})),
    )
    .await;
    assert_eq!(ts_enable.status, StatusCode::OK, "{}", ts_enable.text);
    let ts_port = ts_enable.json["tsIngressPort"].as_u64().expect("ts port") as u16;

    let ts_pair = send_req(
        srv.port(),
        "POST",
        "/api/network/tailscale/pair",
        &[("authorization", &local_auth)],
        Some(&json!({ "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(ts_pair.status, StatusCode::OK);
    let pair_code = ts_pair.json["code"].as_str().unwrap();
    let env_id = ts_pair.json["environmentId"].as_str().unwrap();

    let ts_exchange = send_req(
        ts_port,
        "POST",
        "/api/auth/pair/exchange",
        &[("host", MAGIC_DNS), ("origin", MAGIC_ORIGIN)],
        Some(&json!({
            "code": pair_code,
            "deviceName": "Owner Phone",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(ts_exchange.status, StatusCode::OK, "{}", ts_exchange.text);
    let mobile_token = ts_exchange.json["sessionToken"]
        .as_str()
        .unwrap()
        .to_string();
    let mobile_auth = format!("Bearer {mobile_token}");

    let local_headers = [("authorization", local_auth.as_str())];
    let attach_headers = [
        ("host", FORWARD_HOST),
        ("origin", FORWARD_ORIGIN),
        ("cookie", cookie_pair.as_str()),
    ];
    let ts_headers = [
        ("host", MAGIC_DNS),
        ("origin", MAGIC_ORIGIN),
        ("authorization", mobile_auth.as_str()),
    ];

    let local_mcp = send_req(srv.port(), "POST", "/mcp", &local_headers, Some(&json!({}))).await;
    assert_ne!(local_mcp.status, StatusCode::NOT_FOUND);
    let attach_mcp = send_req(
        attach_port,
        "POST",
        "/mcp",
        &attach_headers,
        Some(&json!({})),
    )
    .await;
    assert_eq!(attach_mcp.status, StatusCode::NOT_FOUND);
    let ts_mcp = send_req(ts_port, "POST", "/mcp", &ts_headers, Some(&json!({}))).await;
    assert_eq!(ts_mcp.status, StatusCode::NOT_FOUND);

    let mobile_qa_post = send_req(
        ts_port,
        "POST",
        "/api/qa-evidence",
        &ts_headers,
        Some(&json!({ "layer": "release_build", "artifacts": [] })),
    )
    .await;
    assert_eq!(mobile_qa_post.status, StatusCode::FORBIDDEN);
    assert_eq!(mobile_qa_post.json["error"]["code"], "forbidden");

    let mobile_qa_get = send_req(ts_port, "GET", "/api/qa-evidence", &ts_headers, None).await;
    assert_eq!(mobile_qa_get.status, StatusCode::OK);

    let valid_qa_payload = json!({
        "projectId": "proj-ssh",
        "layer": "release_build",
        "hostCli": "codex",
        "build": {
            "platform": "android",
            "packageName": "com.example.ssh",
            "sourceCommitSha": "a".repeat(40),
            "artifactSha256": "b".repeat(64),
            "versionCode": 1,
            "versionName": "1.0.0",
            "buildVariant": "release",
            "producer": "ci"
        },
        "artifacts": []
    });

    let attach_qa_post = send_req(
        attach_port,
        "POST",
        "/api/qa-evidence",
        &attach_headers,
        Some(&valid_qa_payload),
    )
    .await;
    assert_eq!(attach_qa_post.status, StatusCode::CREATED);
    assert!(
        attach_qa_post.json["submittedBy"]
            .as_str()
            .is_some_and(|s| s.starts_with("ssh_attach:")),
        "expected ssh_attach actor, got: {}",
        attach_qa_post.text
    );

    let local_qa_post = send_req(
        srv.port(),
        "POST",
        "/api/qa-evidence",
        &local_headers,
        Some(&valid_qa_payload),
    )
    .await;
    assert_eq!(local_qa_post.status, StatusCode::CREATED);
    assert_eq!(
        local_qa_post.json["submittedBy"],
        "desktop_owner:local-human"
    );

    let local_runner_status =
        send_req(srv.port(), "GET", "/runner/status", &local_headers, None).await;
    assert_eq!(local_runner_status.status, StatusCode::OK);
    for path in ["/runner", "/runner/status"] {
        let a = send_req(attach_port, "GET", path, &attach_headers, None).await;
        assert_eq!(a.status, StatusCode::NOT_FOUND, "attach {path}");
        let t = send_req(ts_port, "GET", path, &ts_headers, None).await;
        assert_eq!(t.status, StatusCode::NOT_FOUND, "ts {path}");
    }

    let local_shutdown_unauth =
        send_req(srv.port(), "POST", "/api/shutdown", &[], Some(&json!({}))).await;
    assert_eq!(local_shutdown_unauth.status, StatusCode::UNAUTHORIZED);
    let attach_shutdown = send_req(
        attach_port,
        "POST",
        "/api/shutdown",
        &attach_headers,
        Some(&json!({})),
    )
    .await;
    assert_eq!(attach_shutdown.status, StatusCode::NOT_FOUND);
    let ts_shutdown = send_req(
        ts_port,
        "POST",
        "/api/shutdown",
        &ts_headers,
        Some(&json!({})),
    )
    .await;
    assert_eq!(ts_shutdown.status, StatusCode::FORBIDDEN);

    let local_secrets = send_req(srv.port(), "GET", "/api/secrets", &local_headers, None).await;
    assert_eq!(local_secrets.status, StatusCode::OK);
    for (method, path, body) in [
        ("GET", "/api/secrets", None),
        (
            "PUT",
            "/api/secrets/test.key",
            Some(json!({ "value": "x" })),
        ),
        ("PUT", "/api/network", Some(json!({ "enabled": true }))),
        ("POST", "/api/network", Some(json!({ "enabled": true }))),
        ("PATCH", "/api/network", Some(json!({ "enabled": true }))),
        ("DELETE", "/api/network", None),
        (
            "POST",
            "/api/network/password",
            Some(json!({ "password": "secret-password" })),
        ),
        ("DELETE", "/api/network/password", None),
        ("GET", "/api/files?path=/etc/hosts", None),
        (
            "PUT",
            "/api/files",
            Some(json!({ "path": "/tmp/a", "content": "x" })),
        ),
        ("GET", "/api/directories?path=/tmp", None),
        ("GET", "/api/fs/list?path=/tmp", None),
    ] {
        let a = send_req(attach_port, method, path, &attach_headers, body.as_ref()).await;
        assert_eq!(a.status, StatusCode::NOT_FOUND, "attach {method} {path}");
        let t = send_req(ts_port, method, path, &ts_headers, body.as_ref()).await;
        assert_eq!(t.status, StatusCode::FORBIDDEN, "ts {method} {path}");
    }

    for (method, path) in [
        ("GET", "/api/./secrets"),
        ("GET", "/api/x/../secrets"),
        ("GET", "/api/%73ecrets"),
        ("GET", "/api/secrets/"),
        ("OPTIONS", "/mcp"),
    ] {
        let bypass = send_req(attach_port, method, path, &attach_headers, None).await;
        assert_eq!(
            bypass.status,
            StatusCode::NOT_FOUND,
            "ssh-attach normalization bypass {method} {path}"
        );
    }

    let local_put_net = send_req(
        srv.port(),
        "PUT",
        "/api/network",
        &local_headers,
        Some(&json!({ "enabled": false })),
    )
    .await;
    assert_eq!(local_put_net.status, StatusCode::OK);

    let local_set_pw = send_req(
        srv.port(),
        "POST",
        "/api/network/password",
        &local_headers,
        Some(&json!({ "password": "maple river quiet orbit" })),
    )
    .await;
    assert_eq!(local_set_pw.status, StatusCode::OK);
    assert_eq!(local_set_pw.json["hasPassword"], true);
    let remote_access_path = root.join("data/remote-access.json");
    let before_del: Value = serde_json::from_str(
        &fs::read_to_string(&remote_access_path).expect("read remote-access before delete"),
    )
    .expect("parse remote-access before delete");
    assert_eq!(before_del["hasPassword"], true);
    assert!(before_del.get("passwordHash").is_some());

    let attach_del_pw = send_req(
        attach_port,
        "DELETE",
        "/api/network/password",
        &attach_headers,
        None,
    )
    .await;
    assert_eq!(attach_del_pw.status, StatusCode::NOT_FOUND);
    let ts_del_pw = send_req(
        ts_port,
        "DELETE",
        "/api/network/password",
        &ts_headers,
        None,
    )
    .await;
    assert_eq!(ts_del_pw.status, StatusCode::FORBIDDEN);
    let after_denied: Value = serde_json::from_str(
        &fs::read_to_string(&remote_access_path).expect("read remote-access after denied delete"),
    )
    .expect("parse remote-access after denied delete");
    assert!(after_denied.get("passwordHash").is_some());

    let local_del_pw = send_req(
        srv.port(),
        "DELETE",
        "/api/network/password",
        &local_headers,
        None,
    )
    .await;
    assert_eq!(local_del_pw.status, StatusCode::OK);
    assert_eq!(local_del_pw.json["ok"], true);
    assert_eq!(local_del_pw.json["hasPassword"], false);
    let after_del: Value = serde_json::from_str(
        &fs::read_to_string(&remote_access_path).expect("read remote-access after delete"),
    )
    .expect("parse remote-access after delete");
    assert_eq!(after_del["hasPassword"], false);
    assert!(after_del.get("passwordHash").is_none());

    let local_del_pw_again = send_req(
        srv.port(),
        "DELETE",
        "/api/network/password",
        &local_headers,
        None,
    )
    .await;
    assert_eq!(local_del_pw_again.status, StatusCode::OK);
    assert_eq!(local_del_pw_again.json["ok"], true);
    assert_eq!(local_del_pw_again.json["hasPassword"], false);

    let legacy_remote_access = json!({
        "schemaVersion": 1,
        "enabled": false,
        "password": {
            "hash": "scrypt$32768$8$1$c2FsdA$aGFzaA",
            "setAt": "2026-11-08T09:00:00.000Z"
        },
        "passwordHash": "deadbeef",
        "passwordSet": true,
        "passwordSetAt": "2026-11-08T09:00:00.000Z",
        "sessions": []
    });
    fs::write(
        &remote_access_path,
        serde_json::to_string(&legacy_remote_access).expect("encode legacy remote-access"),
    )
    .expect("write legacy remote-access");

    let local_get_legacy = send_req(srv.port(), "GET", "/api/network", &local_headers, None).await;
    assert_eq!(local_get_legacy.status, StatusCode::OK);
    assert!(local_get_legacy.json.get("password").is_none());
    assert!(local_get_legacy.json.get("passwordHash").is_none());

    let local_del_legacy = send_req(
        srv.port(),
        "DELETE",
        "/api/network/password",
        &local_headers,
        None,
    )
    .await;
    assert_eq!(local_del_legacy.status, StatusCode::OK);
    assert_eq!(local_del_legacy.json["ok"], true);
    assert_eq!(local_del_legacy.json["hasPassword"], false);

    let after_legacy_del: Value = serde_json::from_str(
        &fs::read_to_string(&remote_access_path).expect("read remote-access after legacy delete"),
    )
    .expect("parse remote-access after legacy delete");
    assert_eq!(after_legacy_del["hasPassword"], false);
    assert!(after_legacy_del.get("password").is_none());
    assert!(after_legacy_del.get("passwordHash").is_none());
    assert!(after_legacy_del.get("passwordSet").is_none());
    assert!(after_legacy_del.get("passwordSetAt").is_none());

    let local_get_after_legacy_del =
        send_req(srv.port(), "GET", "/api/network", &local_headers, None).await;
    assert_eq!(local_get_after_legacy_del.status, StatusCode::OK);
    assert_eq!(local_get_after_legacy_del.json["hasPassword"], false);
    assert!(local_get_after_legacy_del.json.get("password").is_none());
    assert!(
        local_get_after_legacy_del
            .json
            .get("passwordHash")
            .is_none()
    );
    assert!(local_get_after_legacy_del.json.get("passwordSet").is_none());
    assert!(
        local_get_after_legacy_del
            .json
            .get("passwordSetAt")
            .is_none()
    );

    let attach_issue = send_req(
        attach_port,
        "POST",
        "/api/auth/device/issue",
        &attach_headers,
        Some(&json!({})),
    )
    .await;
    assert_eq!(attach_issue.status, StatusCode::FORBIDDEN);
    let ts_issue = send_req(
        ts_port,
        "POST",
        "/api/auth/device/issue",
        &ts_headers,
        Some(&json!({})),
    )
    .await;
    assert_eq!(ts_issue.status, StatusCode::FORBIDDEN);

    let local_exchange = send_req(
        srv.port(),
        "POST",
        "/api/auth/device/exchange",
        &local_headers,
        Some(&json!({ "code": "afd_any" })),
    )
    .await;
    assert_eq!(local_exchange.status, StatusCode::FORBIDDEN);
    let ts_dev_exchange = send_req(
        ts_port,
        "POST",
        "/api/auth/device/exchange",
        &ts_headers,
        Some(&json!({ "code": "afd_any" })),
    )
    .await;
    assert_eq!(ts_dev_exchange.status, StatusCode::FORBIDDEN);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ssh_attach_live_ws_closes_when_session_ttl_expires() {
    let root = temp_dir("ws-ttl");
    let srv = spawn_server(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::Normal,
            "inst-ws-ttl",
            Some(0),
            None,
        ),
        None,
    )
    .await
    .expect("spawn server");
    srv.set_test_attach_session_ttl(Duration::from_millis(250));

    let (attach_port, _code, _exchanged, cookie_pair) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;

    let mut ws_req = format!("ws://127.0.0.1:{attach_port}/ws")
        .into_client_request()
        .expect("ws req");
    ws_req
        .headers_mut()
        .insert(HOST, FORWARD_HOST.parse().expect("host"));
    ws_req
        .headers_mut()
        .insert(ORIGIN, FORWARD_ORIGIN.parse().expect("origin"));
    ws_req
        .headers_mut()
        .insert(COOKIE, cookie_pair.parse().expect("cookie"));
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect on ssh-attach");
    let first_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("ws hello timeout")
        .expect("ws frame")
        .expect("ws ok");
    let hello: Value = serde_json::from_str(&first_msg.into_text().expect("text")).expect("json");
    assert_eq!(hello["type"].as_str(), Some("hello"));

    let closed = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(frame) = ws.next().await {
            match frame {
                Ok(Message::Close(_)) | Err(_) => return true,
                _ => {}
            }
        }
        true
    })
    .await;
    assert!(
        closed.is_ok(),
        "live attach WS must close automatically when session TTL expires"
    );

    let after_ttl = send_req(
        attach_port,
        "GET",
        "/api/snapshot",
        &[
            ("host", FORWARD_HOST),
            ("origin", FORWARD_ORIGIN),
            ("cookie", cookie_pair.as_str()),
        ],
        None,
    )
    .await;
    assert_eq!(after_ttl.status, StatusCode::UNAUTHORIZED);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ssh_attach_session_cannot_revoke_mobile_devices() {
    let root = temp_dir("attach-revoke");
    let srv = spawn_server(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::Normal,
            "inst-attach-revoke",
            Some(0),
            None,
        ),
        None,
    )
    .await
    .expect("spawn server");
    let (attach_port, _code, _exchanged, cookie_pair) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;

    let local_auth = format!("Bearer {TEST_TOKEN}");
    let issued = send_req(
        srv.port(),
        "POST",
        "/api/network/mobile-pair",
        &[("authorization", &local_auth)],
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.text);
    let exchanged = send_req(
        srv.port(),
        "POST",
        "/api/auth/pair/exchange",
        &[],
        Some(&json!({
            "code": issued.json["code"],
            "env": issued.json["environmentId"],
            "deviceId": "dev-phone-a",
            "deviceName": "dev-phone-a",
            "platform": "ios",
        })),
    )
    .await;
    assert_eq!(exchanged.status, StatusCode::OK, "{}", exchanged.text);
    let session_id = exchanged.json["sessionId"].as_str().expect("sessionId");
    let mobile_auth = format!(
        "Bearer {}",
        exchanged.json["sessionToken"]
            .as_str()
            .expect("sessionToken")
    );

    let attach_headers = [
        ("host", FORWARD_HOST),
        ("origin", FORWARD_ORIGIN),
        ("cookie", cookie_pair.as_str()),
    ];
    for target in [session_id, "current"] {
        let refused = send_req(
            attach_port,
            "DELETE",
            &format!("/api/mobile/devices/{target}"),
            &attach_headers,
            None,
        )
        .await;
        assert_eq!(
            refused.status,
            StatusCode::FORBIDDEN,
            "{target}: {}",
            refused.text
        );
    }
    for path in [
        format!("/api/network/devices/{session_id}"),
        "/api/network/devices".to_string(),
    ] {
        let refused = send_req(attach_port, "DELETE", &path, &attach_headers, None).await;
        assert_eq!(
            refused.status,
            StatusCode::NOT_FOUND,
            "{path}: {}",
            refused.text
        );
    }

    let alive = send_req(
        srv.port(),
        "GET",
        "/api/snapshot",
        &[("authorization", &mobile_auth)],
        None,
    )
    .await;
    assert_eq!(alive.status, StatusCode::OK, "mobile session must survive");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ssh_attach_session_opens_a_working_server_terminal() {
    let root = temp_dir("attach-pty");
    let srv = spawn_server(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::Normal,
            "inst-attach-pty",
            Some(0),
            None,
        ),
        None,
    )
    .await
    .expect("spawn server");
    let (attach_port, _code, _exchanged, cookie_pair) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;

    let mut request =
        format!("ws://127.0.0.1:{attach_port}/ws/pty?command=/bin/sh&cols=80&rows=24")
            .into_client_request()
            .expect("terminal request");
    for (name, value) in [
        (HOST, FORWARD_HOST),
        (ORIGIN, FORWARD_ORIGIN),
        (COOKIE, cookie_pair.as_str()),
    ] {
        request
            .headers_mut()
            .insert(name, value.parse().expect("header"));
    }
    let (mut terminal, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("ssh attach terminal must open");
    terminal
        .send(Message::Text(
            json!({ "type": "input", "data": "printf 'ATTACH_PTY_%s\\n' \"$((3+4))\"\n" })
                .to_string()
                .into(),
        ))
        .await
        .expect("terminal input");
    let mut output = String::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !output.contains("ATTACH_PTY_7") {
            let frame = terminal
                .next()
                .await
                .expect("terminal closed")
                .expect("terminal frame");
            output.push_str(frame.to_text().expect("terminal text"));
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no shell output: {output:?}"));
    drop(terminal);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

async fn attach_ws_upgrade_with_delayed_body(
    attach_port: u16,
    cookie_pair: &str,
    before_body: impl std::future::Future<Output = ()>,
) -> (u16, Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect(("127.0.0.1", attach_port))
        .await
        .expect("connect attach port");
    let head = format!(
        "GET /ws/browser HTTP/1.1\r\nHost: {FORWARD_HOST}\r\nOrigin: {FORWARD_ORIGIN}\r\nCookie: {cookie_pair}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nContent-Length: 2\r\nExpect: 100-continue\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.expect("write head");
    let mut interim = Vec::new();
    let mut byte = [0u8; 1];
    while !interim.ends_with(b"\r\n\r\n") {
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut byte))
            .await
            .expect("100 Continue after auth passes")
            .expect("read interim");
        assert_eq!(
            read, 1,
            "connection closed before 100 Continue: {interim:?}"
        );
        interim.push(byte[0]);
    }
    assert!(
        interim.starts_with(b"HTTP/1.1 100"),
        "server must start reading the body only after auth passes: {}",
        String::from_utf8_lossy(&interim)
    );
    before_body.await;
    stream.write_all(b"{}").await.expect("write body");
    let mut raw = Vec::new();
    let mut buf = vec![0u8; 4096];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .expect("response before timeout")
            .expect("read");
        if read == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..read]);
    }
    let text = String::from_utf8_lossy(&raw).to_string();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line in {text:?}"));
    let body = text
        .split_once("\r\n\r\n")
        .and_then(|(_, body)| serde_json::from_str(body).ok())
        .unwrap_or(Value::Null);
    (status, body)
}

#[tokio::test]
async fn ssh_attach_ws_revoked_mid_request_gets_401_before_capability_gate() {
    let root = temp_dir("ws-revoke-gate");
    let srv = spawn_server(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::Normal,
            "inst-ws-revoke-gate",
            Some(0),
            None,
        ),
        None,
    )
    .await
    .expect("spawn server");

    srv.set_test_live_browser_bin(None).await;
    let (attach_port, _code, exchanged, cookie_pair) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;

    let (status, body) =
        attach_ws_upgrade_with_delayed_body(attach_port, &cookie_pair, async {}).await;
    assert_eq!(status, 503, "{body}");
    assert_eq!(body["error"]["capability"], "workbench.browser", "{body}");

    let state = srv.state();
    let session_id = exchanged.session_id.clone();
    let (status, body) = attach_ws_upgrade_with_delayed_body(attach_port, &cookie_pair, async {
        assert!(state.ssh_attach.revoke_session(&session_id));
    })
    .await;
    assert_eq!(status, 401, "{body}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

async fn open_attach_sse(
    attach_port: u16,
    path: &str,
    cookie_pair: &str,
) -> (StatusCode, hyper::body::Incoming) {
    let stream = TcpStream::connect(("127.0.0.1", attach_port))
        .await
        .expect("connect attach sse");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("attach sse handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method("GET")
        .uri(path)
        .header(HOST, FORWARD_HOST)
        .header(ORIGIN, FORWARD_ORIGIN)
        .header(COOKIE, cookie_pair)
        .body(Full::new(bytes::Bytes::new()))
        .expect("attach sse req");
    let resp = sender.send_request(req).await.expect("send attach sse");
    (resp.status(), resp.into_body())
}

async fn read_attach_sse_until(body: &mut hyper::body::Incoming, needle: &str) -> String {
    let mut buf = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let chunk = frame.expect("sse frame").into_data().expect("sse data");
            buf.push_str(&String::from_utf8_lossy(&chunk));
            if buf.contains(needle) {
                return;
            }
        }
        panic!("attach SSE closed before {needle:?}: {buf}");
    })
    .await
    .expect("attach SSE timeout");
    buf
}

async fn assert_attach_sse_closed_without_data(body: &mut hyper::body::Incoming) {
    let mut trailing = String::new();
    tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(frame) = body.frame().await {
            match frame {
                Ok(frame) => {
                    if let Ok(data) = frame.into_data() {
                        trailing.push_str(&String::from_utf8_lossy(&data));
                    }
                }
                Err(_) => break,
            }
        }
    })
    .await
    .expect("revoked attach SSE still open");
    assert!(
        trailing.is_empty(),
        "revoked attach SSE delivered trailing data: {trailing:?}"
    );
}

#[tokio::test]
async fn ssh_attach_revocation_terminates_live_sse_and_blocks_ws_ticket() {
    let root = temp_dir("attach-sse-revoke");
    let home = root.join("home");
    let bin = root.join("bin");
    fs::create_dir_all(&home).expect("mkdir home");
    fs::create_dir_all(&bin).expect("mkdir bin");
    let srv = spawn_server_isolated(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::Normal,
            "inst-attach-sse-revoke",
            Some(0),
            None,
        ),
        home,
        bin,
    )
    .await
    .expect("spawn server");
    let main_port = srv.port();

    let created_bot = send_req(
        main_port,
        "POST",
        "/api/bots",
        &[("authorization", &format!("Bearer {TEST_TOKEN}"))],
        Some(&json!({
            "botId": "bot-attach-c49",
            "slug": "bot-attach-c49",
            "displayName": "Attach Revoke Bot",
            "kind": "specialist",
            "role": "upstream_radar",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(
        created_bot.status,
        StatusCode::CREATED,
        "{}",
        created_bot.text
    );

    let (attach_port, _code_a, ex_a, cookie_a) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;
    let (_attach_port_b, _code_b, _ex_b, cookie_b) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;

    let headers_a = [
        ("host", FORWARD_HOST),
        ("origin", FORWARD_ORIGIN),
        ("cookie", cookie_a.as_str()),
    ];
    let headers_b = [
        ("host", FORWARD_HOST),
        ("origin", FORWARD_ORIGIN),
        ("cookie", cookie_b.as_str()),
    ];

    let ticket_attempt = send_req(
        attach_port,
        "POST",
        "/api/auth/ws-ticket",
        &headers_a,
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        ticket_attempt.status,
        StatusCode::FORBIDDEN,
        "attach must not mint local ws tickets: {}",
        ticket_attempt.text
    );

    let connect_attach_ws = |cookie: &str| {
        let mut req = format!("ws://127.0.0.1:{attach_port}/ws")
            .into_client_request()
            .expect("ws req");
        req.headers_mut()
            .insert(HOST, FORWARD_HOST.parse().expect("host"));
        req.headers_mut()
            .insert(ORIGIN, FORWARD_ORIGIN.parse().expect("origin"));
        req.headers_mut()
            .insert(COOKIE, cookie.parse().expect("cookie"));
        async move {
            let (mut ws, _) = tokio_tungstenite::connect_async(req)
                .await
                .expect("connect attach ws");
            let hello = tokio::time::timeout(Duration::from_secs(5), ws.next())
                .await
                .expect("hello timeout")
                .expect("hello frame")
                .expect("hello ok");
            let parsed: Value =
                serde_json::from_str(&hello.into_text().expect("text")).expect("json");
            assert_eq!(parsed["type"], "hello");
            ws
        }
    };

    let mut ws_a = connect_attach_ws(&cookie_a).await;
    let mut ws_b = connect_attach_ws(&cookie_b).await;

    let (st, mut sse_a_agui) = open_attach_sse(
        attach_port,
        "/api/ag-ui/bots/bot-attach-c49/stream",
        &cookie_a,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    read_attach_sse_until(&mut sse_a_agui, "bot.created").await;

    let (st, mut sse_a_comp) = open_attach_sse(
        attach_port,
        "/api/bots/bot-attach-c49/computer/stream",
        &cookie_a,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    read_attach_sse_until(&mut sse_a_comp, "id: g:").await;

    let (st, mut sse_b_agui) = open_attach_sse(
        attach_port,
        "/api/ag-ui/bots/bot-attach-c49/stream",
        &cookie_b,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    read_attach_sse_until(&mut sse_b_agui, "bot.created").await;

    let revoke_a = send_req(
        main_port,
        "DELETE",
        &format!("/api/network/devices/{}", ex_a.session_id),
        &[("authorization", &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(revoke_a.status, StatusCode::OK, "{}", revoke_a.text);
    assert_eq!(revoke_a.json["revoked"], true);

    let patched = send_req(
        main_port,
        "PATCH",
        "/api/bots/bot-attach-c49",
        &[("authorization", &format!("Bearer {TEST_TOKEN}"))],
        Some(&json!({ "displayName": "After Attach Revoke" })),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.text);

    assert_attach_sse_closed_without_data(&mut sse_a_agui).await;
    assert_attach_sse_closed_without_data(&mut sse_a_comp).await;
    let ws_a_closed = tokio::time::timeout(Duration::from_secs(2), ws_a.next())
        .await
        .expect("revoked attach WS still open");
    assert!(
        matches!(ws_a_closed, None | Some(Ok(Message::Close(_)) | Err(_))),
        "revoked attach WS received data: {ws_a_closed:?}"
    );

    let b_sse = read_attach_sse_until(&mut sse_b_agui, "bot.updated").await;
    assert!(b_sse.contains("bot-attach-c49"));
    ws_b.send(Message::Text(
        json!({ "type": "ping", "id": "b-alive" })
            .to_string()
            .into(),
    ))
    .await
    .expect("ping b");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let msg = ws_b.next().await.expect("b ws open").expect("b frame");
            let parsed: Value =
                serde_json::from_str(&msg.into_text().expect("text")).expect("json");
            if parsed["type"] == "pong" && parsed["id"] == "b-alive" {
                break;
            }
        }
    })
    .await
    .expect("device B pong");

    let (st_a_retry, _) = open_attach_sse(
        attach_port,
        "/api/ag-ui/bots/bot-attach-c49/stream",
        &cookie_a,
    )
    .await;
    assert_eq!(st_a_retry, StatusCode::UNAUTHORIZED);
    let snap_a = send_req(attach_port, "GET", "/api/snapshot", &headers_a, None).await;
    assert_eq!(snap_a.status, StatusCode::UNAUTHORIZED);

    let sign_out_b = send_req(
        attach_port,
        "POST",
        "/api/auth/sign-out",
        &headers_b,
        Some(&json!({})),
    )
    .await;
    assert_eq!(sign_out_b.status, StatusCode::OK);
    assert_attach_sse_closed_without_data(&mut sse_b_agui).await;
    let ws_b_closed = tokio::time::timeout(Duration::from_secs(2), ws_b.next())
        .await
        .expect("signed-out attach WS still open");
    assert!(
        matches!(ws_b_closed, None | Some(Ok(Message::Close(_)) | Err(_))),
        "signed-out attach WS received data: {ws_b_closed:?}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ssh_attach_revocation_and_sign_out_terminate_active_workbench_browser_ws() {
    let root = temp_dir("attach-browser-ws-revoke");
    let home = root.join("home");
    let bin = root.join("bin");
    let repo = root.join("repo");
    fs::create_dir_all(&home).expect("mkdir home");
    fs::create_dir_all(&bin).expect("mkdir bin");
    fs::create_dir_all(&repo).expect("mkdir repo");
    let fake_browser = bin.join("fake-browser");
    fs::write(&fake_browser, "#!/bin/sh\nexit 0\n").expect("write fake browser");
    fs::set_permissions(&fake_browser, fs::Permissions::from_mode(0o755))
        .expect("chmod fake browser");

    let srv = spawn_server_isolated(
        make_config(
            &root.join("data"),
            &root.join("lock"),
            true,
            HostMode::Normal,
            "inst-attach-browser-ws-revoke",
            Some(0),
            None,
        ),
        home,
        bin,
    )
    .await
    .expect("spawn server");
    srv.set_test_live_browser_bin(Some(fake_browser)).await;
    let main_port = srv.port();
    let owner_auth = format!("Bearer {TEST_TOKEN}");

    let created_project = send_req(
        main_port,
        "POST",
        "/api/projects",
        &[("authorization", owner_auth.as_str())],
        Some(&json!({
            "name": "wb-revoke-proj",
            "path": repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(
        created_project.status,
        StatusCode::CREATED,
        "{}",
        created_project.text
    );
    let project_id = created_project.json["project"]["id"]
        .as_str()
        .or_else(|| created_project.json["id"].as_str())
        .expect("project id")
        .to_string();

    let created_session = send_req(
        main_port,
        "POST",
        "/api/sessions",
        &[("authorization", owner_auth.as_str())],
        Some(&json!({
            "projectId": project_id,
            "title": "WB Browser Revoke Session"
        })),
    )
    .await;
    assert_eq!(
        created_session.status,
        StatusCode::CREATED,
        "{}",
        created_session.text
    );
    let session_id = created_session.json["session"]["id"]
        .as_str()
        .or_else(|| created_session.json["id"].as_str())
        .expect("session id")
        .to_string();

    let (attach_port, _code_a, ex_a, cookie_a) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;
    let (_attach_port_b, _code_b, _ex_b, cookie_b) =
        issue_and_exchange_attach(&srv, FORWARD_HOST, FORWARD_ORIGIN).await;
    let headers_b = [
        ("host", FORWARD_HOST),
        ("origin", FORWARD_ORIGIN),
        ("cookie", cookie_b.as_str()),
    ];

    let browser_ws_path = format!("/ws/browser?sessionId={session_id}");
    let connect_attach_browser_ws = |cookie: &str| {
        let mut req = format!("ws://127.0.0.1:{attach_port}{browser_ws_path}")
            .into_client_request()
            .expect("attach browser ws req");
        req.headers_mut()
            .insert(HOST, FORWARD_HOST.parse().expect("host"));
        req.headers_mut()
            .insert(ORIGIN, FORWARD_ORIGIN.parse().expect("origin"));
        req.headers_mut()
            .insert(COOKIE, cookie.parse().expect("cookie"));
        async move {
            let (mut ws, _) = tokio_tungstenite::connect_async(req)
                .await
                .expect("connect attach /ws/browser");
            let state_frame = tokio::time::timeout(Duration::from_secs(5), ws.next())
                .await
                .expect("initial browser state timeout")
                .expect("initial browser state frame")
                .expect("initial browser state ok");
            let parsed: Value = serde_json::from_str(&state_frame.into_text().expect("state text"))
                .expect("state json");
            assert_eq!(parsed["type"], "state");
            assert_eq!(parsed["open"], false);
            ws
        }
    };

    let mut owner_req = format!("ws://127.0.0.1:{main_port}{browser_ws_path}")
        .into_client_request()
        .expect("owner browser ws req");
    owner_req
        .headers_mut()
        .insert(AUTHORIZATION, owner_auth.parse().expect("owner auth"));
    let (mut ws_owner, _) = tokio_tungstenite::connect_async(owner_req)
        .await
        .expect("connect owner /ws/browser");
    let owner_init = tokio::time::timeout(Duration::from_secs(5), ws_owner.next())
        .await
        .expect("owner browser state timeout")
        .expect("owner browser state frame")
        .expect("owner browser state ok");
    let owner_parsed: Value =
        serde_json::from_str(&owner_init.into_text().expect("owner text")).expect("owner json");
    assert_eq!(owner_parsed["type"], "state");
    assert_eq!(owner_parsed["open"], false);

    let mut ws_a = connect_attach_browser_ws(&cookie_a).await;
    let mut ws_b = connect_attach_browser_ws(&cookie_b).await;

    let revoke_a = send_req(
        main_port,
        "DELETE",
        &format!("/api/network/devices/{}", ex_a.session_id),
        &[("authorization", owner_auth.as_str())],
        None,
    )
    .await;
    assert_eq!(revoke_a.status, StatusCode::OK, "{}", revoke_a.text);
    assert_eq!(revoke_a.json["revoked"], true);

    let ws_a_closed = tokio::time::timeout(Duration::from_secs(2), ws_a.next())
        .await
        .expect("revoked attach /ws/browser still open");
    match ws_a_closed {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(
                frame.code,
                tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Library(4001),
                "revoked attach /ws/browser close frame: {frame:?}"
            );
            assert_eq!(frame.reason.as_str(), "session_revoked");
        }
        other => {
            panic!("revoked attach /ws/browser expected close 4001 session_revoked, got: {other:?}")
        }
    }

    let mut retry_a_req = format!("ws://127.0.0.1:{attach_port}{browser_ws_path}")
        .into_client_request()
        .expect("retry browser ws req");
    retry_a_req
        .headers_mut()
        .insert(HOST, FORWARD_HOST.parse().expect("host"));
    retry_a_req
        .headers_mut()
        .insert(ORIGIN, FORWARD_ORIGIN.parse().expect("origin"));
    retry_a_req
        .headers_mut()
        .insert(COOKIE, cookie_a.parse().expect("cookie"));
    let retry_a = tokio_tungstenite::connect_async(retry_a_req).await;
    assert!(
        retry_a.is_err(),
        "revoked attach cookie must be rejected on new /ws/browser upgrade"
    );

    ws_b.send(Message::Ping(b"browser-b-alive".to_vec().into()))
        .await
        .expect("ping browser ws b");
    let pong_b = tokio::time::timeout(Duration::from_secs(5), ws_b.next())
        .await
        .expect("pong b timeout")
        .expect("pong b open")
        .expect("pong b ok");
    assert_eq!(pong_b, Message::Pong(b"browser-b-alive".to_vec().into()));

    ws_owner
        .send(Message::Ping(b"browser-owner-alive".to_vec().into()))
        .await
        .expect("ping owner browser ws");
    let pong_owner = tokio::time::timeout(Duration::from_secs(5), ws_owner.next())
        .await
        .expect("pong owner timeout")
        .expect("pong owner open")
        .expect("pong owner ok");
    assert_eq!(
        pong_owner,
        Message::Pong(b"browser-owner-alive".to_vec().into())
    );

    let sign_out_b = send_req(
        attach_port,
        "POST",
        "/api/auth/sign-out",
        &headers_b,
        Some(&json!({})),
    )
    .await;
    assert_eq!(sign_out_b.status, StatusCode::OK, "{}", sign_out_b.text);

    let ws_b_closed = tokio::time::timeout(Duration::from_secs(2), ws_b.next())
        .await
        .expect("signed-out attach /ws/browser still open");
    match ws_b_closed {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(
                frame.code,
                tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Library(4001),
                "signed-out attach /ws/browser close frame: {frame:?}"
            );
            assert_eq!(frame.reason.as_str(), "session_revoked");
        }
        other => panic!(
            "signed-out attach /ws/browser expected close 4001 session_revoked, got: {other:?}"
        ),
    }

    let mut retry_b_req = format!("ws://127.0.0.1:{attach_port}{browser_ws_path}")
        .into_client_request()
        .expect("retry browser ws b req");
    retry_b_req
        .headers_mut()
        .insert(HOST, FORWARD_HOST.parse().expect("host"));
    retry_b_req
        .headers_mut()
        .insert(ORIGIN, FORWARD_ORIGIN.parse().expect("origin"));
    retry_b_req
        .headers_mut()
        .insert(COOKIE, cookie_b.parse().expect("cookie"));
    let retry_b = tokio_tungstenite::connect_async(retry_b_req).await;
    assert!(
        retry_b.is_err(),
        "signed-out attach cookie must be rejected on new /ws/browser upgrade"
    );

    ws_owner
        .send(Message::Ping(b"browser-owner-final".to_vec().into()))
        .await
        .expect("ping owner browser ws after sign-out");
    let pong_owner_final = tokio::time::timeout(Duration::from_secs(5), ws_owner.next())
        .await
        .expect("pong owner final timeout")
        .expect("pong owner final open")
        .expect("pong owner final ok");
    assert_eq!(
        pong_owner_final,
        Message::Pong(b"browser-owner-final".to_vec().into())
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
