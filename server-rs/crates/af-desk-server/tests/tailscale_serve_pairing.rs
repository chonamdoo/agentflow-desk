#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::pair_verification_code;
use af_desk_server::server::{RunningServer, spawn_server};
use futures_util::StreamExt;
use http::StatusCode;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use url::Url;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-ts-serve-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-ts".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-ts-serve".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    }
}

async fn spawn_server_with_port_retry(
    data_dir: &Path,
    lock_dir: &Path,
    port: u16,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    const MAX_ATTEMPTS: usize = 20;
    for attempt in 0..MAX_ATTEMPTS {
        let mut restart_cfg = test_config(data_dir, lock_dir);
        restart_cfg.port = port;
        match spawn_server(restart_cfg, None).await {
            Ok(server) => return Ok(server),
            Err(err)
                if attempt + 1 < MAX_ATTEMPTS
                    && err
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::AddrInUse) =>
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(err) => return Err(err),
        }
    }
    unreachable!("loop returns on success, non-AddrInUse error, or final attempt")
}

fn write_executable_script(path: &Path, script: &str) {
    fs::write(path, script).expect("write stub script");
    let mut perms = fs::metadata(path).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

fn write_stub_tailscale(
    dir: &Path,
    name: &str,
    status_json: &str,
    serve_status_json: &str,
    args_log: &Path,
) -> PathBuf {
    let script_path = dir.join(name);
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"{}\"\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           cat <<'JSON'\n\
{}\n\
JSON\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           cat <<'JSON'\n\
{}\n\
JSON\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        args_log.display(),
        status_json,
        serve_status_json
    );
    write_executable_script(&script_path, &script);
    script_path
}

fn write_stateful_stub_tailscale(
    dir: &Path,
    name: &str,
    host: &str,
    status_json: &str,
    state_file: &Path,
    args_log: &Path,
    fail_off: bool,
) -> PathBuf {
    let script_path = dir.join(name);
    let off_exit = if fail_off { "1" } else { "0" };
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"{log}\"\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           cat <<'JSON'\n\
{status_json}\n\
JSON\n\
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
           for a in \"$@\"; do\n\
             if [ \"$a\" = \"off\" ]; then\n\
               if [ \"{off_exit}\" = \"0\" ]; then\n\
                 rm -f \"{state}\"\n\
               else\n\
                 printf 'simulated off failure\\n' >&2\n\
               fi\n\
               exit {off_exit}\n\
             fi\n\
           done\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        log = args_log.display(),
        status_json = status_json,
        state = state_file.display(),
        host = host,
        off_exit = off_exit,
    );
    write_executable_script(&script_path, &script);
    script_path
}

fn assert_canonical_pair_issuance(body: &Value, expected_base: &str, expected_scope: &str) {
    let code = body["code"].as_str().expect("code");
    let env_id = body["environmentId"].as_str().expect("environmentId");
    assert_eq!(body["scope"], expected_scope);
    assert!(body["host"].as_str().is_some_and(|h| !h.is_empty()));
    assert_eq!(body["verificationVersion"], 1);
    assert_eq!(
        body["verificationCode"].as_str(),
        Some(pair_verification_code(code, expected_base, env_id, expected_scope).as_str())
    );
    let pair_uri = Url::parse(body["pairUri"].as_str().expect("pairUri")).expect("parse pairUri");
    assert_eq!(pair_uri.scheme(), "agentflow");
    assert_eq!(pair_uri.host_str(), Some("pair"));
    let params: Vec<(String, String)> = pair_uri.query_pairs().into_owned().collect();
    let keys: Vec<&str> = params.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        ["host", "code", "env", "version", "scope", "expiresAt"]
    );
    let value_of = |key: &str| {
        params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert_eq!(value_of("host"), expected_base);
    assert_eq!(value_of("code"), code);
    assert_eq!(value_of("env"), env_id);
    assert_eq!(value_of("version"), "0.1.0");
    assert_eq!(value_of("scope"), expected_scope);
    let expires_ms: i64 = value_of("expiresAt").parse().expect("expiresAt epoch ms");
    let body_expires_ms =
        chrono::DateTime::parse_from_rfc3339(body["expiresAt"].as_str().expect("expiresAt"))
            .expect("rfc3339 expiresAt")
            .timestamp_millis();
    assert_eq!(expires_ms, body_expires_ms);
}

async fn send_http_with_headers(
    port: u16,
    method: &str,
    path: &str,
    host_header: Option<&str>,
    bearer: Option<&str>,
    extra_headers: &[(&str, &str)],
    json_body: Option<&Value>,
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
    let bytes = match json_body {
        Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
        None => bytes::Bytes::new(),
    };
    let host_val = host_header
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("127.0.0.1:{port}"));
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, host_val);
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if json_body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    for (name, value) in extra_headers {
        builder = builder.header(*name, *value);
    }
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn tailscale_serve_preflight_ingress_pairing_isolation_and_teardown() {
    let root = temp_dir("e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();

    let missing_bin = bin_dir.join("missing-tailscale");
    srv.set_test_tailscale_bin(Some(missing_bin));

    let (st, probe_missing) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale/probe",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(probe_missing["available"], false);
    assert_eq!(probe_missing["running"], false);
    assert_eq!(probe_missing["errorCode"], "tailscale_not_installed");

    let (st, enable_missing) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(enable_missing["error"]["code"], "tailscale_not_installed");

    let stopped_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-stopped",
        r#"{"BackendState":"Stopped","Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        "{}",
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(stopped_stub));

    let (st, enable_stopped) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(enable_stopped["error"]["code"], "tailscale_not_running");

    let no_https_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-no-https",
        r#"{"BackendState":"Running","Self":{"DNSName":"Desk-Mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"],"CapMap":{}}}"#,
        "{}",
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(no_https_stub));

    let (st, probe_no_https) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale/probe",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(probe_no_https["available"], true);
    assert_eq!(probe_no_https["running"], true);
    assert_eq!(probe_no_https["dnsName"], "desk-mac.tailnet.ts.net");
    assert_eq!(probe_no_https["host"], "desk-mac.tailnet.ts.net");
    assert_eq!(probe_no_https["httpsServeEnabled"], false);

    let (st, closed_before_https) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        closed_before_https["error"]["code"],
        "tailscale_not_enabled"
    );
    assert!(closed_before_https.get("pairUri").is_none());

    let (st, pair_before_https) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pair_before_https["loopbackOnly"], true);
    assert_eq!(pair_before_https["tailscaleHttpsEnabled"], false);
    assert_eq!(
        pair_before_https["tailscaleDnsName"],
        "desk-mac.tailnet.ts.net"
    );

    let (st, enable_no_https) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(enable_no_https["error"]["code"], "tailscale_https_disabled");
    let https_msg = enable_no_https["error"]["message"]
        .as_str()
        .expect("https disabled message");
    assert!(https_msg.contains("Tailscale Admin → DNS → Enable HTTPS Certificates"));

    let occupied_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind occupied listener");
    let occupied_port = occupied_listener.local_addr().expect("addr").port();
    let collision_serve_json = format!(
        r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{occupied_port}"}}}}}}}}}}"#
    );
    let collision_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-collision",
        r#"{"BackendState":"Running","Self":{"DNSName":"Desk-Mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"],"CapMap":{"https":[]}}}"#,
        &collision_serve_json,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(collision_stub));

    let (st, enable_collision) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(enable_collision["error"]["code"], "tailscale_route_in_use");
    drop(occupied_listener);

    let (st, pair_when_disabled) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(pair_when_disabled["error"]["code"], "tailscale_not_enabled");

    let serve_state = root.join("serve-state.txt");
    let ready_stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-ready",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"Desk-Mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        false,
    );
    srv.set_test_tailscale_bin(Some(ready_stub));

    let (st, enabled_status) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_status["enabled"], true);
    assert_eq!(enabled_status["available"], true);
    assert_eq!(enabled_status["state"], "serve_ready");
    assert_eq!(enabled_status["host"], "desk-mac.tailnet.ts.net");
    assert_eq!(enabled_status["baseUrl"], "https://desk-mac.tailnet.ts.net");
    assert_eq!(enabled_status["servePort"], 443);
    assert_eq!(enabled_status["httpsServeEnabled"], true);
    let ingress_port = u16::try_from(
        enabled_status["tsIngressPort"]
            .as_u64()
            .expect("tsIngressPort"),
    )
    .expect("valid ingress port");
    assert_ne!(ingress_port, main_port);

    let logged_args = fs::read_to_string(&args_log).expect("read args log");
    let expected_serve_cmd =
        format!("serve --bg --yes --https=443 http://127.0.0.1:{ingress_port}");
    assert!(logged_args.contains(&expected_serve_cmd));

    let (st, ts_pair) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ts_pair["host"], "desk-mac.tailnet.ts.net");
    assert_eq!(ts_pair["baseUrl"], "https://desk-mac.tailnet.ts.net");
    let ts_code = ts_pair["code"].as_str().expect("ts pair code").to_string();
    assert!(ts_code.starts_with("afp_"));
    let ts_pair_uri = Url::parse(ts_pair["pairUri"].as_str().expect("ts pairUri")).expect("url");
    let ts_pair_host_param = ts_pair_uri
        .query_pairs()
        .find(|(k, _)| k == "host")
        .map(|(_, v)| v.into_owned());
    assert_eq!(
        ts_pair_host_param.as_deref(),
        Some("https://desk-mac.tailnet.ts.net")
    );
    assert_canonical_pair_issuance(
        &ts_pair,
        "https://desk-mac.tailnet.ts.net",
        "mobile:standard",
    );
    assert_eq!(ts_pair["host"], "desk-mac.tailnet.ts.net");

    let (st, ts_pair_default) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_canonical_pair_issuance(
        &ts_pair_default,
        "https://desk-mac.tailnet.ts.net",
        "mobile:standard",
    );

    let (st, ts_pair_readonly) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "scope": "mobile:readonly" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_canonical_pair_issuance(
        &ts_pair_readonly,
        "https://desk-mac.tailnet.ts.net",
        "mobile:readonly",
    );

    let (st, mobile_pair) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        mobile_pair["recommendedBaseUrl"],
        "https://desk-mac.tailnet.ts.net"
    );
    assert_eq!(mobile_pair["loopbackOnly"], false);
    assert_eq!(mobile_pair["tailscaleHttpsEnabled"], true);
    assert_canonical_pair_issuance(
        &mobile_pair,
        "https://desk-mac.tailnet.ts.net",
        "mobile:standard",
    );
    assert_eq!(mobile_pair["host"], "desk-mac.tailnet.ts.net");
    let mobile_code = mobile_pair["code"]
        .as_str()
        .expect("mobile pair code")
        .to_string();
    let env_id = mobile_pair["environmentId"]
        .as_str()
        .expect("env id")
        .to_string();

    let (st, env_ts) = send_http_with_headers(
        ingress_port,
        "GET",
        "/.well-known/afdesk/environment",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[("Tailscale-User-Login", "alice@example.com")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(env_ts["tailscaleIngress"], true);

    let (st, unauth_status) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/auth/status",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(unauth_status["authenticated"], false);
    assert!(unauth_status.get("deviceId").is_none());

    let (st, proxy_only_denied) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/snapshot",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[
            ("Tailscale-User-Login", "alice@example.com"),
            ("X-Forwarded-For", "100.64.0.2"),
            ("X-Forwarded-Proto", "https"),
        ],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(proxy_only_denied["error"]["code"], "unauthorized");

    let (st, exchange) = send_http_with_headers(
        ingress_port,
        "POST",
        "/api/auth/pair/exchange",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[
            ("Tailscale-User-Login", "alice@example.com"),
            ("X-Forwarded-For", "100.64.0.2"),
        ],
        Some(&json!({
            "code": mobile_code,
            "deviceName": "iPhone 16 Pro",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let cds_token = exchange["sessionToken"]
        .as_str()
        .expect("cds sessionToken")
        .to_string();
    assert!(cds_token.starts_with("cds_"));
    assert_eq!(exchange["boundHost"], "desk-mac.tailnet.ts.net");

    let (st, ts_snap) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/snapshot",
        Some("DESK-MAC.TAILNET.TS.NET:443"),
        Some(&cds_token),
        &[(ORIGIN.as_str(), "https://desk-mac.tailnet.ts.net")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(ts_snap.get("seq").is_some());

    let (st, auth_status_ok) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/auth/status",
        Some("desk-mac.tailnet.ts.net"),
        Some(&cds_token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(auth_status_ok["authenticated"], true);
    assert_eq!(auth_status_ok["deviceId"], exchange["sessionId"]);

    let (st, ws_ticket_resp) = send_http_with_headers(
        ingress_port,
        "POST",
        "/api/auth/ws-ticket",
        Some("desk-mac.tailnet.ts.net"),
        Some(&cds_token),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ws_ticket = ws_ticket_resp["ticket"].as_str().expect("ws ticket");
    let mut ws_req = format!("ws://127.0.0.1:{ingress_port}/ws?ticket={ws_ticket}")
        .into_client_request()
        .expect("ws req");
    ws_req
        .headers_mut()
        .insert(HOST, "desk-mac.tailnet.ts.net".parse().expect("host"));
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect via tailscale ingress");
    let hello = ws.next().await.expect("hello").expect("hello ok");
    let hello_json: Value = serde_json::from_str(hello.to_text().expect("text")).expect("json");
    assert_eq!(hello_json["type"], "hello");
    let _ = ws.close(None).await;

    let (st, owner_ticket_resp) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let owner_ticket = owner_ticket_resp["ticket"].as_str().expect("owner ticket");
    let mut owner_on_ts_ws = format!("ws://127.0.0.1:{ingress_port}/ws?ticket={owner_ticket}")
        .into_client_request()
        .expect("owner ts ws req");
    owner_on_ts_ws
        .headers_mut()
        .insert(HOST, "desk-mac.tailnet.ts.net".parse().expect("host"));
    match tokio_tungstenite::connect_async(owner_on_ts_ws).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }
        other => panic!("owner local ws ticket must fail on tailscale ingress: {other:?}"),
    }

    let (st, ts_ticket_resp) = send_http_with_headers(
        ingress_port,
        "POST",
        "/api/auth/ws-ticket",
        Some("desk-mac.tailnet.ts.net"),
        Some(&cds_token),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ts_ticket = ts_ticket_resp["ticket"].as_str().expect("ts ticket");
    let ts_ticket_on_local = format!("ws://127.0.0.1:{main_port}/ws?ticket={ts_ticket}")
        .into_client_request()
        .expect("ts ticket local ws req");
    match tokio_tungstenite::connect_async(ts_ticket_on_local).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }
        other => panic!("tailscale mobile ws ticket must fail on local ingress: {other:?}"),
    }
    let mut ts_ticket_on_ts = format!("ws://127.0.0.1:{ingress_port}/ws?ticket={ts_ticket}")
        .into_client_request()
        .expect("ts ticket ts ws req");
    ts_ticket_on_ts
        .headers_mut()
        .insert(HOST, "desk-mac.tailnet.ts.net".parse().expect("host"));
    let (mut ws_ts_ok, _) = tokio_tungstenite::connect_async(ts_ticket_on_ts)
        .await
        .expect("wrong-host probe must not burn valid tailscale ticket");
    let hello_ok = ws_ts_ok.next().await.expect("hello").expect("hello ok");
    let hello_ok_json: Value =
        serde_json::from_str(hello_ok.to_text().expect("text")).expect("json");
    assert_eq!(hello_ok_json["type"], "hello");
    let _ = ws_ts_ok.close(None).await;

    let (st, _) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/snapshot",
        Some("evil.ts.net"),
        Some(&cds_token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/snapshot",
        Some("desk-mac.tailnet.ts.net"),
        Some(&cds_token),
        &[(ORIGIN.as_str(), "https://evil.example")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, owner_on_ts) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/snapshot",
        Some("desk-mac.tailnet.ts.net"),
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(owner_on_ts["error"]["code"], "unauthorized");

    let (st, owner_query_on_ts) = send_http_with_headers(
        ingress_port,
        "GET",
        &format!("/api/snapshot?token={TEST_TOKEN}"),
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, net_on_ts) = send_http_with_headers(
        ingress_port,
        "GET",
        "/api/network/tailscale",
        Some("desk-mac.tailnet.ts.net"),
        Some(&cds_token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(net_on_ts["error"]["code"], "forbidden");
    let _ = owner_query_on_ts;

    let (st, local_proxy_rejected) = send_http_with_headers(
        main_port,
        "GET",
        "/api/snapshot",
        None,
        Some(TEST_TOKEN),
        &[("Tailscale-User-Login", "alice@example.com")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let _ = local_proxy_rejected;

    let (st, local_xff_rejected) = send_http_with_headers(
        main_port,
        "GET",
        "/api/snapshot",
        None,
        Some(TEST_TOKEN),
        &[("X-Forwarded-For", "100.64.0.2")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let _ = local_xff_rejected;

    let (st, disabled_status) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(disabled_status["enabled"], false);
    assert_eq!(disabled_status["state"], "disabled");

    let logged_after_disable = fs::read_to_string(&args_log).expect("read args log");
    assert!(logged_after_disable.contains("serve --https=443 --set-path=/ off"));

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        TcpStream::connect(("127.0.0.1", ingress_port))
            .await
            .is_err(),
        "dedicated tailscale ingress listener must close on disable"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_status_clears_stale_last_error_on_recovery_and_enables() {
    let root = temp_dir("recovery");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();

    let stopped_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-stopped",
        r#"{"BackendState":"Stopped","Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        "{}",
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(stopped_stub));

    let (st, enable_stopped) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(enable_stopped["error"]["code"], "tailscale_not_running");

    let (st, status_while_stopped) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        status_while_stopped["lastError"]["code"],
        "tailscale_not_running"
    );
    assert_eq!(status_while_stopped["httpsServeEnabled"], false);

    let serve_state = root.join("serve-state.txt");
    let ready_stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-ready",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        false,
    );
    srv.set_test_tailscale_bin(Some(ready_stub));

    let (st, refreshed_status) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(refreshed_status["lastError"].is_null());
    assert_eq!(refreshed_status["httpsServeEnabled"], true);

    let (st, enabled_status) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_status["enabled"], true);
    assert_eq!(enabled_status["baseUrl"], "https://desk-mac.tailnet.ts.net");
    assert!(enabled_status["lastError"].is_null());

    let (st, disabled_status) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(disabled_status["enabled"], false);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_enable_auto_runs_up_when_stopped_and_logged_in() {
    let root = temp_dir("autoup");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let up_flag = root.join("tailscale-is-up");
    let serve_state = root.join("serve-state.txt");

    let stub_path = bin_dir.join("tailscale-autoup");
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"{}\"\n\
         if [ \"$1\" = \"up\" ]; then\n\
           : > \"{}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           if [ -f \"{}\" ]; then\n\
             cat <<'JSON'\n\
{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\n\
JSON\n\
           else\n\
             cat <<'JSON'\n\
{{\"BackendState\":\"Stopped\",\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\n\
JSON\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{}\"\n\
             printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
           else\n\
             printf '{{}}\\n'\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
           sp=\"${{4#--https=}}\"\n\
           printf '%s|%s\\n' \"$sp\" \"$5\" > \"{}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           rm -f \"{}\"\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        args_log.display(),
        up_flag.display(),
        up_flag.display(),
        serve_state.display(),
        serve_state.display(),
        serve_state.display(),
        serve_state.display()
    );
    write_executable_script(&stub_path, &script);

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub_path));

    let (st, enabled_status) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_status["enabled"], true);
    assert_eq!(enabled_status["baseUrl"], "https://desk-mac.tailnet.ts.net");

    let logged_args = fs::read_to_string(&args_log).expect("read args log");
    let lines: Vec<&str> = logged_args.lines().collect();
    let up_idx = lines
        .iter()
        .position(|line| *line == "up")
        .expect("args log must contain up");
    let serve_idx = lines
        .iter()
        .position(|line| line.starts_with("serve --bg --yes --https=443"))
        .expect("args log must contain serve --bg --yes --https=443");
    assert!(up_idx < serve_idx);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_probe_retries_transient_unavailable_and_needs_login_skips_up() {
    let root = temp_dir("unavailable-needs-login");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let probe_flag = root.join("probe-retried");

    let transient_stub = bin_dir.join("tailscale-transient");
    let transient_script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"{}\"\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           if [ -f \"{}\" ]; then\n\
             cat <<'JSON'\n\
{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\n\
JSON\n\
           else\n\
             : > \"{}\"\n\
             cat <<'JSON'\n\
{{\"BackendState\":\"Unavailable\"}}\n\
JSON\n\
           fi\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        args_log.display(),
        probe_flag.display(),
        probe_flag.display()
    );
    write_executable_script(&transient_stub, &transient_script);

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(transient_stub));

    let (st, probe_res) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale/probe",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(probe_res["running"], true);
    assert_eq!(probe_res["backendState"], "Running");

    let needs_login_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-needs-login",
        r#"{"BackendState":"NeedsLogin","Self":{"DNSName":"","TailscaleIPs":[]}}"#,
        "{}",
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(needs_login_stub));

    let (st, enable_needs_login) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(enable_needs_login["error"]["code"], "tailscale_needs_login");

    let logged_args = fs::read_to_string(&args_log).expect("read args log");
    assert!(!logged_args.lines().any(|line| line == "up"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_owner_persisted_and_reconciled_on_startup_and_check() {
    let root = temp_dir("owner-reconcile");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let serve_state = root.join("serve-state.txt");

    let stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-reconcile",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        false,
    );

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub.clone()));

    let (st, enabled_status) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ingress_port = u16::try_from(
        enabled_status["tsIngressPort"]
            .as_u64()
            .expect("tsIngressPort"),
    )
    .expect("valid ingress port");

    let owner_path = data_dir.join("tailscale-serve-owner.json");
    assert!(owner_path.is_file());
    let owner_json: Value =
        serde_json::from_str(&fs::read_to_string(&owner_path).expect("read owner json"))
            .expect("parse owner json");
    assert_eq!(owner_json["host"], "desk-mac.tailnet.ts.net");
    assert_eq!(owner_json["serve_port"], 443);
    assert_eq!(owner_json["path"], "/");
    assert_eq!(owner_json["ingress_port"], ingress_port);
    assert_eq!(owner_json["pid"], std::process::id());

    let (st, _) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!owner_path.exists());
    srv.shutdown().await;

    let stale_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind stale listener");
    let stale_port = stale_listener.local_addr().expect("addr").port();
    fs::write(&serve_state, format!("443|http://127.0.0.1:{stale_port}\n"))
        .expect("seed serve state");
    fs::write(
        &owner_path,
        serde_json::to_string_pretty(&json!({
            "host": "desk-mac.tailnet.ts.net",
            "serve_port": 443,
            "path": "/",
            "ingress_port": stale_port,
            "pid": 999999u32,
        }))
        .expect("serialize stale owner"),
    )
    .expect("seed owner json");

    let probe_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind port");
    let child_port = probe_listener.local_addr().expect("addr").port();
    drop(probe_listener);

    let token_file = root.join("token");
    fs::write(&token_file, TEST_TOKEN).expect("write token");
    let mut perms = fs::metadata(&token_file).expect("stat").permissions();
    perms.set_mode(0o600);
    fs::set_permissions(&token_file, perms).expect("chmod token");

    let mut child = af_desk_server::git_env::command_tokio_without_git_env(env!(
        "CARGO_BIN_EXE_af-desk-server"
    ))
    .args([
        "--port",
        &child_port.to_string(),
        "--attach-port",
        "0",
        "--token-file",
        token_file.to_str().expect("token path"),
        "--lock-home",
        lock_dir.to_str().expect("lock path"),
        "--data-dir",
        data_dir.to_str().expect("data path"),
        "--migrations-dir",
        migrations_dir().to_str().expect("migrations path"),
    ])
    .env("AFDESK_TAILSCALE_BIN", &stub)
    .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
    .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true)
    .spawn()
    .expect("spawn child");

    let mut ready = false;
    for _ in 0..200 {
        if let Ok(Ok((StatusCode::OK, _))) =
            tokio::time::timeout(Duration::from_millis(200), async {
                if TcpStream::connect(("127.0.0.1", child_port)).await.is_ok() {
                    Ok::<_, ()>(
                        send_http_with_headers(
                            child_port,
                            "GET",
                            "/api/health",
                            None,
                            None,
                            &[],
                            None,
                        )
                        .await,
                    )
                } else {
                    Err(())
                }
            })
            .await
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "child server did not become ready");

    assert!(!owner_path.exists());
    assert!(!serve_state.exists());
    let logged = fs::read_to_string(&args_log).expect("read args log");
    assert!(logged.contains("serve --https=443 --set-path=/ off"));

    let _ = child.start_kill();
    let _ = child.wait().await;
    drop(stale_listener);

    let stale_listener_2 = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind stale listener 2");
    let stale_port_2 = stale_listener_2.local_addr().expect("addr").port();
    fs::write(
        &serve_state,
        format!("443|http://127.0.0.1:{stale_port_2}\n"),
    )
    .expect("seed serve state 2");
    let srv2: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server 2");
    let port2 = srv2.port();
    srv2.set_test_tailscale_bin(Some(stub));
    fs::write(
        &owner_path,
        serde_json::to_string_pretty(&json!({
            "host": "desk-mac.tailnet.ts.net",
            "serve_port": 443,
            "path": "/",
            "ingress_port": stale_port_2,
            "pid": 888888u32,
        }))
        .expect("serialize stale owner 2"),
    )
    .expect("seed owner json 2");

    let (st, enabled_after_reconcile) = send_http_with_headers(
        port2,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_after_reconcile["enabled"], true);
    assert_ne!(
        enabled_after_reconcile["tsIngressPort"].as_u64(),
        Some(u64::from(stale_port_2))
    );

    srv2.shutdown().await;
    drop(stale_listener_2);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_ipv6_localhost_and_foreground_collision_detection() {
    let root = temp_dir("v6-fg-collision");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();

    let mut v4_only_listener = None;
    let mut v4_only_port = 0u16;
    for _ in 0..16 {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind v4 listener");
        let port = listener.local_addr().expect("addr").port();
        if TcpStream::connect(("::1", port)).await.is_err() {
            v4_only_port = port;
            v4_only_listener = Some(listener);
            break;
        }
    }
    let v4_only_listener = v4_only_listener.expect("bind IPv4-only port unused on ::1");
    let fg_serve_json = format!(
        r#"{{"Foreground":{{"sess-fg-1":{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{v4_only_port}"}}}}}}}}}}}}}}"#
    );
    let fg_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-fg-collision",
        r#"{"BackendState":"Running","Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"],"CapMap":{"https":[]}}}"#,
        &fg_serve_json,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(fg_stub));

    let (st, fg_res) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(fg_res["error"]["code"], "tailscale_route_in_use");

    let lh_v4_serve_json = format!(
        r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://localhost:{v4_only_port}"}}}}}}}}}}"#
    );
    let lh_v4_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-localhost-v4-collision",
        r#"{"BackendState":"Running","Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"],"CapMap":{"https":[]}}}"#,
        &lh_v4_serve_json,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(lh_v4_stub));
    let (st, lh_v4_res) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(lh_v4_res["error"]["code"], "tailscale_route_in_use");

    let dead_v6_serve_json = format!(
        r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://[::1]:{v4_only_port}"}}}}}}}}}}"#
    );
    let serve_state = root.join("serve-state-dead-v6.txt");
    let dead_v6_stub = bin_dir.join("tailscale-dead-v6");
    let dead_v6_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"],\"CapMap\":{{\"https\":[]}}}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
           else\n\
             printf '%s\\n' '{dead_json}'\n\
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
        state = serve_state.display(),
        dead_json = dead_v6_serve_json,
    );
    write_executable_script(&dead_v6_stub, &dead_v6_script);
    srv.set_test_tailscale_bin(Some(dead_v6_stub));

    let (st, ok_dead_v6) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ok_dead_v6["enabled"], true);

    let (st, _) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    drop(v4_only_listener);

    let v6_listener = TcpListener::bind(("::1", 0))
        .await
        .expect("bind IPv6 loopback listener for [::1] and localhost collision checks");
    let v6_port = v6_listener.local_addr().expect("v6 addr").port();

    let v6_serve_json = format!(
        r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://[::1]:{v6_port}"}}}}}}}}}}"#
    );
    let v6_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-v6-collision",
        r#"{"BackendState":"Running","Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"],"CapMap":{"https":[]}}}"#,
        &v6_serve_json,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(v6_stub));
    let (st, v6_res) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(v6_res["error"]["code"], "tailscale_route_in_use");

    let localhost_serve_json = format!(
        r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://localhost:{v6_port}"}}}}}}}}}}"#
    );
    let localhost_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-localhost-collision",
        r#"{"BackendState":"Running","Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"],"CapMap":{"https":[]}}}"#,
        &localhost_serve_json,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(localhost_stub));
    let (st, lh_res) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(lh_res["error"]["code"], "tailscale_route_in_use");
    drop(v6_listener);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_status_clears_route_in_use_and_detects_missing_live_route() {
    let root = temp_dir("status-live-verify");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let serve_state = root.join("serve-state.txt");

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();

    let occupied_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind occupied");
    let occupied_port = occupied_listener.local_addr().expect("addr").port();
    let collision_json = format!(
        r#"{{"Web":{{"desk-mac.tailnet.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{occupied_port}"}}}}}}}}}}"#
    );
    let collision_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-collision",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &collision_json,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(collision_stub));

    let (st, enable_err) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(enable_err["error"]["code"], "tailscale_route_in_use");

    let (st, status_during) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_during["lastError"]["code"], "tailscale_route_in_use");

    drop(occupied_listener);

    let (st, status_resolved) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(status_resolved["lastError"].is_null());

    let no_op_serve_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-noop-serve",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        "{}",
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(no_op_serve_stub));
    let (st, enable_unverified) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(enable_unverified["error"]["code"], "tailscale_serve_failed");

    let stateful_stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-stateful",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        false,
    );
    srv.set_test_tailscale_bin(Some(stateful_stub));

    let (st, enabled) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled["enabled"], true);

    fs::remove_file(&serve_state).expect("simulate external serve removal");

    let (st, pair_after_vanish) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(pair_after_vanish["error"]["code"], "tailscale_not_enabled");

    let (st, status_after_vanish) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_after_vanish["enabled"], false);
    assert_eq!(status_after_vanish["state"], "disabled");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_teardown_verifies_ownership_uses_set_path_and_retains_owner_on_failure() {
    let root = temp_dir("teardown-safety");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let serve_state = root.join("serve-state.txt");
    let owner_path = data_dir.join("tailscale-serve-owner.json");

    let ok_stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-ok",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        false,
    );

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(ok_stub.clone()));

    let (st, enabled) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled["enabled"], true);
    assert!(owner_path.is_file());

    srv.set_test_tailscale_bin(Some(bin_dir.join("nonexistent-tailscale")));
    let (st, disable_missing_cli) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(
        disable_missing_cli["error"]["code"],
        "tailscale_disable_serve_failed"
    );
    assert!(owner_path.is_file());

    let fail_off_stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-fail-off",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        true,
    );
    srv.set_test_tailscale_bin(Some(fail_off_stub));

    let (st, disable_fail) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(
        disable_fail["error"]["code"],
        "tailscale_disable_serve_failed"
    );
    assert!(owner_path.is_file());

    srv.set_test_tailscale_bin(Some(ok_stub.clone()));
    let (st, disable_retry_ok) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(disable_retry_ok["enabled"], false);
    assert!(!owner_path.exists());
    assert!(!serve_state.exists());

    let (st, _) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let other_owner_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind other owner");
    let other_port = other_owner_listener.local_addr().expect("addr").port();
    fs::write(&serve_state, format!("443|http://127.0.0.1:{other_port}\n"))
        .expect("overwrite route with other owner");
    let off_log_before = fs::read_to_string(&args_log).expect("read log before");

    let (st, _) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!owner_path.exists());
    let off_log_after = fs::read_to_string(&args_log).expect("read log after");
    let new_log = &off_log_after[off_log_before.len()..];
    assert!(
        !new_log.contains(" off"),
        "teardown must not turn off a foreign owner's route: {new_log}"
    );
    drop(other_owner_listener);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mobile_device_persistence_atomicity_serialization_and_500_on_write_error() {
    let root = temp_dir("mobile-persist");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let mut codes = Vec::new();
    for _ in 0..8 {
        let (st, pair_resp) = send_http_with_headers(
            port,
            "POST",
            "/api/network/mobile-pair",
            None,
            Some(TEST_TOKEN),
            &[],
            Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(pair_resp["scope"], "mobile:standard");
        assert!(pair_resp["expiresAt"].as_str().is_some());
        codes.push(pair_resp["code"].as_str().expect("code").to_string());
    }

    let mut join_set = tokio::task::JoinSet::new();
    for (idx, code) in codes.into_iter().enumerate() {
        join_set.spawn(async move {
            send_http_with_headers(
                port,
                "POST",
                "/api/auth/pair/exchange",
                None,
                None,
                &[],
                Some(&json!({
                    "code": code,
                    "deviceName": format!("Concurrent Phone {idx}"),
                    "platform": "ios",
                })),
            )
            .await
        });
    }

    let mut sessions = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        let (st, body) = joined.expect("join exchange");
        assert_eq!(st, StatusCode::OK);
        sessions.push((
            body["sessionId"].as_str().expect("sessionId").to_string(),
            body["sessionToken"]
                .as_str()
                .expect("sessionToken")
                .to_string(),
        ));
    }

    let persisted: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access.json"),
    )
    .expect("parse remote-access.json");
    assert_eq!(
        persisted["devices"].as_array().map(Vec::len),
        Some(8),
        "all 8 concurrent registrations must be persisted"
    );

    let (target_id, target_token) = sessions[0].clone();
    let (other_id, other_token) = sessions[1].clone();

    let mut readonly_dir = fs::metadata(&data_dir).expect("stat").permissions();
    readonly_dir.set_mode(0o555);
    fs::set_permissions(&data_dir, readonly_dir).expect("chmod data_dir readonly");

    let (st, pair_ro) = send_http_with_headers(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ro_code = pair_ro["code"].as_str().expect("ro_code").to_string();

    let (st, ex_fail) = send_http_with_headers(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": ro_code,
            "deviceName": "Should Fail Persist",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(ex_fail["error"]["code"], "storage_write_failed");

    let (st, revoke_one_fail) = send_http_with_headers(
        port,
        "DELETE",
        &format!("/api/network/devices/{target_id}"),
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(revoke_one_fail["error"]["code"], "storage_write_failed");

    let (st, snap_target_blocked) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&target_token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(snap_target_blocked["error"]["code"], "unauthorized");

    let (st, snap_other_valid) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&other_token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(snap_other_valid.get("seq").is_some());

    let (st, net_after_one) = send_http_with_headers(
        port,
        "GET",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let net_ids: Vec<&str> = net_after_one["devices"]
        .as_array()
        .expect("network devices")
        .iter()
        .filter_map(|d| d["id"].as_str())
        .collect();
    assert_eq!(net_ids.len(), 7);
    assert!(!net_ids.contains(&target_id.as_str()));
    assert!(net_ids.contains(&other_id.as_str()));

    let (st, mobile_after_one) = send_http_with_headers(
        port,
        "GET",
        "/api/mobile/devices",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mobile_ids: Vec<&str> = mobile_after_one["devices"]
        .as_array()
        .expect("mobile devices")
        .iter()
        .filter_map(|d| d["id"].as_str())
        .collect();
    assert_eq!(mobile_ids.len(), 7);
    assert!(!mobile_ids.contains(&target_id.as_str()));
    assert!(mobile_ids.contains(&other_id.as_str()));

    let (st, revoke_all_fail) = send_http_with_headers(
        port,
        "DELETE",
        "/api/network/devices",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(revoke_all_fail["error"]["code"], "storage_write_failed");

    for token in [&target_token, &other_token] {
        let (st, snap_blocked) =
            send_http_with_headers(port, "GET", "/api/snapshot", None, Some(token), &[], None)
                .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(snap_blocked["error"]["code"], "unauthorized");
    }

    for path in ["/api/network", "/api/mobile/devices"] {
        let (st, body) =
            send_http_with_headers(port, "GET", path, None, Some(TEST_TOKEN), &[], None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["devices"].as_array().map(Vec::len), Some(0));
    }

    let mut writable_dir = fs::metadata(&data_dir).expect("stat").permissions();
    writable_dir.set_mode(0o755);
    fs::set_permissions(&data_dir, writable_dir).expect("chmod data_dir writable");

    let (st, revoke_one_ok) = send_http_with_headers(
        port,
        "DELETE",
        &format!("/api/network/devices/{target_id}"),
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(revoke_one_ok["revoked"], false);

    let (st, snap_after_revoke) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&target_token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(snap_after_revoke["error"]["code"], "unauthorized");

    for path in ["/api/network", "/api/mobile/devices"] {
        let (st, body) =
            send_http_with_headers(port, "GET", path, None, Some(TEST_TOKEN), &[], None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["devices"].as_array().map(Vec::len), Some(0));
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoked_devices_hidden_across_lists_restart_and_reregistration_on_write_error() {
    struct RemoteAccessLockHold {
        release_tx: Option<std::sync::mpsc::SyncSender<()>>,
        released: std::sync::Arc<std::sync::atomic::AtomicBool>,
        holder: Option<tokio::task::JoinHandle<()>>,
    }
    impl RemoteAccessLockHold {
        async fn acquire(
            b2: std::sync::Arc<af_desk_server::routes_batch2::Batch2State>,
            hold_for: Duration,
        ) -> Self {
            let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
            let (release_tx, release_rx) = std::sync::mpsc::sync_channel::<()>(1);
            let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let released_bg = std::sync::Arc::clone(&released);
            let holder = tokio::task::spawn_blocking(move || {
                b2.with_remote_access_lock(|| {
                    let _ = locked_tx.send(());
                    let _ = release_rx.recv_timeout(hold_for);
                    released_bg.store(true, std::sync::atomic::Ordering::Release);
                });
            });
            tokio::time::timeout(Duration::from_secs(2), locked_rx)
                .await
                .expect("lock acquire timed out")
                .expect("lock acquired");
            Self {
                release_tx: Some(release_tx),
                released,
                holder: Some(holder),
            }
        }
        fn is_released(&self) -> bool {
            self.released.load(std::sync::atomic::Ordering::Acquire)
        }
        async fn release(mut self) {
            if let Some(tx) = self.release_tx.take() {
                let _ = tx.send(());
            }
            if let Some(holder) = self.holder.take() {
                let _ = tokio::time::timeout(Duration::from_secs(3), holder).await;
            }
        }
    }
    impl Drop for RemoteAccessLockHold {
        fn drop(&mut self) {
            if let Some(tx) = self.release_tx.take() {
                let _ = tx.send(());
            }
        }
    }
    let root = temp_dir("revoked-lists-restart");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let pair_phone = |port: u16, device_id: &str, name: &str, bio_key: Option<&str>| {
        let device_id = device_id.to_string();
        let name = name.to_string();
        let bio_key = bio_key.map(ToString::to_string);
        async move {
            let (st, pair_resp) = send_http_with_headers(
                port,
                "POST",
                "/api/network/mobile-pair",
                None,
                Some(TEST_TOKEN),
                &[],
                Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            let code = pair_resp["code"].as_str().expect("code").to_string();
            let mut payload = json!({
                "code": code,
                "deviceId": device_id,
                "deviceName": name,
                "platform": "ios",
            });
            if let Some(key) = bio_key {
                payload["biometricPublicKey"] = json!(key);
            }
            let (st, ex_resp) = send_http_with_headers(
                port,
                "POST",
                "/api/auth/pair/exchange",
                None,
                None,
                &[],
                Some(&payload),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "exchange failed: {ex_resp}");
            (
                ex_resp["sessionId"]
                    .as_str()
                    .expect("sessionId")
                    .to_string(),
                ex_resp["sessionToken"]
                    .as_str()
                    .expect("sessionToken")
                    .to_string(),
            )
        }
    };

    let listed_device_ids = |port: u16, path: &'static str| async move {
        let (st, body) =
            send_http_with_headers(port, "GET", path, None, Some(TEST_TOKEN), &[], None).await;
        assert_eq!(st, StatusCode::OK, "GET {path} failed: {body}");
        let mut ids: Vec<String> = body["devices"]
            .as_array()
            .expect("devices array")
            .iter()
            .map(|d| d["id"].as_str().expect("device id").to_string())
            .collect();
        ids.sort();
        ids
    };

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server 1");
    let port = srv.port();

    {
        let t_base = std::time::Instant::now();
        let (base_st, base_body) = send_http_with_headers(
            port,
            "GET",
            "/api/snapshot",
            None,
            Some("cds_invalid"),
            &[],
            None,
        )
        .await;
        let base_ms = t_base.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(base_st, StatusCode::UNAUTHORIZED);
        assert_eq!(base_body["error"]["code"], "unauthorized");

        let lock = RemoteAccessLockHold::acquire(
            std::sync::Arc::clone(&srv.state().batch2_state),
            Duration::from_secs(2),
        )
        .await;
        let t_locked = std::time::Instant::now();
        let (st, body) = tokio::time::timeout(
            Duration::from_secs(1),
            send_http_with_headers(
                port,
                "GET",
                "/api/snapshot",
                None,
                Some("cds_invalid"),
                &[],
                None,
            ),
        )
        .await
        .expect("401 must not wait on remote_access_lock when cleanup queues are empty");
        let locked_ms = t_locked.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], "unauthorized");
        assert!(
            !lock.is_released(),
            "401 returned only after remote_access_lock was released"
        );
        eprintln!(
            "401_empty_cleanup: baseline_ms={base_ms:.2} locked_ms={locked_ms:.2} status={st} body={body}"
        );
        lock.release().await;
    }

    let mut phones = Vec::new();
    for idx in 0..4 {
        let bio = (idx == 0).then_some("test-pub-key-old");
        phones.push(
            pair_phone(
                port,
                &format!("virt-phone-{idx}"),
                &format!("Phone {idx}"),
                bio,
            )
            .await,
        );
    }

    for (idx, (_, tok)) in phones.iter().take(2).enumerate() {
        let (st, body) = send_http_with_headers(
            port,
            "POST",
            "/api/mobile/push-token",
            None,
            Some(tok),
            &[],
            Some(&json!({ "platform": "apns", "token": format!("push-tok-{idx}") })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "push-token {idx} failed: {body}");
    }

    let mut expected_after_single: Vec<String> =
        phones[1..].iter().map(|(id, _)| id.clone()).collect();
    expected_after_single.sort();

    let mut readonly_dir = fs::metadata(&data_dir).expect("stat").permissions();
    readonly_dir.set_mode(0o555);
    fs::set_permissions(&data_dir, readonly_dir).expect("chmod readonly");

    srv.state()
        .batch2_state
        .record_expired_mobile_device_ids(vec![phones[0].0.clone()]);
    let (st, revoke_one_err) = send_http_with_headers(
        port,
        "DELETE",
        &format!("/api/network/devices/{}", phones[0].0),
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(revoke_one_err["error"]["code"], "storage_write_failed");
    assert!(
        !srv.state()
            .batch2_state
            .has_pending_expired_or_revoked_cleanup(true)
    );
    assert!(
        srv.state()
            .batch2_state
            .has_pending_expired_or_revoked_cleanup(false)
    );

    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&phones[0].1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    for (_, tok) in &phones[1..] {
        let (st, _) =
            send_http_with_headers(port, "GET", "/api/snapshot", None, Some(tok), &[], None).await;
        assert_eq!(st, StatusCode::OK);
    }
    assert_eq!(
        listed_device_ids(port, "/api/network").await,
        expected_after_single
    );
    assert_eq!(
        listed_device_ids(port, "/api/mobile/devices").await,
        expected_after_single
    );

    let (st, bio_revoked) = send_http_with_headers(
        port,
        "POST",
        "/api/mobile/biometric-key",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({
            "deviceId": phones[0].0,
            "biometricPublicKey": "test-pub-key-new",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "bio_revoked: {bio_revoked}");
    assert_eq!(bio_revoked["error"]["code"], "device_not_found");

    let (st, bio_del_revoked) = send_http_with_headers(
        port,
        "DELETE",
        "/api/mobile/biometric-key",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "deviceId": phones[0].0 })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "bio_del_revoked: {bio_del_revoked}"
    );
    assert_eq!(bio_del_revoked["error"]["code"], "device_not_found");

    srv.shutdown().await;
    let mut writable_dir = fs::metadata(&data_dir).expect("stat").permissions();
    writable_dir.set_mode(0o755);
    fs::set_permissions(&data_dir, writable_dir).expect("chmod writable");

    let mut persisted_before_restart: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access"),
    )
    .expect("parse remote-access");
    assert_eq!(
        persisted_before_restart["devices"].as_array().map(Vec::len),
        Some(4)
    );

    let legacy_id = "legacy-no-db-row".to_string();
    let legacy_token = "cds_legacy_secret_token_no_db_row_0123456789".to_string();
    let legacy_exp = (chrono::Utc::now() + chrono::Duration::hours(24)).to_rfc3339();
    persisted_before_restart["devices"]
        .as_array_mut()
        .expect("devices array")
        .push(json!({
            "id": legacy_id,
            "tokenHash": af_desk_db::write::sha256_lower_hex(legacy_token.as_bytes()),
            "expiresAt": legacy_exp,
            "scope": "mobile:standard",
            "boundHost": format!("127.0.0.1:{port}"),
            "label": "Legacy Phone",
            "platform": "ios",
        }));
    fs::write(
        data_dir.join("remote-access.json"),
        serde_json::to_string_pretty(&persisted_before_restart).expect("serialize legacy"),
    )
    .expect("write remote-access with legacy");

    let srv: RunningServer = spawn_server_with_port_retry(&data_dir, &lock_dir, port)
        .await
        .expect("spawn server 2");
    let port = srv.port();

    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&phones[0].1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    for (_, tok) in phones[1..]
        .iter()
        .map(|(id, tok)| (id, tok))
        .chain(std::iter::once((&legacy_id, &legacy_token)))
    {
        let (st, _) =
            send_http_with_headers(port, "GET", "/api/snapshot", None, Some(tok), &[], None).await;
        assert_eq!(st, StatusCode::OK);
    }

    let mut expected_with_legacy = expected_after_single.clone();
    expected_with_legacy.push(legacy_id.clone());
    expected_with_legacy.sort();
    assert_eq!(
        listed_device_ids(port, "/api/network").await,
        expected_with_legacy
    );
    assert_eq!(
        listed_device_ids(port, "/api/mobile/devices").await,
        expected_with_legacy
    );

    let persisted_after_boot_2: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access 2"),
    )
    .expect("parse remote-access 2");
    let mut persisted_ids_2: Vec<String> = persisted_after_boot_2["devices"]
        .as_array()
        .expect("devices array 2")
        .iter()
        .map(|d| d["id"].as_str().expect("id").to_string())
        .collect();
    persisted_ids_2.sort();
    assert_eq!(persisted_ids_2, expected_with_legacy);

    let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let push_ids: Vec<String> = db
        .list_mobile_push_tokens()
        .expect("list push tokens")
        .into_iter()
        .map(|entry| entry.device_id)
        .collect();
    assert!(!push_ids.contains(&phones[0].0));
    assert!(push_ids.contains(&phones[1].0));
    drop(db);

    let reregistered = pair_phone(port, "virt-phone-0", "Phone 0", Some("test-pub-key-new")).await;
    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&reregistered.1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&phones[0].1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let mut expected_with_rereg = expected_with_legacy.clone();
    expected_with_rereg.push(reregistered.0.clone());
    expected_with_rereg.sort();
    assert_eq!(
        listed_device_ids(port, "/api/network").await,
        expected_with_rereg
    );
    assert_eq!(
        listed_device_ids(port, "/api/mobile/devices").await,
        expected_with_rereg
    );

    let mut readonly_dir = fs::metadata(&data_dir).expect("stat").permissions();
    readonly_dir.set_mode(0o555);
    fs::set_permissions(&data_dir, readonly_dir).expect("chmod readonly 2");

    let (st, pair_conflict_code) = send_http_with_headers(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let conflict_code = pair_conflict_code["code"]
        .as_str()
        .expect("conflict code")
        .to_string();
    let (st, conflict_resp) = send_http_with_headers(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": conflict_code,
            "deviceId": "virt-phone-0",
            "deviceName": "Phone 0",
            "platform": "ios",
            "biometricPublicKey": "test-pub-key-conflict-ro",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "conflict_resp: {conflict_resp}");
    assert_eq!(conflict_resp["error"]["code"], "pairing_key_changed");
    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&reregistered.1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert!(
        !listed_device_ids(port, "/api/network")
            .await
            .contains(&reregistered.0)
    );
    assert!(
        !listed_device_ids(port, "/api/mobile/devices")
            .await
            .contains(&reregistered.0)
    );

    let (st, revoke_all_err) = send_http_with_headers(
        port,
        "DELETE",
        "/api/network/devices",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(revoke_all_err["error"]["code"], "storage_write_failed");

    for (_, tok) in phones
        .iter()
        .chain(std::iter::once(&reregistered))
        .chain(std::iter::once(&(legacy_id.clone(), legacy_token.clone())))
    {
        let (st, _) =
            send_http_with_headers(port, "GET", "/api/snapshot", None, Some(tok), &[], None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    assert!(listed_device_ids(port, "/api/network").await.is_empty());
    assert!(
        listed_device_ids(port, "/api/mobile/devices")
            .await
            .is_empty()
    );

    srv.shutdown().await;
    let ro_boot_err = spawn_server_with_port_retry(&data_dir, &lock_dir, port)
        .await
        .err()
        .expect("readonly data_dir blocks server.json write on restart");
    assert_eq!(
        ro_boot_err
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind),
        Some(std::io::ErrorKind::PermissionDenied),
        "unexpected readonly restart error: {ro_boot_err}"
    );

    let mut writable_dir = fs::metadata(&data_dir).expect("stat").permissions();
    writable_dir.set_mode(0o755);
    fs::set_permissions(&data_dir, writable_dir).expect("chmod writable 2");

    let persisted_before_restart_3: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access 3"),
    )
    .expect("parse remote-access 3");
    assert!(
        persisted_before_restart_3["devices"]
            .as_array()
            .expect("devices 3")
            .iter()
            .any(|d| d["id"].as_str() == Some(legacy_id.as_str()))
    );

    let srv: RunningServer = spawn_server_with_port_retry(&data_dir, &lock_dir, port)
        .await
        .expect("spawn server 3");
    let port = srv.port();

    for (_, tok) in phones
        .iter()
        .chain(std::iter::once(&reregistered))
        .chain(std::iter::once(&(legacy_id.clone(), legacy_token.clone())))
    {
        let (st, _) =
            send_http_with_headers(port, "GET", "/api/snapshot", None, Some(tok), &[], None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    assert!(listed_device_ids(port, "/api/network").await.is_empty());
    assert!(
        listed_device_ids(port, "/api/mobile/devices")
            .await
            .is_empty()
    );

    let persisted_after_boot_3: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access 4"),
    )
    .expect("parse remote-access 4");
    assert_eq!(
        persisted_after_boot_3["devices"].as_array().map(Vec::len),
        Some(0)
    );

    let fresh = pair_phone(port, "virt-phone-fresh", "Fresh Phone", None).await;
    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&fresh.1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        listed_device_ids(port, "/api/network").await,
        vec![fresh.0.clone()]
    );
    assert_eq!(
        listed_device_ids(port, "/api/mobile/devices").await,
        vec![fresh.0.clone()]
    );

    let race_phone = pair_phone(port, "virt-phone-race", "Race Phone", None).await;
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let lock = RemoteAccessLockHold::acquire(
            std::sync::Arc::clone(&srv.state().batch2_state),
            Duration::from_secs(2),
        )
        .await;
        let (sent_tx, sent_rx) = tokio::sync::oneshot::channel::<()>();
        let put_task = tokio::spawn(async move {
            let mut stream = TcpStream::connect(("127.0.0.1", port))
                .await
                .expect("connect PUT /api/network");
            let payload = r#"{"enabled":false}"#;
            let raw_req = format!(
                "PUT /api/network HTTP/1.1\r\n\
                 Host: 127.0.0.1:{port}\r\n\
                 Authorization: Bearer {TEST_TOKEN}\r\n\
                 Content-Type: application/json\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\
                 \r\n\
                 {payload}",
                payload.len()
            );
            stream
                .write_all(raw_req.as_bytes())
                .await
                .expect("write PUT /api/network");
            stream.flush().await.expect("flush PUT /api/network");
            let _ = sent_tx.send(());
            let mut buf = Vec::new();
            stream
                .read_to_end(&mut buf)
                .await
                .expect("read PUT /api/network response");
            buf
        });
        tokio::time::timeout(Duration::from_secs(1), sent_rx)
            .await
            .expect("PUT request send timed out")
            .expect("PUT request flushed");
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            !lock.is_released(),
            "race lock expired before DB revoke committed"
        );
        let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
        db.disconnect_mobile_devices_and_hold(std::slice::from_ref(&race_phone.0))
            .expect("db revoke race phone");
        drop(db);
        lock.release().await;
        let raw_resp = tokio::time::timeout(Duration::from_secs(2), put_task)
            .await
            .expect("PUT /api/network timed out")
            .expect("put race join");
        let resp_text = String::from_utf8(raw_resp).expect("utf8 PUT response");
        let (head, body_str) = resp_text
            .split_once("\r\n\r\n")
            .expect("HTTP header/body split");
        assert!(
            head.starts_with("HTTP/1.1 200 "),
            "PUT race failed: {resp_text}"
        );
        let put_race: Value = serde_json::from_str(body_str).expect("parse PUT race json");
        let race_ids: Vec<&str> = put_race["devices"]
            .as_array()
            .expect("put race devices")
            .iter()
            .filter_map(|d| d["id"].as_str())
            .collect();
        assert_eq!(race_ids, vec![fresh.0.as_str()]);
    }

    let mut readonly_dir = fs::metadata(&data_dir).expect("stat").permissions();
    readonly_dir.set_mode(0o555);
    fs::set_permissions(&data_dir, readonly_dir).expect("chmod readonly 3");
    let (st, revoke_fresh_err) = send_http_with_headers(
        port,
        "DELETE",
        &format!("/api/network/devices/{}", fresh.0),
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(revoke_fresh_err["error"]["code"], "storage_write_failed");

    let mut writable_dir = fs::metadata(&data_dir).expect("stat").permissions();
    writable_dir.set_mode(0o755);
    fs::set_permissions(&data_dir, writable_dir).expect("chmod writable 3");
    let (st, put_net) = send_http_with_headers(
        port,
        "PUT",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "PUT /api/network failed: {put_net}");
    assert_eq!(put_net["devices"].as_array().map(Vec::len), Some(0));

    let persisted_after_put: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access 5"),
    )
    .expect("parse remote-access 5");
    assert!(
        persisted_after_put["devices"]
            .as_array()
            .expect("devices 5")
            .iter()
            .any(|d| d["id"].as_str() == Some(fresh.0.as_str()))
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn server_boot_defers_remote_access_cleanup_when_file_is_immutable() {
    struct ImmutableGuard(PathBuf);
    impl Drop for ImmutableGuard {
        fn drop(&mut self) {
            let _ = std::process::Command::new("chflags")
                .args(["nouchg"])
                .arg(&self.0)
                .status();
        }
    }

    let root = temp_dir("boot-defer-immutable");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let pair_phone = |port: u16, device_id: &str| {
        let device_id = device_id.to_string();
        async move {
            let (st, pair_resp) = send_http_with_headers(
                port,
                "POST",
                "/api/network/mobile-pair",
                None,
                Some(TEST_TOKEN),
                &[],
                Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            let code = pair_resp["code"].as_str().expect("code").to_string();
            let (st, ex_resp) = send_http_with_headers(
                port,
                "POST",
                "/api/auth/pair/exchange",
                None,
                None,
                &[],
                Some(&json!({
                    "code": code,
                    "deviceId": device_id,
                    "deviceName": device_id,
                    "platform": "ios",
                })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "exchange failed: {ex_resp}");
            (
                ex_resp["sessionId"]
                    .as_str()
                    .expect("sessionId")
                    .to_string(),
                ex_resp["sessionToken"]
                    .as_str()
                    .expect("sessionToken")
                    .to_string(),
            )
        }
    };

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server 1");
    let port = srv.port();
    let revoked_phone = pair_phone(port, "imm-revoked").await;
    let active_phone = pair_phone(port, "imm-active").await;

    let remote_access_path = data_dir.join("remote-access.json");
    let uchg_status = std::process::Command::new("chflags")
        .args(["uchg"])
        .arg(&remote_access_path)
        .status()
        .expect("run chflags uchg");
    assert!(uchg_status.success(), "chflags uchg failed: {uchg_status}");
    let _guard = ImmutableGuard(remote_access_path.clone());

    let (st, revoke_err) = send_http_with_headers(
        port,
        "DELETE",
        &format!("/api/network/devices/{}", revoked_phone.0),
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(revoke_err["error"]["code"], "storage_write_failed");

    srv.shutdown().await;

    let srv: RunningServer = spawn_server_with_port_retry(&data_dir, &lock_dir, port)
        .await
        .unwrap_or_else(|err| {
            panic!("boot must succeed when only remote-access.json is immutable: {err}")
        });
    let port = srv.port();

    let server_json: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("server.json")).expect("read server.json"),
    )
    .expect("parse server.json");
    assert_eq!(server_json["port"].as_u64(), Some(u64::from(port)));

    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&revoked_phone.1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _) = send_http_with_headers(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&active_phone.1),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    for path in ["/api/network", "/api/mobile/devices"] {
        let (st, body) =
            send_http_with_headers(port, "GET", path, None, Some(TEST_TOKEN), &[], None).await;
        assert_eq!(st, StatusCode::OK);
        let ids: Vec<&str> = body["devices"]
            .as_array()
            .expect("devices array")
            .iter()
            .filter_map(|d| d["id"].as_str())
            .collect();
        assert_eq!(ids, vec![active_phone.0.as_str()]);
    }

    let persisted: Value =
        serde_json::from_str(&fs::read_to_string(&remote_access_path).expect("read remote-access"))
            .expect("parse remote-access");
    assert_eq!(persisted["devices"].as_array().map(Vec::len), Some(2));

    srv.shutdown().await;
    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_allow_funnel_blocks_enable_and_pairing_and_stops_active_serve() {
    let root = temp_dir("allow-funnel-guard");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let serve_state = root.join("serve-state.txt");
    let funnel_flag = root.join("funnel-active");

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();

    let top_funnel_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-top-funnel",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        r#"{"AllowFunnel":{"desk-mac.tailnet.ts.net:443":true}}"#,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(top_funnel_stub));

    let (st, top_err) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(top_err["error"]["code"], "tailscale_funnel_enabled");

    let fg_funnel_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-fg-funnel",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        r#"{"Foreground":{"fg-funnel":{"AllowFunnel":{"443":true}}}}"#,
        &args_log,
    );
    srv.set_test_tailscale_bin(Some(fg_funnel_stub));

    let (st, fg_err) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(fg_err["error"]["code"], "tailscale_funnel_enabled");

    let dynamic_stub = bin_dir.join("tailscale-dynamic-funnel");
    let dynamic_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             if [ -f \"{flag}\" ]; then\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}},\"AllowFunnel\":{{\"desk-mac.tailnet.ts.net:%s\":true}}}}\\n' \"$sp\" \"$tgt\" \"$sp\"\n\
             else\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
             fi\n\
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
        state = serve_state.display(),
        flag = funnel_flag.display(),
    );
    write_executable_script(&dynamic_stub, &dynamic_script);
    srv.set_test_tailscale_bin(Some(dynamic_stub));

    let (st, enabled) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled["enabled"], true);
    let ingress_port = u16::try_from(enabled["tsIngressPort"].as_u64().expect("ingress port"))
        .expect("u16 ingress port");

    fs::write(&funnel_flag, "1").expect("enable funnel flag");

    let (st, pair_err) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(pair_err["error"]["code"], "tailscale_not_enabled");

    let (st, closed_mobile_pair) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(closed_mobile_pair["error"]["code"], "tailscale_not_enabled");
    assert!(closed_mobile_pair.get("pairUri").is_none());

    let (st, mobile_pair) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mobile_pair["loopbackOnly"], true);

    let (st, status_after_funnel) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_after_funnel["enabled"], false);
    assert_eq!(
        status_after_funnel["lastError"]["code"],
        "tailscale_funnel_enabled"
    );
    assert!(
        TcpStream::connect(("127.0.0.1", ingress_port))
            .await
            .is_err(),
        "active ingress listener must be torn down when Funnel is enabled"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_enable_preserves_owner_metadata_when_prior_teardown_fails() {
    let root = temp_dir("preserve-owner-on-fail");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let serve_state = root.join("serve-state.txt");
    let owner_path = data_dir.join("tailscale-serve-owner.json");

    let ok_stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-ok",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        false,
    );
    let fail_off_stub = write_stateful_stub_tailscale(
        &bin_dir,
        "tailscale-fail-off",
        "desk-mac.tailnet.ts.net",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        &serve_state,
        &args_log,
        true,
    );

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(ok_stub.clone()));

    let (st, enabled_8443) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 8443 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_8443["servePort"], 8443);

    srv.set_test_tailscale_bin(Some(fail_off_stub));
    let (st, reenable_err_active) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 443 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(
        reenable_err_active["error"]["code"],
        "tailscale_disable_serve_failed"
    );
    let owner_after_first_fail: Value =
        serde_json::from_str(&fs::read_to_string(&owner_path).expect("read owner 1"))
            .expect("parse owner 1");
    assert_eq!(owner_after_first_fail["serve_port"], 8443);

    let (st, reenable_err_stale) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 443 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(
        reenable_err_stale["error"]["code"],
        "tailscale_disable_serve_failed"
    );
    let owner_after_second_fail: Value =
        serde_json::from_str(&fs::read_to_string(&owner_path).expect("read owner 2"))
            .expect("parse owner 2");
    assert_eq!(owner_after_second_fail["serve_port"], 8443);

    srv.set_test_tailscale_bin(Some(ok_stub));
    let (st, enabled_443) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 443 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_443["servePort"], 443);
    let owner_after_ok: Value =
        serde_json::from_str(&fs::read_to_string(&owner_path).expect("read owner ok"))
            .expect("parse owner ok");
    assert_eq!(owner_after_ok["serve_port"], 443);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_status_preserves_live_ingress_on_transient_unreadable_status() {
    let root = temp_dir("transient-unreadable-status");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("tailscale-args.log");
    let serve_state = root.join("serve-state.txt");
    let unreadable_flag = root.join("serve-unreadable");
    let owner_path = data_dir.join("tailscale-serve-owner.json");

    let stub = bin_dir.join("tailscale-transient-serve");
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"{log}\"\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -f \"{flag}\" ]; then\n\
             printf 'transient ipc error\\n' >&2\n\
             exit 1\n\
           fi\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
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
        log = args_log.display(),
        flag = unreadable_flag.display(),
        state = serve_state.display(),
    );
    write_executable_script(&stub, &script);

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub));

    let (st, enabled) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ingress_port = u16::try_from(enabled["tsIngressPort"].as_u64().expect("ingress port"))
        .expect("u16 ingress port");

    fs::write(&unreadable_flag, "1").expect("set unreadable flag");

    let (st, degraded_status) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(degraded_status["enabled"], true);
    assert_eq!(degraded_status["state"], "degraded");
    assert_eq!(
        degraded_status["tsIngressPort"],
        json!(u64::from(ingress_port))
    );
    assert_eq!(
        degraded_status["lastError"]["code"],
        "tailscale_status_unreadable"
    );
    assert!(owner_path.is_file());
    assert!(
        TcpStream::connect(("127.0.0.1", ingress_port))
            .await
            .is_ok(),
        "live ingress listener must remain intact during transient Unreadable status"
    );

    let (st, degraded_status_2) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(degraded_status_2["enabled"], true);
    assert!(
        TcpStream::connect(("127.0.0.1", ingress_port))
            .await
            .is_ok(),
        "subsequent status checks must not tear down the live route"
    );

    fs::remove_file(&unreadable_flag).expect("clear unreadable flag");

    let (st, recovered_status) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(recovered_status["enabled"], true);
    assert_eq!(recovered_status["state"], "serve_ready");
    assert!(recovered_status["lastError"].is_null());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn tailscale_funnel_blocks_preissued_pair_code_exchange_without_status_poll() {
    let root = temp_dir("funnel-pair-exchange-boundary");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let serve_state = root.join("serve-state.txt");
    let top_funnel_flag = root.join("top-funnel");
    let fg_funnel_flag = root.join("fg-funnel");
    let unreadable_flag = root.join("serve-unreadable");

    let stub = bin_dir.join("tailscale-pair-funnel-stub");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -f \"{unreadable}\" ]; then\n\
             printf 'simulated serve ipc failure\\n' >&2\n\
             exit 1\n\
           fi\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             if [ -f \"{top_funnel}\" ]; then\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}},\"AllowFunnel\":{{\"desk-mac.tailnet.ts.net:%s\":true}}}}\\n' \"$sp\" \"$tgt\" \"$sp\"\n\
             elif [ -f \"{fg_funnel}\" ]; then\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}},\"Foreground\":{{\"fg-funnel\":{{\"AllowFunnel\":{{\"%s\":true}}}}}}}}\\n' \"$sp\" \"$tgt\" \"$sp\"\n\
             else\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
             fi\n\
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
        state = serve_state.display(),
        top_funnel = top_funnel_flag.display(),
        fg_funnel = fg_funnel_flag.display(),
        unreadable = unreadable_flag.display(),
    );
    write_executable_script(&stub, &script);

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub));

    let (st, enabled) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ingress_port = u16::try_from(enabled["tsIngressPort"].as_u64().expect("ingress port"))
        .expect("u16 ingress port");

    let (st, pair_resp) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code = pair_resp["code"].as_str().expect("pair code").to_string();
    let env_id = pair_resp["environmentId"]
        .as_str()
        .expect("environmentId")
        .to_string();

    fs::write(&top_funnel_flag, "1").expect("enable top-level funnel flag");

    let (st, top_funnel_exchange) = send_http_with_headers(
        ingress_port,
        "POST",
        "/api/auth/pair/exchange",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[("Tailscale-User-Login", "alice@example.com")],
        Some(&json!({
            "code": code,
            "deviceName": "Blocked Top Funnel Phone",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        top_funnel_exchange["error"]["code"],
        "tailscale_funnel_enabled"
    );
    assert!(top_funnel_exchange.get("sessionToken").is_none());

    let (st, devices_after_top) = send_http_with_headers(
        main_port,
        "GET",
        "/api/mobile/devices",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        devices_after_top["devices"].as_array().map(Vec::len),
        Some(0)
    );
    assert!(!data_dir.join("remote-access.json").exists());

    fs::remove_file(&top_funnel_flag).expect("clear top-level funnel flag");
    let (st, reenabled_1) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ingress_port_2 = u16::try_from(
        reenabled_1["tsIngressPort"]
            .as_u64()
            .expect("ingress port 2"),
    )
    .expect("u16 ingress port 2");

    let (st, pair_resp_2) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code_2 = pair_resp_2["code"]
        .as_str()
        .expect("pair code 2")
        .to_string();

    fs::write(&unreadable_flag, "1").expect("enable unreadable flag");
    let (st, unreadable_exchange) = send_http_with_headers(
        ingress_port_2,
        "POST",
        "/api/auth/pair/exchange",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[("Tailscale-User-Login", "alice@example.com")],
        Some(&json!({
            "code": code_2,
            "deviceName": "Blocked Unreadable Phone",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert!(
        st == StatusCode::BAD_GATEWAY || st == StatusCode::SERVICE_UNAVAILABLE,
        "expected 502/503 on unreadable serve status, got {st}"
    );
    assert!(unreadable_exchange.get("sessionToken").is_none());
    assert!(!data_dir.join("remote-access.json").exists());

    fs::remove_file(&unreadable_flag).expect("clear unreadable flag");
    fs::write(&fg_funnel_flag, "1").expect("enable foreground funnel flag");

    let (st, fg_funnel_exchange) = send_http_with_headers(
        ingress_port_2,
        "POST",
        "/api/auth/pair/exchange",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[("Tailscale-User-Login", "alice@example.com")],
        Some(&json!({
            "code": code_2,
            "deviceName": "Blocked FG Funnel Phone",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        fg_funnel_exchange["error"]["code"],
        "tailscale_funnel_enabled"
    );
    assert!(fg_funnel_exchange.get("sessionToken").is_none());
    assert!(!data_dir.join("remote-access.json").exists());

    fs::remove_file(&fg_funnel_flag).expect("clear foreground funnel flag");
    let (st, reenabled_2) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ingress_port_3 = u16::try_from(
        reenabled_2["tsIngressPort"]
            .as_u64()
            .expect("ingress port 3"),
    )
    .expect("u16 ingress port 3");

    let (st, pair_resp_3) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code_3 = pair_resp_3["code"]
        .as_str()
        .expect("pair code 3")
        .to_string();

    fs::write(&fg_funnel_flag, "1").expect("enable foreground funnel flag for main port check");
    let (st, fg_funnel_main_exchange) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": code_3,
            "deviceName": "Blocked Main FG Funnel Phone",
            "platform": "ios",
            "env": env_id,
            "host": "desk-mac.tailnet.ts.net",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        fg_funnel_main_exchange["error"]["code"],
        "tailscale_funnel_enabled"
    );
    assert!(fg_funnel_main_exchange.get("sessionToken").is_none());
    assert!(!data_dir.join("remote-access.json").exists());

    fs::remove_file(&fg_funnel_flag).expect("clear foreground funnel flag");
    let (st, reenabled_3) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ingress_port_4 = u16::try_from(
        reenabled_3["tsIngressPort"]
            .as_u64()
            .expect("ingress port 4"),
    )
    .expect("u16 ingress port 4");

    let (st, pair_resp_4) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code_4 = pair_resp_4["code"]
        .as_str()
        .expect("pair code 4")
        .to_string();

    let (st, ok_exchange) = send_http_with_headers(
        ingress_port_4,
        "POST",
        "/api/auth/pair/exchange",
        Some("desk-mac.tailnet.ts.net"),
        None,
        &[("Tailscale-User-Login", "alice@example.com")],
        Some(&json!({
            "code": code_4,
            "deviceName": "Allowed Clean Phone",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        ok_exchange["sessionToken"]
            .as_str()
            .is_some_and(|t| t.starts_with("cds_"))
    );

    let _ = ingress_port_3;
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn funnel_revokes_remote_codes_preserves_owner_and_blocks_reissue_and_port_switch() {
    let root = temp_dir("funnel-revoke-preserve-owner");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let serve_state = root.join("serve-state.txt");
    let funnel_flag = root.join("funnel-active");
    let owner_path = data_dir.join("tailscale-serve-owner.json");

    let stub = bin_dir.join("tailscale-funnel-revoke");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             if [ -f \"{flag}\" ]; then\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}},\"AllowFunnel\":{{\"desk-mac.tailnet.ts.net:%s\":true}}}}\\n' \"$sp\" \"$tgt\" \"$sp\"\n\
             else\n\
               printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
             fi\n\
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
        state = serve_state.display(),
        flag = funnel_flag.display(),
    );
    write_executable_script(&stub, &script);

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub));

    let (st, enabled_8443) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 8443 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ingress_port = u16::try_from(enabled_8443["tsIngressPort"].as_u64().expect("ingress"))
        .expect("u16 ingress");
    assert!(owner_path.is_file());

    let (st, remote_pair) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let remote_code = remote_pair["code"]
        .as_str()
        .expect("remote code")
        .to_string();

    let (st, remote_pair_2) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let remote_code_2 = remote_pair_2["code"]
        .as_str()
        .expect("remote code 2")
        .to_string();
    let env_id = remote_pair_2["environmentId"]
        .as_str()
        .expect("env id")
        .to_string();

    fs::write(&funnel_flag, "1").expect("enable funnel");

    let (st, first_exchange) = send_http_with_headers(
        ingress_port,
        "POST",
        "/api/auth/pair/exchange",
        Some("desk-mac.tailnet.ts.net:8443"),
        None,
        &[("Tailscale-User-Login", "alice@example.com")],
        Some(&json!({
            "code": remote_code,
            "deviceName": "Blocked First Phone",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(first_exchange["error"]["code"], "tailscale_funnel_enabled");
    assert!(first_exchange.get("sessionToken").is_none());

    assert!(owner_path.is_file());
    let owner_after_funnel: Value =
        serde_json::from_str(&fs::read_to_string(&owner_path).expect("read owner"))
            .expect("parse owner");
    assert_eq!(owner_after_funnel["serve_port"], 8443);

    let (st, second_exchange_while_funnel) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": remote_code,
            "deviceName": "Replay On Main While Funnel",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_ne!(st, StatusCode::OK);
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(
        second_exchange_while_funnel["error"]["code"],
        "invalid_pair_code"
    );
    assert!(second_exchange_while_funnel.get("sessionToken").is_none());

    let (st, other_code_after_revocation) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": remote_code_2,
            "deviceName": "Second Remote Code After Funnel",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_ne!(st, StatusCode::OK);
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(
        other_code_after_revocation["error"]["code"],
        "invalid_pair_code"
    );

    let (st, enable_diff_port) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 443 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        enable_diff_port["error"]["code"],
        "tailscale_funnel_enabled"
    );
    assert!(owner_path.is_file());

    fs::remove_file(&funnel_flag).expect("clear funnel flag");

    let (st, exchange_after_funnel_cleared) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": remote_code,
            "deviceName": "Replay After Funnel Cleared",
            "platform": "ios",
            "env": env_id,
        })),
    )
    .await;
    assert_ne!(st, StatusCode::OK);
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(
        exchange_after_funnel_cleared["error"]["code"],
        "invalid_pair_code"
    );
    assert!(!data_dir.join("remote-access.json").exists());

    let (st, enabled_after_clear) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 443 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, pre_status_remote_pair) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let pre_status_code = pre_status_remote_pair["code"]
        .as_str()
        .expect("pre status code")
        .to_string();

    fs::write(&funnel_flag, "1").expect("re-enable funnel");
    let (st, status_on_funnel) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        status_on_funnel["lastError"]["code"],
        "tailscale_funnel_enabled"
    );
    assert!(owner_path.is_file());

    let (st, post_status_exchange) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": pre_status_code,
            "deviceName": "Revoked By Status",
            "platform": "ios",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(post_status_exchange["error"]["code"], "invalid_pair_code");
    let _ = enabled_after_clear;

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn local_loopback_pairing_succeeds_when_serve_status_is_unreadable_or_malformed() {
    let root = temp_dir("local-pair-unreadable-serve");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let serve_state = root.join("serve-state.txt");
    let mode_file = root.join("serve-status-mode");

    let stub = bin_dir.join("tailscale-unreadable-mode");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           mode=\"$(cat \"{mode}\" 2>/dev/null || printf 'ok')\"\n\
           if [ \"$mode\" = \"error\" ]; then\n\
             printf 'simulated serve ipc failure\\n' >&2\n\
             exit 1\n\
           fi\n\
           if [ \"$mode\" = \"malformed\" ]; then\n\
             printf '{{not-valid-json'\n\
             exit 0\n\
           fi\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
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
        mode = mode_file.display(),
        state = serve_state.display(),
    );
    write_executable_script(&stub, &script);

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub));

    let (st, enabled) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled["enabled"], true);

    fs::write(&mode_file, "error").expect("set unreadable mode");

    let (st, closed_unreadable) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(closed_unreadable["error"]["code"], "tailscale_not_enabled");
    assert!(closed_unreadable.get("pairUri").is_none());

    let (st, local_pair_1) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(local_pair_1["loopbackOnly"], true);
    let local_code_1 = local_pair_1["code"]
        .as_str()
        .expect("local code 1")
        .to_string();

    let (st, local_ex_1) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": local_code_1,
            "deviceName": "Local Phone Unreadable",
            "platform": "ios",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        local_ex_1["sessionToken"]
            .as_str()
            .is_some_and(|t| t.starts_with("cds_"))
    );

    fs::write(&mode_file, "malformed").expect("set malformed mode");

    let (st, local_pair_2) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(local_pair_2["loopbackOnly"], true);
    let local_code_2 = local_pair_2["code"]
        .as_str()
        .expect("local code 2")
        .to_string();

    let (st, local_ex_2) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": local_code_2,
            "deviceName": "Local Phone Malformed",
            "platform": "android",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        local_ex_2["sessionToken"]
            .as_str()
            .is_some_and(|t| t.starts_with("cds_"))
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_pairing_code_on_port_a_fails_after_switching_to_port_b_or_when_port_a_has_funnel() {
    let root = temp_dir("port-switch-mismatch");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let serve_state = root.join("serve-state.txt");
    let funnel_443_flag = root.join("funnel-443");

    let stub = bin_dir.join("tailscale-port-switch");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"desk-mac.tailnet.ts.net\"],\"Self\":{{\"DNSName\":\"desk-mac.tailnet.ts.net.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           funnel=\"\"\n\
           if [ -f \"{funnel}\" ]; then\n\
             funnel=',\"AllowFunnel\":{{\"desk-mac.tailnet.ts.net:443\":true}}'\n\
           fi\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"desk-mac.tailnet.ts.net:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}%s}}\\n' \"$sp\" \"$tgt\" \"$funnel\"\n\
           else\n\
             printf '{{%s}}\\n' \"${{funnel#,}}\"\n\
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
        state = serve_state.display(),
        funnel = funnel_443_flag.display(),
    );
    write_executable_script(&stub, &script);

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub));

    let (st, enabled_443) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 443 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_443["servePort"], 443);

    let (st, pair_443) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code_443 = pair_443["code"].as_str().expect("code 443").to_string();
    assert_eq!(pair_443["host"], "desk-mac.tailnet.ts.net");

    let (st, enabled_8443) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({ "servePort": 8443 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enabled_8443["servePort"], 8443);

    fs::write(&funnel_443_flag, "1").expect("set funnel 443");

    let (st, ex_res) = send_http_with_headers(
        main_port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        &[],
        Some(&json!({
            "code": code_443,
            "deviceName": "Port A Phone",
            "platform": "ios",
        })),
    )
    .await;
    assert_ne!(st, StatusCode::OK);
    assert!(ex_res.get("sessionToken").is_none());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn network_status_tracks_tailscale_probe_and_serve_listening_mode_with_fake_cli() {
    let root = temp_dir("net-ts-listening");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let args_log = root.join("args.log");
    let state_file = root.join("serve-state.txt");
    let magic_dns = "desk-mac.tailnet.ts.net";
    let status_json = format!(
        r#"{{"BackendState":"Running","Self":{{"DNSName":"{magic_dns}.","TailscaleIPs":["100.64.9.10"],"CapMap":{{"https":[]}}}}}}"#
    );
    let stub = write_stateful_stub_tailscale(
        &root,
        "tailscale-net-stub",
        magic_dns,
        &status_json,
        &state_file,
        &args_log,
        false,
    );

    let srv: RunningServer = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let main_port = srv.port();
    srv.set_test_tailscale_bin(Some(stub));

    let (st, probe) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network/tailscale/probe",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(probe["running"], true);
    assert_eq!(probe["httpsServeEnabled"], true);
    assert_eq!(probe["dnsName"], magic_dns);

    let (st, net_before) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(net_before["listening"], "loopback");
    assert_eq!(net_before["remote"], false);
    assert_eq!(net_before["addresses"].as_array().map(Vec::len), Some(1));

    let (st, ts_on) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/enable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ts_on["enabled"], true);

    let (st, net_after) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(net_after["listening"], "network");
    assert_eq!(net_after["remote"], false);
    let addrs = net_after["addresses"].as_array().expect("addresses");
    assert_eq!(addrs.len(), 2);
    assert_eq!(addrs[0]["kind"], "local");
    assert_eq!(addrs[1]["kind"], "vpn");
    assert_eq!(addrs[1]["url"], format!("https://{magic_dns}"));
    assert_eq!(net_after["candidates"], net_after["addresses"]);

    let (st, ts_off) = send_http_with_headers(
        main_port,
        "POST",
        "/api/network/tailscale/disable",
        None,
        Some(TEST_TOKEN),
        &[],
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ts_off["enabled"], false);

    let (st, net_off) = send_http_with_headers(
        main_port,
        "GET",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(net_off["listening"], "loopback");
    assert_eq!(net_off["addresses"].as_array().map(Vec::len), Some(1));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
