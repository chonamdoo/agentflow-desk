#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use futures_util::StreamExt;
use http::StatusCode;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-ts".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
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

    let (st, pair_before_https) = send_http_with_headers(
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

    let ready_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-ready",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"Desk-Mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        "{}",
        &args_log,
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
    let expected_serve_cmd = format!("serve --bg --yes --https=443 http://127.0.0.1:{ingress_port}");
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
    let hello_json: Value =
        serde_json::from_str(hello.to_text().expect("text")).expect("json");
    assert_eq!(hello_json["type"], "hello");
    let _ = ws.close(None).await;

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
    assert!(logged_after_disable.contains("serve --https=443 off"));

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
async fn afdesk_tailscale_bin_env_discovers_stub_binary_in_child_process() {
    let root = temp_dir("env-bin");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let args_log = root.join("args.log");

    let stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-env",
        r#"{"BackendState":"Running","Self":{"DNSName":"env-host.tailnet.ts.net.","TailscaleIPs":["100.64.0.12"],"CapMap":{"https":[]}}}"#,
        "{}",
        &args_log,
    );

    let probe_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind port");
    let port = probe_listener.local_addr().expect("addr").port();
    drop(probe_listener);

    let token_file = root.join("token");
    fs::write(&token_file, TEST_TOKEN).expect("write token");
    let mut perms = fs::metadata(&token_file).expect("stat").permissions();
    perms.set_mode(0o600);
    fs::set_permissions(&token_file, perms).expect("chmod token");

    let mut child = Command::new(env!("CARGO_BIN_EXE_af-desk-server"))
        .args([
            "--port",
            &port.to_string(),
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
        .expect("spawn af-desk-server");

    let mut ready = false;
    for _ in 0..40 {
        if let Ok(Ok((StatusCode::OK, _))) = tokio::time::timeout(
            Duration::from_millis(200),
            async {
                if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
                    Ok::<_, ()>(
                        send_http_with_headers(port, "GET", "/api/health", None, None, &[], None)
                            .await,
                    )
                } else {
                    Err(())
                }
            },
        )
        .await
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "af-desk-server did not become ready");

    let (st, probe) = send_http_with_headers(
        port,
        "GET",
        "/api/network/tailscale/probe",
        None,
        Some(TEST_TOKEN),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(probe["available"], true);
    assert_eq!(probe["running"], true);
    assert_eq!(probe["dnsName"], "env-host.tailnet.ts.net");
    assert_eq!(probe["httpsServeEnabled"], true);

    let _ = child.start_kill();
    let _ = child.wait().await;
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

    let ready_stub = write_stub_tailscale(
        &bin_dir,
        "tailscale-ready",
        r#"{"BackendState":"Running","CertDomains":["desk-mac.tailnet.ts.net"],"Self":{"DNSName":"desk-mac.tailnet.ts.net.","TailscaleIPs":["100.64.0.9"]}}"#,
        "{}",
        &args_log,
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
           cat <<'JSON'\n\
{{}}\n\
JSON\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        args_log.display(),
        up_flag.display(),
        up_flag.display()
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
