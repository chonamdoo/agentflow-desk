#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_tailscale_bin};
use af_desk_server::tailscale_serve::TAILSCALE_DESIRED_FILE;
use http::StatusCode;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "c123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const MAGIC_DNS: &str = "vm-serve.tail.ts.net";
const MAGIC_ORIGIN: &str = "https://vm-serve.tail.ts.net";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-cd4-desired-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

fn make_config(
    data_dir: &Path,
    lock_dir: &Path,
    headless_host: bool,
    host_mode: HostMode,
    instance_id: &str,
) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: Some(0),
        token: TEST_TOKEN.to_string(),
        version: "0.9.1-desired".to_string(),
        host_mode,
        headless_host,
        instance_id: instance_id.to_string(),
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

fn write_stateful_stub_tailscale(
    dir: &Path,
    host: &str,
    state_file: &Path,
    args_log: &Path,
) -> PathBuf {
    let script_path = dir.join("tailscale-desired-stub");
    let status_json = format!(
        r#"{{"BackendState":"Running","Self":{{"DNSName":"{host}.","TailscaleIPs":["100.64.20.30"],"CapMap":{{"https":[]}}}}}}"#
    );
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"{log}\"\n\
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
        log = args_log.display(),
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

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    host_header: Option<&str>,
    origin_header: Option<&str>,
    bearer: Option<&str>,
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
    let payload = match json_body {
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
    if let Some(orig) = origin_header {
        builder = builder.header(ORIGIN, orig);
    }
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if json_body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder.body(Full::new(payload)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn wait_for_tailscale_enabled(srv: &RunningServer, timeout: Duration) -> u16 {
    let deadline = Instant::now() + timeout;
    loop {
        if srv.tailscale_enabled()
            && let Some(port) = srv.tailscale_ingress_port()
        {
            return port;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for background tailscale serve auto-restore"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn enable_and_pair_mobile(srv: &RunningServer) -> (u16, String) {
    let (st, enabled) = send_http(
        srv.port(),
        "POST",
        "/api/network/tailscale/enable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "enable: {enabled}");
    assert_eq!(enabled["enabled"].as_bool(), Some(true));
    let ts_port = enabled["tsIngressPort"].as_u64().expect("ts port") as u16;

    let (st, pair) = send_http(
        srv.port(),
        "POST",
        "/api/network/tailscale/pair",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair: {pair}");
    let code = pair["code"].as_str().expect("pair code");
    let env_id = pair["environmentId"].as_str().expect("env id");

    let (st, ex) = send_http(
        ts_port,
        "POST",
        "/api/auth/pair/exchange",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        None,
        Some(&json!({
            "code": code,
            "deviceName": "Owner iPhone",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "exchange: {ex}");
    let session_token = ex["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string();
    (ts_port, session_token)
}

#[tokio::test]
async fn desired_serve_persists_and_auto_restores_across_restarts_in_normal_and_boot_hold() {
    let root = temp_dir("restore");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);

    let srv1 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-1"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn srv1");

    let (ts_port1, mobile_token) = enable_and_pair_mobile(&srv1).await;
    let (st, _) = send_http(
        ts_port1,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let desired_path = data_dir.join(TAILSCALE_DESIRED_FILE);
    assert!(desired_path.exists());
    let desired_json: Value =
        serde_json::from_str(&fs::read_to_string(&desired_path).expect("read desired"))
            .expect("parse desired");
    assert_eq!(desired_json["desired"].as_bool(), Some(true));
    assert_eq!(desired_json["servePort"].as_u64(), Some(443));

    srv1.shutdown().await;
    assert!(
        !state_file.exists(),
        "shutdown should tear down live serve route"
    );

    let srv2 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-2"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn srv2");
    let ts_port2 = wait_for_tailscale_enabled(&srv2, Duration::from_secs(5)).await;
    let (st, _) = send_http(
        ts_port2,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "existing mobile session passes after normal restart"
    );
    srv2.shutdown().await;

    let srv3 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::BootHold, "inst-3"),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn srv3");
    assert_eq!(srv3.current_host_mode(), HostMode::BootHold);
    let ts_port3 = wait_for_tailscale_enabled(&srv3, Duration::from_secs(5)).await;
    let (st, _) = send_http(
        ts_port3,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "existing mobile session passes after boot-hold restart"
    );
    srv3.shutdown().await;

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn startup_runs_stale_cleanup_before_restoring_desired_serve() {
    let root = temp_dir("stale-before-restore");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);

    let srv1 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-s1"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn srv1");
    let (_, mobile_token) = enable_and_pair_mobile(&srv1).await;
    srv1.shutdown().await;

    fs::write(&state_file, "443|http://127.0.0.1:49999\n").expect("write stale route");
    fs::write(
        data_dir.join("tailscale-serve-owner.json"),
        json!({
            "host": MAGIC_DNS,
            "serve_port": 443,
            "path": "/",
            "ingress_port": 49999,
            "pid": 999999
        })
        .to_string(),
    )
    .expect("write stale owner");
    fs::write(&args_log, "").expect("clear log");

    let srv2 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-s2"),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn srv2");
    let ts_port2 = wait_for_tailscale_enabled(&srv2, Duration::from_secs(5)).await;

    let lines: Vec<String> = fs::read_to_string(&args_log)
        .expect("read log")
        .lines()
        .map(ToString::to_string)
        .collect();
    let off_idx = lines
        .iter()
        .position(|l| l.starts_with("serve ") && l.ends_with(" off"))
        .expect("stale off command logged");
    let bg_idx = lines
        .iter()
        .position(|l| l.starts_with("serve --bg "))
        .expect("restore --bg command logged");
    assert!(
        off_idx < bg_idx,
        "stale cleanup must run before auto-restore: {lines:?}"
    );

    let (st, _) = send_http(
        ts_port2,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    srv2.shutdown().await;

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn disable_clears_desired_and_blocks_auto_restore_and_remote_requests_fail() {
    let root = temp_dir("disable");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);

    let srv_fresh = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-fresh"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn fresh");
    assert!(!srv_fresh.tailscale_enabled());
    assert_eq!(srv_fresh.tailscale_ingress_port(), None);

    let (old_ts_port, _mobile_token) = enable_and_pair_mobile(&srv_fresh).await;

    let (st, disabled) = send_http(
        srv_fresh.port(),
        "POST",
        "/api/network/tailscale/disable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "disable: {disabled}");
    assert_eq!(disabled["enabled"].as_bool(), Some(false));

    let desired_json: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join(TAILSCALE_DESIRED_FILE)).expect("read desired"),
    )
    .expect("parse desired");
    assert_eq!(desired_json["desired"].as_bool(), Some(false));
    srv_fresh.shutdown().await;

    let srv_after = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-after"),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn after disable");
    assert!(!srv_after.tailscale_enabled());
    assert_eq!(srv_after.tailscale_ingress_port(), None);
    assert!(
        TcpStream::connect(("127.0.0.1", old_ts_port))
            .await
            .is_err(),
        "old tailscale ingress port must remain closed after disable+restart"
    );
    srv_after.shutdown().await;

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn local_mac_non_headless_persists_auto_restores_and_disables_without_ssh_attach() {
    let root = temp_dir("local-mac-restore");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);

    let srv1 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Normal, "local-1"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn local srv1");
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        !srv1.tailscale_enabled(),
        "absent desired file on local Mac must keep serve off"
    );
    assert_eq!(srv1.tailscale_ingress_port(), None);
    assert_eq!(srv1.ssh_attach_port(), None);
    assert!(
        !args_log.exists(),
        "absent desired file must not invoke tailscale CLI on startup"
    );

    let (ts_port1, mobile_token) = enable_and_pair_mobile(&srv1).await;
    assert_eq!(srv1.ssh_attach_port(), None);
    let (issue_st, _) = send_http(
        srv1.port(),
        "POST",
        "/api/auth/device/issue",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(issue_st, StatusCode::NOT_FOUND);

    let (snap1_st, _) = send_http(
        ts_port1,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(snap1_st, StatusCode::OK);

    let desired_path = data_dir.join(TAILSCALE_DESIRED_FILE);
    assert!(desired_path.exists());
    let desired_json: Value =
        serde_json::from_str(&fs::read_to_string(&desired_path).expect("read desired"))
            .expect("parse desired");
    assert_eq!(desired_json["desired"].as_bool(), Some(true));
    assert_eq!(desired_json["servePort"].as_u64(), Some(443));

    srv1.shutdown().await;
    assert!(
        !state_file.exists(),
        "shutdown should tear down live serve route"
    );

    let srv2 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Normal, "local-2"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn local srv2");
    assert_eq!(
        srv2.ssh_attach_port(),
        None,
        "ssh-attach must stay off on local Mac restart"
    );
    let ts_port2 = wait_for_tailscale_enabled(&srv2, Duration::from_secs(5)).await;
    assert_eq!(srv2.ssh_attach_port(), None);
    let (issue2_st, _) = send_http(
        srv2.port(),
        "POST",
        "/api/auth/device/issue",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(issue2_st, StatusCode::NOT_FOUND);

    let (snap2_st, _) = send_http(
        ts_port2,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(
        snap2_st,
        StatusCode::OK,
        "existing mobile session passes after local Mac restart"
    );

    let (status_st, status_json) = send_http(
        srv2.port(),
        "GET",
        "/api/network/tailscale",
        None,
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status_st, StatusCode::OK);
    assert_eq!(status_json["enabled"].as_bool(), Some(true));
    assert_eq!(status_json["pairedDeviceCount"].as_u64(), Some(1));
    assert_eq!(status_json["state"].as_str(), Some("paired_active"));

    let (dis_st, disabled) = send_http(
        srv2.port(),
        "POST",
        "/api/network/tailscale/disable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(dis_st, StatusCode::OK, "disable: {disabled}");
    assert_eq!(disabled["enabled"].as_bool(), Some(false));
    let desired_after_disable: Value =
        serde_json::from_str(&fs::read_to_string(&desired_path).expect("read desired"))
            .expect("parse desired");
    assert_eq!(desired_after_disable["desired"].as_bool(), Some(false));

    srv2.shutdown().await;
    let _ = fs::remove_file(&args_log);

    let srv3 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Normal, "local-3"),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn local srv3");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        !srv3.tailscale_enabled(),
        "local Mac restart after disable must not restore serve"
    );
    assert_eq!(srv3.tailscale_ingress_port(), None);
    assert_eq!(srv3.ssh_attach_port(), None);
    assert!(
        TcpStream::connect(("127.0.0.1", ts_port2)).await.is_err(),
        "previous tailscale ingress port must remain closed after disable+restart"
    );
    assert!(
        !args_log.exists(),
        "desired=false must not invoke tailscale CLI on startup"
    );
    srv3.shutdown().await;

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn quarantine_and_adopting_do_not_restore_serve_and_clean_stale_route() {
    let root = temp_dir("no-restore-modes");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::write(
        data_dir.join(TAILSCALE_DESIRED_FILE),
        json!({ "desired": true, "servePort": 443 }).to_string(),
    )
    .expect("write desired");

    for (headless, mode, label) in [
        (true, HostMode::Quarantine, "headless-quarantine"),
        (true, HostMode::Adopting, "headless-adopting"),
        (false, HostMode::Quarantine, "local-quarantine"),
        (false, HostMode::Adopting, "local-adopting"),
    ] {
        let _ = fs::remove_file(&args_log);
        fs::write(&state_file, "443|http://127.0.0.1:49998\n").expect("write stale route");
        fs::write(
            data_dir.join("tailscale-serve-owner.json"),
            json!({
                "host": MAGIC_DNS,
                "serve_port": 443,
                "path": "/",
                "ingress_port": 49998,
                "pid": 999998
            })
            .to_string(),
        )
        .expect("write stale owner");

        let srv = spawn_server_with_tailscale_bin(
            make_config(&data_dir, &lock_dir, headless, mode, label),
            None,
            Some(stub_bin.clone()),
        )
        .await
        .expect("spawn server");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!srv.tailscale_enabled(), "{label} must not restore serve");
        assert_eq!(srv.tailscale_ingress_port(), None, "{label} no ts port");
        assert_eq!(srv.ssh_attach_port(), None, "{label} no ssh-attach port");
        assert!(
            !state_file.exists(),
            "{label} must clean up stale serve route"
        );
        let logged = fs::read_to_string(&args_log).unwrap_or_default();
        assert!(
            !logged.lines().any(|line| line.starts_with("serve --bg ")),
            "{label} must never run tailscale serve --bg: {logged}"
        );

        let (enable_st, enable_err) = send_http(
            srv.port(),
            "POST",
            "/api/network/tailscale/enable",
            None,
            None,
            Some(TEST_TOKEN),
            Some(&json!({})),
        )
        .await;
        assert_eq!(
            enable_st,
            StatusCode::CONFLICT,
            "{label} enable: {enable_err}"
        );
        assert_eq!(
            enable_err["error"]["code"].as_str(),
            Some("tailscale_host_mode_blocked"),
            "{label} error code"
        );
        assert!(!srv.tailscale_enabled(), "{label} enable must stay blocked");

        let state = srv.state();
        let (_cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let restored = state
            .tailscale_serve
            .restore_desired_serve(Arc::clone(&state), 0, cancel_rx, &[])
            .await;
        assert!(!restored, "{label} direct restore must be refused");

        srv.shutdown().await;
    }

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn desired_state_persist_failure_fails_enable_and_disable() {
    let root = temp_dir("persist-failure");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);

    let srv = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-pf"),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn server");

    let desired_path = data_dir.join(TAILSCALE_DESIRED_FILE);
    fs::create_dir_all(&desired_path).expect("create blocking dir at desired path");

    let (st, err_enable) = send_http(
        srv.port(),
        "POST",
        "/api/network/tailscale/enable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::INTERNAL_SERVER_ERROR,
        "enable: {err_enable}"
    );
    assert_eq!(
        err_enable["error"]["code"].as_str(),
        Some("tailscale_desired_persist_failed")
    );
    assert!(
        !srv.tailscale_enabled(),
        "failed enable must not stay active"
    );

    fs::remove_dir(&desired_path).expect("remove blocking dir");
    let (st, ok_enable) = send_http(
        srv.port(),
        "POST",
        "/api/network/tailscale/enable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "enable ok: {ok_enable}");
    assert!(srv.tailscale_enabled());

    fs::remove_file(&desired_path).expect("remove desired file");
    fs::create_dir_all(&desired_path).expect("create blocking dir before fast-path enable");

    let (st, err_fast_enable) = send_http(
        srv.port(),
        "POST",
        "/api/network/tailscale/enable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::INTERNAL_SERVER_ERROR,
        "fast-path enable: {err_fast_enable}"
    );
    assert_eq!(
        err_fast_enable["error"]["code"].as_str(),
        Some("tailscale_desired_persist_failed")
    );
    assert!(
        !srv.tailscale_enabled(),
        "failed fast-path enable must tear down active serve"
    );

    fs::remove_dir(&desired_path).expect("remove blocking dir before re-enable");
    let (st, ok_reenable) = send_http(
        srv.port(),
        "POST",
        "/api/network/tailscale/enable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "re-enable ok: {ok_reenable}");
    assert!(srv.tailscale_enabled());

    fs::remove_file(&desired_path).expect("remove desired file");
    fs::create_dir_all(&desired_path).expect("create blocking dir before disable");

    let (st, err_disable) = send_http(
        srv.port(),
        "POST",
        "/api/network/tailscale/disable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::INTERNAL_SERVER_ERROR,
        "disable: {err_disable}"
    );
    assert_eq!(
        err_disable["error"]["code"].as_str(),
        Some("tailscale_desired_persist_failed")
    );
    assert!(
        !srv.tailscale_enabled(),
        "disable must still tear down live serve even when desired-state persist fails"
    );
    assert!(
        !state_file.exists(),
        "live tailscale serve route must be removed on failed-persist disable"
    );

    fs::remove_dir(&desired_path).expect("remove blocking dir after check");
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn restore_retries_after_transient_boot_failure_and_recovers() {
    let root = temp_dir("boot-retry");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let counter_file = root.join("status-calls.txt");

    let healthy_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);
    let srv1 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-r1"),
        None,
        Some(healthy_bin),
    )
    .await
    .expect("spawn srv1");
    let (_, mobile_token) = enable_and_pair_mobile(&srv1).await;
    srv1.shutdown().await;

    let flaky_bin = root.join("tailscale-flaky-boot");
    let status_json = format!(
        r#"{{"BackendState":"Running","Self":{{"DNSName":"{MAGIC_DNS}.","TailscaleIPs":["100.64.20.30"],"CapMap":{{"https":[]}}}}}}"#
    );
    let flaky_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           n=0\n\
           if [ -f \"{counter}\" ]; then n=$(cat \"{counter}\"); fi\n\
           n=$((n + 1))\n\
           printf '%s' \"$n\" > \"{counter}\"\n\
           if [ \"$n\" -le 2 ]; then\n\
             printf 'tailscaled starting up\\n' >&2\n\
             exit 1\n\
           fi\n\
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
        counter = counter_file.display(),
        status_json = status_json,
        state = state_file.display(),
        host = MAGIC_DNS,
    );
    fs::write(&flaky_bin, flaky_script).expect("write flaky stub");
    let mut perms = fs::metadata(&flaky_bin).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&flaky_bin, perms).expect("chmod");

    let boot_start = Instant::now();
    let srv2 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-r2"),
        None,
        Some(flaky_bin),
    )
    .await
    .expect("spawn srv2");
    let (health_st, _) = send_http(srv2.port(), "GET", "/api/health", None, None, None, None).await;
    assert_eq!(health_st, StatusCode::OK);
    assert!(
        boot_start.elapsed() < Duration::from_secs(2),
        "startup must remain non-blocking while tailscale restore retries"
    );

    let ts_port2 = wait_for_tailscale_enabled(&srv2, Duration::from_secs(6)).await;
    let (st, _) = send_http(
        ts_port2,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn restore_backoff_cancels_immediately_on_shutdown() {
    let root = temp_dir("restore-cancel");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::write(
        data_dir.join(TAILSCALE_DESIRED_FILE),
        json!({ "desired": true, "servePort": 443 }).to_string(),
    )
    .expect("write desired");

    let failing_bin = root.join("tailscale-always-down");
    fs::write(
        &failing_bin,
        "#!/bin/sh\nprintf 'tailscaled unavailable\\n' >&2\nexit 1\n",
    )
    .expect("write failing stub");
    let mut perms = fs::metadata(&failing_bin).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&failing_bin, perms).expect("chmod");

    let srv = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, true, HostMode::Normal, "inst-cancel"),
        None,
        Some(failing_bin),
    )
    .await
    .expect("spawn server");

    let state = srv.state();
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    let restore_task = tokio::spawn(async move {
        state
            .tailscale_serve
            .restore_desired_serve(Arc::clone(&state), 0, cancel_rx, &[Duration::from_secs(30)])
            .await
    });

    tokio::time::sleep(Duration::from_millis(500)).await;
    let cancel_start = Instant::now();
    let _ = cancel_tx.send(true);
    let restored = tokio::time::timeout(Duration::from_secs(1), restore_task)
        .await
        .expect("restore backoff did not cancel on shutdown_rx")
        .expect("restore task join");
    assert!(!restored);
    assert!(
        cancel_start.elapsed() < Duration::from_secs(1),
        "restore cancellation should not wait for 30s backoff"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn legacy_upgrade_migrates_missing_desired_file_only_on_live_route_ownership_proof() {
    let root = temp_dir("legacy-upgrade");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_file = root.join("ts-state.txt");
    let args_log = root.join("ts-args.log");
    let stub_bin = write_stateful_stub_tailscale(&root, MAGIC_DNS, &state_file, &args_log);

    let srv1 = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Normal, "inst-up-1"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn srv1");
    let (_ts_port1, mobile_token) = enable_and_pair_mobile(&srv1).await;
    let desired_path = data_dir.join(TAILSCALE_DESIRED_FILE);
    fs::remove_file(&desired_path).expect("simulate missing desired file before shutdown");

    srv1.shutdown().await;
    assert!(
        desired_path.exists(),
        "shutdown with active serve must persist missing desired file"
    );
    let after_shutdown: Value =
        serde_json::from_str(&fs::read_to_string(&desired_path).expect("read desired"))
            .expect("parse desired");
    assert_eq!(after_shutdown["desired"].as_bool(), Some(true));

    fs::remove_file(&desired_path).expect("remove desired file");
    assert!(
        !state_file.exists(),
        "no live serve route exists after clean shutdown"
    );

    let srv_no_route = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Normal, "inst-no-rt"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn srv without live route");
    assert!(
        !desired_path.exists(),
        "paired session alone without live route ownership must not write desired: true"
    );
    assert!(!srv_no_route.tailscale_enabled());
    srv_no_route.shutdown().await;

    fs::write(&state_file, "443|http://127.0.0.1:49991\n").expect("seed live stale serve route");
    fs::write(
        data_dir.join("tailscale-serve-owner.json"),
        json!({
            "host": MAGIC_DNS,
            "serve_port": 443,
            "path": "/",
            "ingress_port": 49991,
            "pid": 999999
        })
        .to_string(),
    )
    .expect("seed stale owner file");

    let srv_quarantine = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Quarantine, "inst-q"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn quarantine server");
    assert!(
        !desired_path.exists(),
        "quarantine stale cleanup must never migrate desired: true"
    );
    assert!(!srv_quarantine.tailscale_enabled());
    assert!(
        !state_file.exists(),
        "quarantine must still clean up stale route"
    );
    srv_quarantine.shutdown().await;

    fs::write(&state_file, "443|http://127.0.0.1:49992\n").expect("seed live stale serve route");
    fs::write(
        data_dir.join("tailscale-serve-owner.json"),
        json!({
            "host": MAGIC_DNS,
            "serve_port": 443,
            "path": "/",
            "ingress_port": 49992,
            "pid": 999999
        })
        .to_string(),
    )
    .expect("seed stale owner file");

    let srv_migrated = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Normal, "inst-mig"),
        None,
        Some(stub_bin.clone()),
    )
    .await
    .expect("spawn normal server with stale owned route");
    let ts_port_mig = wait_for_tailscale_enabled(&srv_migrated, Duration::from_secs(5)).await;
    let migrated_json: Value =
        serde_json::from_str(&fs::read_to_string(&desired_path).expect("read migrated desired"))
            .expect("parse migrated desired");
    assert_eq!(migrated_json["desired"].as_bool(), Some(true));
    assert_eq!(migrated_json["servePort"].as_u64(), Some(443));
    let (st, _) = send_http(
        ts_port_mig,
        "GET",
        "/api/snapshot",
        Some(MAGIC_DNS),
        Some(MAGIC_ORIGIN),
        Some(&mobile_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st_dis, _) = send_http(
        srv_migrated.port(),
        "POST",
        "/api/network/tailscale/disable",
        None,
        None,
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_dis, StatusCode::OK);
    srv_migrated.shutdown().await;

    fs::write(&state_file, "443|http://127.0.0.1:49993\n").expect("seed stale route after disable");
    fs::write(
        data_dir.join("tailscale-serve-owner.json"),
        json!({
            "host": MAGIC_DNS,
            "serve_port": 443,
            "path": "/",
            "ingress_port": 49993,
            "pid": 999999
        })
        .to_string(),
    )
    .expect("seed stale owner after disable");
    let srv_disabled = spawn_server_with_tailscale_bin(
        make_config(&data_dir, &lock_dir, false, HostMode::Normal, "inst-dis"),
        None,
        Some(stub_bin),
    )
    .await
    .expect("spawn disabled server");
    let after_dis: Value =
        serde_json::from_str(&fs::read_to_string(&desired_path).expect("read desired after disable"))
            .expect("parse desired after disable");
    assert_eq!(
        after_dis["desired"].as_bool(),
        Some(false),
        "explicit desired: false must never be overwritten by stale route migration"
    );
    assert!(!srv_disabled.tailscale_enabled());
    srv_disabled.shutdown().await;

    let sym_root = temp_dir("desired-symlink-guard");
    let outside_target = sym_root.join("outside.json");
    let manager = af_desk_server::tailscale_serve::TailscaleServeManager::with_data_dir(Some(
        sym_root.join("data"),
    ));
    fs::create_dir_all(sym_root.join("data")).expect("mkdir sym data");
    std::os::unix::fs::symlink(
        &outside_target,
        sym_root.join("data").join(TAILSCALE_DESIRED_FILE),
    )
    .expect("create dangling symlink");
    assert!(
        !manager.ensure_desired_if_absent(443),
        "dangling symlink at desired path must be rejected"
    );
    assert!(!outside_target.exists());

    let dir_root = temp_dir("desired-dir-guard");
    let dir_data = dir_root.join("data");
    fs::create_dir_all(dir_data.join(TAILSCALE_DESIRED_FILE)).expect("create blocking dir");
    let dir_manager = af_desk_server::tailscale_serve::TailscaleServeManager::with_data_dir(Some(
        dir_data,
    ));
    assert!(
        !dir_manager.ensure_desired_if_absent(443),
        "blocking directory at desired path must be rejected"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&sym_root);
    let _ = fs::remove_dir_all(&dir_root);
}
