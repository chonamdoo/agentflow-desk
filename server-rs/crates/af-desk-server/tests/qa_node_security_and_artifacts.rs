#![forbid(unsafe_code)]

#[path = "support/qa_evidence.rs"]
mod qa_evidence;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::automations_github_qa::{
    MAX_QA_ARTIFACT_BYTES, MAX_QA_JOB_ARTIFACTS_BYTES, MAX_QA_TOTAL_ARTIFACTS_BYTES,
    check_qa_artifact_quotas,
};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const VALID_PNG_A: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01alpha";
const VALID_PNG_B: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01bravo";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-qa170-sec-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_raw_request(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let default_host = format!("127.0.0.1:{port}");
    send_raw_request_inner(
        port,
        method,
        path,
        (&default_host, bearer, cookie),
        content_type,
        body,
    )
    .await
}

async fn send_raw_request_inner(
    port: u16,
    method: &str,
    path: &str,
    auth: (&str, Option<&str>, Option<&str>),
    content_type: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let (host_hdr, bearer, cookie) = auth;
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
        .method(method)
        .uri(path)
        .header("host", host_hdr);
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    if let Some(ck) = cookie {
        builder = builder.header("cookie", ck);
    }
    if let Some(ct) = content_type {
        builder = builder.header("content-type", ct);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(body)))
        .expect("build request");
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

async fn send_json_auth(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let (ct, bytes) = match body {
        Some(v) => (
            Some("application/json"),
            serde_json::to_vec(v).expect("serialize json"),
        ),
        None => (None, Vec::new()),
    };
    send_raw_request(port, method, path, bearer, None, ct, bytes).await
}

async fn spawn_server_with_mode(
    label: &str,
    host_mode: HostMode,
) -> (PathBuf, u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-qa-sec".to_string(),
        host_mode,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: format!("inst-qa-sec-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (root, port, state, task)
}

async fn pair_session(
    port: u16,
    scope: &str,
    node_id: Option<&str>,
    project_ids: &[&str],
    platforms: &[&str],
    device_name: &str,
) -> (String, String, Option<String>) {
    let mut pair_req = json!({ "scope": scope, "allowLoopback": true });
    if let Some(nid) = node_id {
        pair_req["nodeId"] = json!(nid);
    }
    if scope == "qa:node" {
        pair_req["projectIds"] = json!(project_ids);
        if !platforms.is_empty() {
            pair_req["platforms"] = json!(platforms);
        }
    }
    let (st, issued) = send_json_auth(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&pair_req),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair issuance failed: {issued}");
    assert_eq!(issued["scope"], scope);
    let code = issued["code"].as_str().expect("pair code").to_string();

    let (st, exchanged) = send_json_auth(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": code,
            "deviceName": device_name,
            "scope": scope,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
    assert_eq!(exchanged["scope"], scope);
    let session_id = exchanged["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let token = exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string();
    let bound_node_id = exchanged["nodeId"].as_str().map(ToString::to_string);
    (session_id, token, bound_node_id)
}

#[tokio::test]
async fn qa_node_scope_isolation_and_spoofing_rejected() {
    let (root, port, state, task) = spawn_server_with_mode("scope-sec", HostMode::Normal).await;
    let repo_path = root.join("repo");

    let (st, proj) = send_json_auth(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "path": repo_path.display().to_string(), "name": "SecProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, bad_scope_pair) = send_json_auth(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "admin:root", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_scope_pair["error"]["code"], "invalid_scope");

    let (st, bad_node_id_pair) = send_json_auth(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "qa:node", "nodeId": "../bad", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_node_id_pair["error"]["code"], "invalid_node_id");

    let (st, bad_scope_exch) = send_json_auth(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({ "code": "afp_deadbeef", "scope": "admin:root" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_scope_exch["error"]["code"], "invalid_scope");

    let (st, unregistered_node) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(TEST_TOKEN),
        Some(&json!({ "nodeId": "nonexistent-qa-node" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(unregistered_node["error"]["code"], "qa_node_unauthorized");

    let (st, unauth) =
        send_json_auth(port, "POST", "/api/qa-node/claim", None, Some(&json!({}))).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "unauth must fail: {unauth}");

    let cookie_header = format!("codeden_token_{port}={TEST_TOKEN}");
    let (st, cookie_127_resp) = send_raw_request(
        port,
        "POST",
        "/api/qa-node/claim",
        None,
        Some(&cookie_header),
        Some("application/json"),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::UNAUTHORIZED,
        "cookie auth must be refused on 127.0.0.1: {cookie_127_resp}"
    );
    let ui_host_header = format!("{}:{port}", state.ui_host());
    let (st, cookie_resp) = send_raw_request_inner(
        port,
        "POST",
        "/api/qa-node/claim",
        (&ui_host_header, None, Some(&cookie_header)),
        Some("application/json"),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "web cookie must not access /api/qa-node/*: {cookie_resp}"
    );

    let (_, mobile_std_token, _) =
        pair_session(port, "mobile:standard", None, &[], &[], "OwnerPhone").await;
    let (_, mobile_ro_token, _) =
        pair_session(port, "mobile:readonly", None, &[], &[], "ReadonlyPhone").await;

    for tok in [&mobile_std_token, &mobile_ro_token] {
        let (st, resp) = send_json_auth(
            port,
            "POST",
            "/api/qa-node/claim",
            Some(tok),
            Some(&json!({})),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "mobile token must be denied: {resp}"
        );
        assert_eq!(resp["error"]["code"], "forbidden");
    }

    let (st, mobile_pair) = send_json_auth(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, escalate_err) = send_json_auth(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": mobile_pair["code"],
            "deviceName": "Escalator",
            "scope": "qa:node"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "mobile grant cannot escalate to qa:node: {escalate_err}"
    );

    let (st, qa_pair_grant) = send_json_auth(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({
            "scope": "qa:node",
            "nodeId": "node-fixed",
            "projectIds": [pid],
            "platforms": ["android"],
            "allowLoopback": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(qa_pair_grant["nodeId"], "node-fixed");
    assert_eq!(qa_pair_grant["projectIds"], json!([pid]));
    assert_eq!(qa_pair_grant["platforms"], json!(["android"]));

    let (st, cross_scope_err) = send_json_auth(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": qa_pair_grant["code"],
            "deviceName": "SneakyPhone",
            "scope": "mobile:standard"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "qa:node grant cannot exchange for mobile:standard: {cross_scope_err}"
    );

    let (st, wrong_node_err) = send_json_auth(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": qa_pair_grant["code"],
            "deviceName": "WrongNode",
            "scope": "qa:node",
            "nodeId": "node-other"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "mismatched nodeId on exchange must fail: {wrong_node_err}"
    );
    assert_eq!(wrong_node_err["error"]["code"], "qa_node_identity_mismatch");

    let (st, wider_proj_err) = send_json_auth(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": qa_pair_grant["code"],
            "deviceName": "WiderProjNode",
            "scope": "qa:node",
            "projectIds": ["other-project"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "self-selected projectIds exceeding grant must fail: {wider_proj_err}"
    );
    assert_eq!(wider_proj_err["error"]["code"], "qa_node_scope_mismatch");

    let (st, wider_plat_err) = send_json_auth(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": qa_pair_grant["code"],
            "deviceName": "WiderPlatNode",
            "scope": "qa:node",
            "platforms": ["ios"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "self-selected platforms exceeding grant must fail: {wider_plat_err}"
    );
    assert_eq!(wider_plat_err["error"]["code"], "qa_node_scope_mismatch");

    let (_, token_empty_allowlist, _) = pair_session(
        port,
        "qa:node",
        Some("node-empty"),
        &[],
        &["android"],
        "MacQA-Empty",
    )
    .await;

    let (sess_a, token_a, node_a) = pair_session(
        port,
        "qa:node",
        Some("node-alpha"),
        &[&pid],
        &["android"],
        "MacQA-Alpha",
    )
    .await;
    assert_eq!(node_a.as_deref(), Some("node-alpha"));

    let (_, token_b, node_b) = pair_session(
        port,
        "qa:node",
        Some("node-beta"),
        &[&pid],
        &["android", "ios"],
        "MacQA-Beta",
    )
    .await;
    assert_eq!(node_b.as_deref(), Some("node-beta"));

    let (st, reg_expand_proj) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&token_a),
        Some(&json!({ "projectIds": ["ungranted-proj"] })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(reg_expand_proj["error"]["code"], "qa_node_scope_mismatch");

    let (st, reg_expand_plat) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&token_a),
        Some(&json!({ "platforms": ["ios"] })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(reg_expand_plat["error"]["code"], "qa_node_scope_mismatch");

    let (st, health) = send_json_auth(port, "GET", "/api/health", Some(&token_a), None).await;
    assert_eq!(st, StatusCode::OK, "qa:node may read /api/health: {health}");

    for (method, path) in [
        ("GET", "/api/projects"),
        ("POST", "/api/af/start"),
        ("GET", "/api/qa/requests"),
        ("POST", "/api/qa/requests/req-1/approve"),
        ("POST", "/api/auth/ws-ticket"),
        ("GET", "/api/bots"),
        ("GET", "/api/rooms"),
        ("GET", "/api/network"),
        ("GET", "/api/snapshot"),
    ] {
        let (st, resp) = send_json_auth(port, method, path, Some(&token_a), None).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "qa:node must be rejected on {method} {path}: {resp}"
        );
        assert_eq!(resp["error"]["code"], "forbidden");
    }

    let (st, spoof_hb) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/heartbeat",
        Some(&token_a),
        Some(&json!({ "nodeId": "node-beta" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "spoofed heartbeat must 403: {spoof_hb}"
    );
    assert_eq!(spoof_hb["error"]["code"], "qa_node_identity_mismatch");

    let (st, spoof_claim) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&token_a),
        Some(&json!({ "nodeId": "node-beta" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "spoofed claim must 403: {spoof_claim}"
    );
    assert_eq!(spoof_claim["error"]["code"], "qa_node_identity_mismatch");

    let (st, created) = send_json_auth(
        port,
        "POST",
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-sec-1",
            "projectId": pid,
            "afRun": "run-sec-1",
            "commitSha": "abc1234",
            "suiteId": "smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create qa request: {created}");
    let (st, _) = send_json_auth(
        port,
        "POST",
        "/api/qa/requests/req-sec-1/approve",
        Some(TEST_TOKEN),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, empty_claim) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&token_empty_allowlist),
        Some(&json!({ "platforms": ["android"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        empty_claim["job"].is_null(),
        "empty projectIds allowlist must grant zero projects, not wildcard: {empty_claim}"
    );

    let (st, claimed_b) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&token_b),
        Some(&json!({ "platforms": ["android"], "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "node-beta claim: {claimed_b}");
    assert_eq!(claimed_b["job"]["nodeId"], "node-beta");
    let lease_b = claimed_b["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();

    let (st, hijack_start_spoof) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/jobs/req-sec-1/android/1/started",
        Some(&token_a),
        Some(&json!({ "leaseId": lease_b, "nodeId": "node-beta" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        hijack_start_spoof["error"]["code"],
        "qa_node_identity_mismatch"
    );

    let (st, hijack_start_implicit) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/jobs/req-sec-1/android/1/started",
        Some(&token_a),
        Some(&json!({ "leaseId": lease_b })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        hijack_start_implicit["error"]["code"],
        "lease_owner_mismatch"
    );

    let (st, hijack_art) = send_raw_request(
        port,
        "PUT",
        "/api/qa-node/jobs/req-sec-1/android/1/artifacts/hijack.png",
        Some(&token_a),
        None,
        Some("image/png"),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "node-alpha cannot upload to node-beta attempt: {hijack_art}"
    );
    assert_eq!(hijack_art["error"]["code"], "lease_owner_mismatch");

    let (st, reg_b_sims) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&token_b),
        Some(&json!({
            "simulators": [{ "platform": "android", "udidOrAvd": "sec-android" }]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "node-beta register simulators: {reg_b_sims}"
    );

    let (st, started_b) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/jobs/req-sec-1/android/1/started",
        Some(&token_b),
        Some(&json!({ "leaseId": lease_b, "deviceId": "sec-android" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "node-beta own start: {started_b}");
    assert_eq!(started_b["state"], "running");

    let sha_art = "a".repeat(64);
    qa_evidence::upload_qa_evidence(port, &token_b, "req-sec-1", "android", 1).await;
    let (st, reported_b) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/jobs/req-sec-1/android/1/report",
        Some(&token_b),
        Some(&json!({
            "leaseId": lease_b,
            "deviceId": "sec-android",
            "devices": [{ "id": "sec-android", "platform": "android" }],
            "verdict": "PASS",
            "builtCommitSha": "abc1234",
            "checkoutSha": "abc1234",
            "artifactSha256": sha_art,
            "installedSha256": sha_art,
            "appQaRunId": "dq-req-sec-1-android-1",
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "sec-android" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "node-beta report: {reported_b}");
    assert_eq!(reported_b["verdict"], "PASS");

    let (st, hijack_report_no_lease) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/jobs/req-sec-1/android/1/report",
        Some(&token_a),
        Some(&json!({ "verdict": "FAIL" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "node-alpha cannot overwrite reported verdict without leaseId: {hijack_report_no_lease}"
    );
    assert_eq!(
        hijack_report_no_lease["error"]["code"],
        "lease_owner_mismatch"
    );

    let (st, hijack_report_flat_no_lease) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/report",
        Some(&token_a),
        Some(&json!({
            "requestId": "req-sec-1",
            "platform": "android",
            "attempt": 1,
            "verdict": "FAIL"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        hijack_report_flat_no_lease["error"]["code"],
        "lease_owner_mismatch"
    );

    let (st, hijack_report_with_lease) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/jobs/req-sec-1/android/1/report",
        Some(&token_a),
        Some(&json!({ "leaseId": lease_b, "verdict": "FAIL" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        hijack_report_with_lease["error"]["code"],
        "lease_owner_mismatch"
    );

    let (st, req_after_hijack) = send_json_auth(
        port,
        "GET",
        "/api/qa/requests/req-sec-1",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(req_after_hijack["attempts"][0]["verdict"], "PASS");

    let (st, revoked) = send_json_auth(
        port,
        "DELETE",
        &format!("/api/network/devices/{sess_a}"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "revoke node-alpha: {revoked}");

    let (st, after_revoke) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/heartbeat",
        Some(&token_a),
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::UNAUTHORIZED,
        "revoked qa:node token must 401: {after_revoke}"
    );

    let persisted_reloader = af_desk_server::routes_batch2::Batch2State::default();
    persisted_reloader.load_mobile_sessions(state.data_dir.as_deref().expect("data_dir"));
    let reloaded_b = persisted_reloader
        .verify_cds_token(&token_b)
        .expect("qa:node session must reload from disk");
    assert_eq!(reloaded_b.scope, "qa:node");
    assert_eq!(reloaded_b.node_id.as_deref(), Some("node-beta"));
    assert_eq!(reloaded_b.allowed_project_ids, vec![pid]);
    assert_eq!(
        reloaded_b.allowed_platforms,
        vec!["android".to_string(), "ios".to_string()]
    );

    task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_artifact_upload_enforces_disk_guard_atomic_idempotency_and_traversal() {
    let (root, port, state, task) = spawn_server_with_mode("artifacts", HostMode::Normal).await;
    let repo_path = root.join("repo");
    let data_dir = state.data_dir.as_ref().expect("data_dir").clone();

    let (st, proj) = send_json_auth(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "path": repo_path.display().to_string(), "name": "ArtProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (_, token_qa, _) = pair_session(
        port,
        "qa:node",
        Some("node-art-1"),
        &[&pid],
        &["android", "ios"],
        "MacArt",
    )
    .await;

    let (st, _) = send_json_auth(
        port,
        "POST",
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-art-1",
            "projectId": pid,
            "afRun": "run-art-1",
            "commitSha": "def5678",
            "suiteId": "smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = send_json_auth(
        port,
        "POST",
        "/api/qa/requests/req-art-1/approve",
        Some(TEST_TOKEN),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, claimed) = send_json_auth(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&token_qa),
        Some(&json!({ "platforms": ["android"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(claimed["job"]["requestId"], "req-art-1");

    state
        .batch3_state
        .disk_guard
        .set_override_free_bytes(Some(1_900_000_000));
    let (st, low_disk) = send_raw_request(
        port,
        "PUT",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/lowdisk.png",
        Some(&token_qa),
        None,
        Some("image/png"),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::INSUFFICIENT_STORAGE,
        "below 2GiB must return 507: {low_disk}"
    );
    assert_eq!(low_disk["error"]["code"], "insufficient_disk_space");
    assert!(
        !data_dir
            .join("qa-artifacts/req-art-1/android/1/lowdisk.png")
            .exists(),
        "507 must not write artifact file"
    );
    let db = state.db.as_ref().expect("db");
    assert!(
        db.get_qa_artifact_meta("req-art-1", "android", 1, "lowdisk.png")
            .expect("meta query")
            .is_none(),
        "507 must not insert DB row"
    );

    state.batch3_state.disk_guard.set_override_free_bytes(None);

    let (st, first_put) = send_raw_request(
        port,
        "PUT",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/shot-1.png",
        Some(&token_qa),
        None,
        Some("image/png"),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "first artifact upload: {first_put}");
    let first_sha = first_put["sha256"].as_str().expect("sha256").to_string();
    let art_dir = data_dir.join("qa-artifacts/req-art-1/android/1");
    let entries: Vec<String> = fs::read_dir(&art_dir)
        .expect("read art dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["shot-1.png".to_string()]);
    assert_eq!(
        fs::read(art_dir.join("shot-1.png")).expect("read"),
        VALID_PNG_A
    );

    let (st, same_put) = send_raw_request(
        port,
        "PUT",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/shot-1.png",
        Some(&token_qa),
        None,
        Some("image/png"),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "idempotent re-upload must 200: {same_put}"
    );
    assert_eq!(same_put["sha256"], first_sha);
    assert_eq!(same_put["idempotent"], true);

    let (st, conflict_put) = send_raw_request(
        port,
        "PUT",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/shot-1.png",
        Some(&token_qa),
        None,
        Some("image/png"),
        VALID_PNG_B.to_vec(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "conflicting digest must return 409: {conflict_put}"
    );
    assert_eq!(conflict_put["error"]["code"], "artifact_conflict");
    assert_eq!(
        fs::read(art_dir.join("shot-1.png")).expect("read unchanged"),
        VALID_PNG_A
    );

    for bad_path in [
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/..%5c..%5cevil.png",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/..%2f..%2fevil.png",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/sub/nested.png",
    ] {
        let (st, bad_resp) = send_raw_request(
            port,
            "PUT",
            bad_path,
            Some(&token_qa),
            None,
            Some("image/png"),
            VALID_PNG_A.to_vec(),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "traversal path {bad_path} must be 400: {bad_resp}"
        );
        assert_eq!(bad_resp["error"]["code"], "invalid_path");
    }
    let (st, dotdot_resp) = send_raw_request(
        port,
        "PUT",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/%2e%2e/evil.png",
        Some(&token_qa),
        None,
        Some("image/png"),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert!(
        st == StatusCode::BAD_REQUEST || st == StatusCode::NOT_FOUND,
        "dotdot traversal must be rejected: {st} {dotdot_resp}"
    );
    assert!(
        !data_dir
            .join("qa-artifacts/req-art-1/android/1/evil.png")
            .exists()
    );
    assert!(!data_dir.join("qa-artifacts/evil.png").exists());

    let (r1, r2) = tokio::join!(
        send_raw_request(
            port,
            "PUT",
            "/api/qa-node/jobs/req-art-1/android/1/artifacts/race.png",
            Some(&token_qa),
            None,
            Some("image/png"),
            VALID_PNG_A.to_vec(),
        ),
        send_raw_request(
            port,
            "PUT",
            "/api/qa-node/jobs/req-art-1/android/1/artifacts/race.png",
            Some(&token_qa),
            None,
            Some("image/png"),
            VALID_PNG_B.to_vec(),
        )
    );
    let statuses = [r1.0, r2.0];
    assert!(
        statuses.contains(&StatusCode::OK) && statuses.contains(&StatusCode::CONFLICT),
        "concurrent conflicting PUT must yield one 200 and one 409, got {statuses:?}: r1={} r2={}",
        r1.1,
        r2.1
    );
    let winner_bytes = if r1.0 == StatusCode::OK {
        VALID_PNG_A
    } else {
        VALID_PNG_B
    };
    let winner_sha = if r1.0 == StatusCode::OK {
        r1.1["sha256"].as_str().expect("winner sha").to_string()
    } else {
        r2.1["sha256"].as_str().expect("winner sha").to_string()
    };
    assert_eq!(
        fs::read(art_dir.join("race.png")).expect("winner file must survive"),
        winner_bytes
    );
    let (_, db_race_sha, _) = db
        .get_qa_artifact_meta("req-art-1", "android", 1, "race.png")
        .expect("race meta")
        .expect("race row must exist");
    assert_eq!(db_race_sha, winner_sha);

    let oversized_len = (MAX_QA_ARTIFACT_BYTES as usize) + 1;
    let mut oversized_body = vec![b'x'; oversized_len];
    oversized_body[..VALID_PNG_A.len()].copy_from_slice(VALID_PNG_A);
    let (st, oversized_resp) = send_raw_request(
        port,
        "PUT",
        "/api/qa-node/jobs/req-art-1/android/1/artifacts/oversized.png",
        Some(&token_qa),
        None,
        Some("image/png"),
        oversized_body,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::INSUFFICIENT_STORAGE,
        "HTTP PUT >20 MiB must return 507 per CONTRACTS.md §27.6: {oversized_resp}"
    );
    assert_eq!(oversized_resp["error"]["code"], "artifact_too_large");
    assert!(!art_dir.join("oversized.png").exists());
    assert!(
        db.get_qa_artifact_meta("req-art-1", "android", 1, "oversized.png")
            .expect("oversized meta")
            .is_none()
    );

    assert_eq!(MAX_QA_ARTIFACT_BYTES, 20 * 1024 * 1024);
    assert_eq!(MAX_QA_JOB_ARTIFACTS_BYTES, 200 * 1024 * 1024);
    assert_eq!(MAX_QA_TOTAL_ARTIFACTS_BYTES, 5 * 1024 * 1024 * 1024);

    let file_cap = check_qa_artifact_quotas(
        MAX_QA_ARTIFACT_BYTES + 1,
        0,
        0,
        MAX_QA_ARTIFACT_BYTES,
        MAX_QA_JOB_ARTIFACTS_BYTES,
        MAX_QA_TOTAL_ARTIFACTS_BYTES,
    )
    .expect_err("file over 20 MiB must fail");
    assert_eq!(file_cap.0, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(file_cap.1, "artifact_too_large");

    let job_cap = check_qa_artifact_quotas(
        1024,
        MAX_QA_JOB_ARTIFACTS_BYTES,
        MAX_QA_JOB_ARTIFACTS_BYTES,
        MAX_QA_ARTIFACT_BYTES,
        MAX_QA_JOB_ARTIFACTS_BYTES,
        MAX_QA_TOTAL_ARTIFACTS_BYTES,
    )
    .expect_err("job over 200 MiB must fail");
    assert_eq!(job_cap.0, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(job_cap.1, "qa_job_artifact_quota_exceeded");

    let total_cap = check_qa_artifact_quotas(
        1024,
        0,
        MAX_QA_TOTAL_ARTIFACTS_BYTES,
        MAX_QA_ARTIFACT_BYTES,
        MAX_QA_JOB_ARTIFACTS_BYTES,
        MAX_QA_TOTAL_ARTIFACTS_BYTES,
    )
    .expect_err("total 5 GiB quota exceeded must fail");
    assert_eq!(total_cap.0, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(total_cap.1, "qa_artifact_quota_exceeded");

    task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn boot_hold_blocks_rooms_qa_sessions_and_self_improvement_mutations() {
    let (root, port, state, task) = spawn_server_with_mode("boot-hold", HostMode::BootHold).await;

    let (st, health) = send_json_auth(port, "GET", "/api/health", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(health["hostMode"], "boot-hold");

    for path in [
        "/api/bots/rooms/room-1/messages",
        "/api/bots/rooms/room-1/advance",
        "/api/bots/rooms/room-1/cards/card-1/commit",
        "/api/rooms/room-1/messages",
        "/api/rooms/room-1/chains",
        "/api/rooms/room-1/trigger",
        "/api/qa/sessions",
        "/api/qa/browser/sessions",
        "/api/qa/requests/req-1/run",
        "/api/qa-node/claim",
        "/api/qa-node/started",
        "/api/qa-node/jobs/req-1/android/1/started",
        "/api/projects/proj-1/self-improvement/refresh",
    ] {
        let (st, resp) =
            send_json_auth(port, "POST", path, Some(TEST_TOKEN), Some(&json!({}))).await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "POST {path} must be blocked with 409 during boot-hold: {resp}"
        );
        assert_eq!(resp["error"]["code"], "host_boot_hold");
    }

    for allowed_in_hold in [
        "/api/qa-node/heartbeat",
        "/api/qa-node/jobs/req-1/android/1/report",
        "/api/qa-node/jobs/req-1/android/1/cancel-ack",
    ] {
        let (_, resp) = send_json_auth(
            port,
            "POST",
            allowed_in_hold,
            Some(TEST_TOKEN),
            Some(&json!({})),
        )
        .await;
        assert_ne!(
            resp["error"]["code"], "host_boot_hold",
            "POST {allowed_in_hold} must NOT be blocked by boot-hold: {resp}"
        );
    }

    task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[cfg(feature = "test-support")]
#[tokio::test]
async fn encrypted_remote_qa_node_enforces_lifecycle_routes_and_scope_boundaries() {
    use af_desk_server::encrypted_remote_ingress::{
        ENCRYPTED_REMOTE_DISABLED_CODE, ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE,
        ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE, REMOTE_SCOPE_DESKTOP_ATTACH,
        REMOTE_SCOPE_MOBILE_READONLY, REMOTE_SCOPE_MOBILE_STANDARD, REMOTE_SCOPE_QA_NODE,
        REMOTE_SCOPE_WORKER_BUILD, VerifiedRemoteSession, handshake_hub_and_sessions_for_test,
    };
    use af_desk_server::server::dispatch_encrypted_remote_http_request;
    use bytes::Bytes;
    use http::{HeaderMap, HeaderValue, Method, header::AUTHORIZATION, header::CONTENT_TYPE};

    async fn send_encrypted(
        state: &Arc<ServerState>,
        session: &VerifiedRemoteSession,
        method: Method,
        target: &str,
        content_type: Option<&str>,
        extra_headers: HeaderMap,
        body: Vec<u8>,
    ) -> (StatusCode, Value) {
        let mut headers = extra_headers;
        if let Some(ct) = content_type {
            headers.insert(CONTENT_TYPE, HeaderValue::from_str(ct).expect("ct"));
        }
        let resp = dispatch_encrypted_remote_http_request(
            Arc::clone(state),
            session.clone(),
            method,
            target.parse().expect("uri"),
            headers,
            Bytes::from(body),
        )
        .await
        .expect("dispatch");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let val = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        (status, val)
    }

    let (root, port, state, task) = spawn_server_with_mode("enc-qa-node", HostMode::Normal).await;
    let db = state.db.as_ref().expect("db");

    let (st, proj_a) = send_json_auth(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "path": root.join("repo-a").display().to_string(), "name": "EncProjA" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid_a = proj_a["project"]["id"].as_str().expect("pid_a").to_string();

    let (st, proj_b) = send_json_auth(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "path": root.join("repo-b").display().to_string(), "name": "EncProjB" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid_b = proj_b["project"]["id"].as_str().expect("pid_b").to_string();

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1_700_000_000_000);
    let (hub, sessions) = handshake_hub_and_sessions_for_test(
        &[
            ("node-enc-a", REMOTE_SCOPE_QA_NODE, vec![pid_a.clone()]),
            ("node-enc-b", REMOTE_SCOPE_QA_NODE, vec![pid_b.clone()]),
            ("node-enc-a-peer", REMOTE_SCOPE_QA_NODE, vec![pid_a.clone()]),
            ("node-enc-empty", REMOTE_SCOPE_QA_NODE, vec![]),
            ("node-enc-unreg", REMOTE_SCOPE_QA_NODE, vec![pid_a.clone()]),
            (
                "mobile-enc-std",
                REMOTE_SCOPE_MOBILE_STANDARD,
                vec![pid_a.clone()],
            ),
            (
                "mobile-enc-ro",
                REMOTE_SCOPE_MOBILE_READONLY,
                vec![pid_a.clone()],
            ),
            (
                "desk-enc-attach",
                REMOTE_SCOPE_DESKTOP_ATTACH,
                vec![pid_a.clone()],
            ),
            (
                "worker-enc-build",
                REMOTE_SCOPE_WORKER_BUILD,
                vec![pid_a.clone()],
            ),
            (
                "node-enc-restore",
                REMOTE_SCOPE_QA_NODE,
                vec![pid_a.clone()],
            ),
        ],
        now_ms,
    );
    let sess_a = sessions[0].1.clone();
    let sess_b = sessions[1].1.clone();
    let sess_a_peer = sessions[2].1.clone();
    let sess_empty = sessions[3].1.clone();
    let sess_unreg = sessions[4].1.clone();
    let sess_mobile_std = sessions[5].1.clone();
    let sess_mobile_ro = sessions[6].1.clone();
    let sess_desk = sessions[7].1.clone();
    let sess_worker = sessions[8].1.clone();
    let sess_restore_narrow = sessions[9].1.clone();

    let (st, disabled_resp) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{disabled_resp}");
    assert_eq!(
        disabled_resp["error"]["code"],
        ENCRYPTED_REMOTE_DISABLED_CODE
    );

    *state.encrypted_remote_hub.lock().expect("hub lock") = hub;

    db.register_qa_node(&json!({
        "nodeId": "node-enc-a",
        "sessionId": "sess-enc-a",
        "label": "EncNodeA",
        "platforms": ["android"],
        "projectIds": [pid_a, pid_b],
    }))
    .expect("reg node-enc-a");
    db.register_qa_node(&json!({
        "nodeId": "node-enc-b",
        "sessionId": "sess-enc-b",
        "label": "EncNodeB",
        "platforms": ["android", "ios"],
        "projectIds": [pid_b],
    }))
    .expect("reg node-enc-b");
    db.register_qa_node(&json!({
        "nodeId": "node-enc-a-peer",
        "sessionId": "sess-enc-a-peer",
        "label": "EncNodeAPeer",
        "platforms": ["android"],
        "projectIds": [pid_a],
    }))
    .expect("reg node-enc-a-peer");
    db.register_qa_node(&json!({
        "nodeId": "node-enc-empty",
        "sessionId": "sess-enc-empty",
        "label": "EncNodeEmpty",
        "platforms": ["android"],
        "projectIds": [pid_a],
    }))
    .expect("reg node-enc-empty");
    db.register_qa_node(&json!({
        "nodeId": "node-enc-restore",
        "sessionId": "sess-enc-restore",
        "label": "EncNodeRestore",
        "platforms": ["android"],
        "projectIds": [pid_a, pid_b],
    }))
    .expect("reg node-enc-restore");

    for other_sess in [&sess_mobile_std, &sess_mobile_ro, &sess_desk, &sess_worker] {
        for (method, path) in [
            (Method::GET, "/api/qa-node/status"),
            (Method::POST, "/api/qa-node/capabilities"),
            (Method::GET, "/api/qa-node/leases"),
            (Method::POST, "/api/qa-node/leases/lease-1/ack"),
            (Method::POST, "/api/qa-node/claim"),
            (Method::POST, "/api/qa-node/register"),
            (Method::POST, "/api/qa-node/jobs/req-enc-a/android/1/report"),
            (
                Method::PUT,
                "/api/qa-node/jobs/req-enc-a/android/1/artifacts/shot.png",
            ),
        ] {
            let (st, resp) = send_encrypted(
                &state,
                other_sess,
                method.clone(),
                path,
                None,
                HeaderMap::new(),
                Vec::new(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{method} {path}: {resp}");
            assert_eq!(resp["error"]["code"], ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE);
        }
    }

    for (method, path) in [
        (Method::POST, "/api/qa-node/status"),
        (Method::GET, "/api/qa-node/capabilities"),
        (Method::POST, "/api/qa-node/leases"),
        (Method::GET, "/api/qa-node/requests"),
        (Method::GET, "/api/qa-node/claim"),
        (Method::GET, "/api/qa-node/jobs/req-enc-a/android/1/report"),
        (Method::PUT, "/api/qa-node/jobs/req-enc-a/android/1/report"),
        (
            Method::POST,
            "/api/qa-node/jobs/req-enc-a/android/1/artifacts/shot.png",
        ),
        (Method::POST, "/api/qa-node/jobs/req-enc-a/linux/1/started"),
        (
            Method::POST,
            "/api/qa-node/jobs/req-enc-a/android/0/started",
        ),
        (
            Method::POST,
            "/api/qa-node/jobs/req-enc-a/android/01/started",
        ),
        (
            Method::POST,
            "/api/qa-node/jobs/req-enc-a/android/+1/started",
        ),
        (Method::GET, "/api/projects"),
        (Method::GET, "/api/qa/requests"),
        (Method::POST, "/api/auth/ws-ticket"),
    ] {
        let (st, resp) = send_encrypted(
            &state,
            &sess_a,
            method.clone(),
            path,
            None,
            HeaderMap::new(),
            Vec::new(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {path}: {resp}");
        assert_eq!(resp["error"]["code"], ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE);
    }

    let mut auth_hdr = HeaderMap::new();
    auth_hdr.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {TEST_TOKEN}")).expect("auth hdr"),
    );
    let (st, hdr_resp) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        auth_hdr,
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{hdr_resp}");
    assert_eq!(
        hdr_resp["error"]["code"],
        ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE
    );

    let (st, unreg_resp) = send_encrypted(
        &state,
        &sess_unreg,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{unreg_resp}");
    assert_eq!(unreg_resp["error"]["code"], "qa_node_unauthorized");

    let (st, reg_narrow_err) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/register",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "projectIds": [pid_b], "platforms": ["android"] })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{reg_narrow_err}");
    assert_eq!(reg_narrow_err["error"]["code"], "project_scope_denied");

    let (st, reg_plat_err) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/register",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "platforms": ["ios"] })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{reg_plat_err}");
    assert_eq!(reg_plat_err["error"]["code"], "qa_node_scope_mismatch");

    let (st, spoof_node) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "nodeId": "node-enc-b" })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{spoof_node}");
    assert_eq!(spoof_node["error"]["code"], "qa_node_identity_mismatch");

    let (st, spoof_sess) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "sessionId": "sess-enc-b" })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{spoof_sess}");
    assert_eq!(spoof_sess["error"]["code"], "qa_node_identity_mismatch");

    let (st, empty_reg_err) = send_encrypted(
        &state,
        &sess_empty,
        Method::POST,
        "/api/qa-node/register",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "projectIds": [pid_a] })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{empty_reg_err}");
    assert_eq!(empty_reg_err["error"]["code"], "project_scope_denied");

    let (st, empty_reg_default_err) = send_encrypted(
        &state,
        &sess_empty,
        Method::POST,
        "/api/qa-node/register",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{empty_reg_default_err}");
    assert_eq!(
        empty_reg_default_err["error"]["code"],
        "qa_node_scope_mismatch"
    );
    let empty_node_binding = db
        .resolve_active_qa_node_by_node_id("node-enc-empty")
        .expect("empty node still registered");
    assert_eq!(empty_node_binding.project_ids, vec![pid_a.clone()]);

    let (st, reg_ok) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/register",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "label": "EncNodeARefreshed", "simulators": [{ "platform": "android", "udidOrAvd": "emu-a" }] })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_ok}");
    assert_eq!(reg_ok["node"]["projectIds"], json!([pid_a, pid_b]));

    let (st, reg_restore_narrow) = send_encrypted(
        &state,
        &sess_restore_narrow,
        Method::POST,
        "/api/qa-node/register",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_restore_narrow}");
    assert_eq!(
        reg_restore_narrow["node"]["projectIds"],
        json!([pid_a, pid_b])
    );
    let restored_binding = db
        .resolve_active_qa_node_by_node_id("node-enc-restore")
        .expect("restore node");
    assert_eq!(
        restored_binding.project_ids,
        vec![pid_a.clone(), pid_b.clone()]
    );

    let (st, hb_ok) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{hb_ok}");
    assert_eq!(hb_ok["nodeId"], "node-enc-a");

    for (req_id, pid, plats) in [
        ("req-enc-b", &pid_b, json!(["android"])),
        ("req-enc-a-ios", &pid_a, json!(["ios"])),
        ("req-enc-a-1", &pid_a, json!(["android"])),
        ("req-enc-a-2", &pid_a, json!(["android"])),
    ] {
        let (st, created) = send_json_auth(
            port,
            "POST",
            "/api/qa/requests",
            Some(TEST_TOKEN),
            Some(&json!({
                "requestId": req_id,
                "projectId": pid,
                "afRun": format!("run-{req_id}"),
                "commitSha": "abc1234",
                "suiteId": "smoke",
                "requiredPlatforms": plats
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{req_id}: {created}");
        let (st, _) = send_json_auth(
            port,
            "POST",
            &format!("/api/qa/requests/{req_id}/approve"),
            Some(TEST_TOKEN),
            Some(&json!({ "approvedBy": "owner" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }

    let (st, empty_claim) = send_encrypted(
        &state,
        &sess_empty,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{empty_claim}");
    assert!(empty_claim["job"].is_null());

    let (st, claim_b) = send_encrypted(
        &state,
        &sess_b,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "platforms": ["android"], "leaseTtlMs": 30_000 })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{claim_b}");
    assert_eq!(claim_b["job"]["requestId"], "req-enc-b");
    let lease_b = claim_b["job"]["leaseId"]
        .as_str()
        .expect("lease_b")
        .to_string();

    let (st, claim_a) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseTtlMs": 30_000 })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{claim_a}");
    assert_eq!(claim_a["job"]["requestId"], "req-enc-a-1");
    assert_eq!(claim_a["job"]["nodeId"], "node-enc-a");
    let lease_a = claim_a["job"]["leaseId"]
        .as_str()
        .expect("lease_a")
        .to_string();

    let (st, cross_proj_start) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/jobs/req-enc-b/android/1/started",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseId": lease_b })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_proj_start}");
    assert_eq!(cross_proj_start["error"]["code"], "qa_node_scope_mismatch");

    let (st, cross_proj_flat) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/started",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseId": lease_b })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_proj_flat}");
    assert_eq!(cross_proj_flat["error"]["code"], "qa_node_scope_mismatch");

    let (st, cross_proj_art) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-b/android/1/artifacts/hijack.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_proj_art}");
    assert_eq!(cross_proj_art["error"]["code"], "qa_node_scope_mismatch");

    let (st, cross_node_start) = send_encrypted(
        &state,
        &sess_a_peer,
        Method::POST,
        "/api/qa-node/jobs/req-enc-a-1/android/1/started",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseId": lease_a })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_node_start}");
    assert_eq!(cross_node_start["error"]["code"], "lease_owner_mismatch");

    let (st, cross_node_art) = send_encrypted(
        &state,
        &sess_a_peer,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-1/android/1/artifacts/hijack.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_node_art}");
    assert_eq!(cross_node_art["error"]["code"], "lease_owner_mismatch");

    let (st, cross_plat_art) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-ios/ios/1/artifacts/hijack.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_plat_art}");
    assert_eq!(cross_plat_art["error"]["code"], "qa_node_scope_mismatch");

    let (st, started_a) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/jobs/req-enc-a-1/android/1/started",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(
            &json!({ "leaseId": lease_a, "deviceId": "emu-a", "leaseTtlMs": 30_000 }),
        )
        .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{started_a}");
    assert_eq!(started_a["state"], "running");

    let (st, hb_job_a) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/jobs/req-enc-a-1/android/1/heartbeat",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseId": lease_a, "leaseTtlMs": 30_000 })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{hb_job_a}");

    let (st, empty_lid_art) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-1/android/1/artifacts/bad-lid.png?leaseId=",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{empty_lid_art}");
    assert_eq!(empty_lid_art["error"]["code"], "lease_owner_mismatch");

    let (st, wrong_lid_art) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-1/android/1/artifacts/bad-lid.png?leaseId=wrong-lease-id",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{wrong_lid_art}");
    assert_eq!(wrong_lid_art["error"]["code"], "lease_owner_mismatch");

    let (st, put_art_a) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        &format!("/api/qa-node/jobs/req-enc-a-1/android/1/artifacts/shot-1.png?leaseId={lease_a}"),
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{put_art_a}");

    let (st, put_sum_a) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-1/android/1/artifacts/summary.json",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "ok": true })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{put_sum_a}");

    let (st, report_a) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/jobs/req-enc-a-1/android/1/report",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({
            "leaseId": lease_a,
            "deviceId": "emu-a",
            "devices": [{ "id": "emu-a", "platform": "android" }],
            "verdict": "BLOCKED",
            "reasonCode": "interrupted"
        }))
        .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{report_a}");

    let (st, claim_a2) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseTtlMs": 30_000 })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{claim_a2}");
    assert_eq!(claim_a2["job"]["requestId"], "req-enc-a-2");
    let lease_a2 = claim_a2["job"]["leaseId"]
        .as_str()
        .expect("lease_a2")
        .to_string();

    let (st, rel_a2) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/jobs/req-enc-a-2/android/1/release",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseId": lease_a2 })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rel_a2}");

    let (st, claim_peer) = send_encrypted(
        &state,
        &sess_a_peer,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseTtlMs": 30_000 })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{claim_peer}");
    assert_eq!(claim_peer["job"]["requestId"], "req-enc-a-2");
    let lease_peer = claim_peer["job"]["leaseId"]
        .as_str()
        .expect("lease_peer")
        .to_string();

    let (st, stale_owner_art) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-2/android/1/artifacts/stale.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_B.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{stale_owner_art}");
    assert_eq!(stale_owner_art["error"]["code"], "lease_owner_mismatch");

    let data_dir = state.data_dir.as_ref().expect("data_dir").clone();
    let expired_mono = af_desk_db::qa_nodes_leases::now_mono_ms().saturating_sub(1);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_attempts SET lease_expires_mono_ms = ?1 WHERE request_id = 'req-enc-a-2' AND platform = 'android' AND attempt = 1",
            [expired_mono],
        )?;
        Ok(())
    })
    .expect("force expiry");
    let (st, expired_art) = send_encrypted(
        &state,
        &sess_a_peer,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-2/android/1/artifacts/late-expired.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_B.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{expired_art}");
    assert_eq!(expired_art["error"]["code"], "stale_lease");
    assert!(
        !data_dir
            .join("qa-artifacts/req-enc-a-2/android/1/late-expired.png")
            .exists()
    );

    let future_mono = af_desk_db::qa_nodes_leases::now_mono_ms().saturating_add(30_000);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_attempts SET lease_expires_mono_ms = ?1, stop_requested_at = '2026-12-29T00:00:00Z' WHERE request_id = 'req-enc-a-2' AND platform = 'android' AND attempt = 1",
            [future_mono],
        )?;
        Ok(())
    })
    .expect("force stop_requested_at");
    let (st, cancelled_art) = send_encrypted(
        &state,
        &sess_a_peer,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-2/android/1/artifacts/late-cancel.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_B.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{cancelled_art}");
    assert_eq!(cancelled_art["error"]["code"], "stale_lease");
    assert!(
        !data_dir
            .join("qa-artifacts/req-enc-a-2/android/1/late-cancel.png")
            .exists()
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_attempts SET stop_requested_at = NULL WHERE request_id = 'req-enc-a-2' AND platform = 'android' AND attempt = 1",
            [],
        )?;
        conn.execute(
            "UPDATE qa_requests SET discarded_at = '2026-12-29T00:00:00Z' WHERE request_id = 'req-enc-a-2'",
            [],
        )?;
        Ok(())
    })
    .expect("force discarded");
    let (st, discarded_art) = send_encrypted(
        &state,
        &sess_a_peer,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-2/android/1/artifacts/late-discarded.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_B.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{discarded_art}");
    assert_eq!(discarded_art["error"]["code"], "qa_request_not_active");
    assert!(
        !data_dir
            .join("qa-artifacts/req-enc-a-2/android/1/late-discarded.png")
            .exists()
    );

    let atomic_expired = db.record_qa_artifact_if_authorized(
        af_desk_db::write::QaArtifactInput {
            request_id: "req-enc-a-2",
            platform: "android",
            attempt: 1,
            artifact_id: "atomic-late.png",
            rel_path: "req-enc-a-2/android/1/atomic-late.png",
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            bytes: 1,
        },
        &af_desk_db::qa_nodes_leases::QaNodeAttemptAccess {
            request_id: "req-enc-a-2",
            platform: "android",
            attempt: 1,
            node_id: "node-enc-a-peer",
            session_id: "sess-enc-a-peer",
            allowed_project_ids: &[pid_a.clone()],
            allowed_platforms: &["android".to_string()],
            require_current_lease_owner: true,
            expected_lease_id: Some(&lease_peer),
        },
    );
    assert!(matches!(
        atomic_expired,
        Err(af_desk_db::DbError::Conflict {
            code: "qa_request_not_active",
            ..
        })
    ));
    assert!(
        db.get_qa_artifact_meta("req-enc-a-2", "android", 1, "atomic-late.png")
            .expect("meta")
            .is_none()
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_requests SET discarded_at = NULL WHERE request_id = 'req-enc-a-2'",
            [],
        )?;
        Ok(())
    })
    .expect("restore req-enc-a-2");

    let (st, cancel_ack_peer) = send_encrypted(
        &state,
        &sess_a_peer,
        Method::POST,
        "/api/qa-node/jobs/req-enc-a-2/android/1/cancel-ack",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseId": lease_peer })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancel_ack_peer}");

    let (st, _) = send_json_auth(
        port,
        "POST",
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-enc-b-restore",
            "projectId": pid_b,
            "afRun": "run-enc-b-restore",
            "commitSha": "abc1234",
            "suiteId": "smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = send_json_auth(
        port,
        "POST",
        "/api/qa/requests/req-enc-b-restore/approve",
        Some(TEST_TOKEN),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, restore_narrow_claim) = send_encrypted(
        &state,
        &sess_restore_narrow,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{restore_narrow_claim}");
    assert!(restore_narrow_claim["job"].is_null());
    let (restore_hub, restore_sessions) = handshake_hub_and_sessions_for_test(
        &[
            ("node-enc-a", REMOTE_SCOPE_QA_NODE, vec![pid_a.clone()]),
            ("node-enc-b", REMOTE_SCOPE_QA_NODE, vec![pid_b.clone()]),
            (
                "node-enc-restore",
                REMOTE_SCOPE_QA_NODE,
                vec![pid_a.clone(), pid_b.clone()],
            ),
        ],
        now_ms,
    );
    let sess_a = restore_sessions[0].1.clone();
    let sess_b = restore_sessions[1].1.clone();
    let sess_restore_full = restore_sessions[2].1.clone();
    *state.encrypted_remote_hub.lock().expect("hub lock") = restore_hub;

    let (st, restore_full_claim) = send_encrypted(
        &state,
        &sess_restore_full,
        Method::POST,
        "/api/qa-node/claim",
        Some("application/json"),
        HeaderMap::new(),
        serde_json::to_vec(&json!({ "leaseTtlMs": 30_000 })).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{restore_full_claim}");
    assert_eq!(restore_full_claim["job"]["requestId"], "req-enc-b-restore");

    db.revoke_qa_node_by_session_id("sess-enc-a")
        .expect("revoke qa node a");
    let (st, revoked_node_resp) = send_encrypted(
        &state,
        &sess_a,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{revoked_node_resp}");
    assert_eq!(revoked_node_resp["error"]["code"], "qa_node_revoked");

    {
        let mut hub_guard = state.encrypted_remote_hub.lock().expect("hub lock");
        hub_guard
            .revoke_device("node-enc-b", now_ms + 10)
            .expect("revoke hub device");
    }
    let repair_target = data_dir.join("qa-artifacts/req-enc-a-1/android/1/shot-1.png");
    let _ = fs::remove_file(&repair_target);
    let (st, revoked_repair_resp) = send_encrypted(
        &state,
        &sess_a,
        Method::PUT,
        "/api/qa-node/jobs/req-enc-a-1/android/1/artifacts/shot-1.png",
        Some("image/png"),
        HeaderMap::new(),
        VALID_PNG_A.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{revoked_repair_resp}");
    assert!(!repair_target.exists());

    let (st, revoked_dev_resp) = send_encrypted(
        &state,
        &sess_b,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some("application/json"),
        HeaderMap::new(),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{revoked_dev_resp}");
    assert!(
        matches!(
            revoked_dev_resp["error"]["code"].as_str(),
            Some("device_revoked" | "session_closed")
        ),
        "{revoked_dev_resp}"
    );

    task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_relay_two_nodes_reconnect_and_replay_into_original_room() {
    use af_desk_server::{
        encrypted_remote_ingress::{
            HostRelaySigningKey, IdentityKeypair, RemoteNoiseStaticKeypair,
        },
        remote_relay_egress::{
            RELAY_HOST_WS_PATH, RemoteRelayAuthMode, RemoteRelayEgressConfig, SEOUL_REGION,
        },
    };
    use af_protocol::{ApprovedDeviceRecord, KeyProtectionLevel, RedactedArray};
    use af_qa_node::{
        client::{ClaimJobRequest, ClientError, RegisterNodeRequest, ReportAttemptRequest},
        config::NodeConfig,
        executor::AppQaCliExecutor,
        hybrid_runtime::{HybridTrustStore, save_trust_store},
        journal::{JobJournal, JournalEntry, JournalState},
        probe::SystemDeviceProbe,
        relay::load_relay,
        remote_transport::{QaSigningKey, verify_hybrid_trust_store_for_qa_node},
        runner::{QaNodeRunner, RunOptions},
        transport::QaNodeTransport,
    };
    use af_remote_relay::{
        ClientTicket, RelayConfig, RelayServer, SecretBytes, client_ticket_message,
    };
    use std::{os::unix::fs::OpenOptionsExt, time::Duration};
    const HOST: &str = "qa-host";
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }
    fn issue(dir: &std::path::Path, id: &str, seq: u64, expiry: u64) {
        let jti = format!("ticket-{id}-{seq}");
        let msg = client_ticket_message(HOST, id, &jti, expiry);
        let mac = hex(&HostRelaySigningKey::hmac(vec![17; 32])
            .unwrap()
            .sign_host_proof(&msg)
            .unwrap());
        let f = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(dir.join("qa-relay-ticket.json"))
            .unwrap();
        serde_json::to_writer(
            f,
            &ClientTicket {
                host_id: HOST.into(),
                session_slot: id.into(),
                jti,
                expires_at_unix_secs: expiry,
                mac,
            },
        )
        .unwrap();
    }
    async fn post(port: u16, path: &str, body: Value) -> Value {
        let (status, value) =
            send_json_auth(port, "POST", path, Some(TEST_TOKEN), Some(&body)).await;
        assert!(status.is_success(), "{path} {status} {value}");
        value
    }
    let (root, port, state, task) = spawn_server_with_mode("relay-room", HostMode::Normal).await;
    let db = state.db.as_ref().unwrap();
    assert!(!state.encrypted_remote_hub.lock().unwrap().is_enabled());
    let signing = HostRelaySigningKey::ed25519_seed([42; 32]);
    let mut cfg = RelayConfig::with_ed25519_allowlist(
        "127.0.0.1:0".parse().unwrap(),
        [(HOST.to_owned(), signing.ed25519_public_key_bytes().unwrap())].into(),
    );
    cfg.client_ticket_secret = Some(SecretBytes::new(vec![17; 32]));
    let relay = RelayServer::start(cfg).await.unwrap();
    let addr = relay.local_addr();
    let host_noise = Arc::new(RemoteNoiseStaticKeypair::generate().unwrap());
    let host_key = IdentityKeypair::generate().unwrap();
    let owner = IdentityKeypair::generate().unwrap();
    state.remote_relay_egress.configure_for_test(
        RemoteRelayEgressConfig {
            enabled: true,
            url: format!("ws://{addr}{RELAY_HOST_WS_PATH}"),
            allowed_hosts: [addr.to_string()].into(),
            host_id: HOST.into(),
            auth_mode: RemoteRelayAuthMode::Ed25519,
            key_file: root.join("host"),
            noise_key_file: root.join("noise"),
            host_key_epoch: 1,
            kr_only: true,
            region: Some(SEOUL_REGION.into()),
            reconnect_initial: Duration::from_millis(50),
            reconnect_max: Duration::from_millis(150),
            max_routes: 8,
        },
        signing,
        host_noise.clone(),
    );
    state.remote_relay_egress.start(&state);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !state.remote_relay_egress.status().connected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    for id in ["bot-a", "bot-b"] {
        post(
            port,
            "/api/bots",
            json!({"botId":id,"slug":id,"displayName":id}),
        )
        .await;
    }
    post(
        port,
        "/api/rooms",
        json!({
            "roomId":"original","name":"original","mode":"pipeline","members":["bot-a","bot-b"]
        }),
    )
    .await;
    let mut workers = Vec::new();
    for id in ["node-a", "node-b", "unapproved", "expired"] {
        let dir = root.join(id);
        let project = post(
            port,
            "/api/projects",
            json!({"name":id,"path":root.join(format!("repo-{id}"))}),
        )
        .await["project"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let key = IdentityKeypair::generate().unwrap();
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).unwrap();
        let noise = RemoteNoiseStaticKeypair::from_private(secret).unwrap();
        let store: HybridTrustStore = serde_json::from_value(json!({
            "localNodeId":id,"expectedNodeRole":"mac_qa_node","expectedProjectId":project,"currentEstopEpoch":1,
            "ownerDevice":{"ownerDeviceId":"owner","ownerKeyEpoch":1,"publicKeyHex":hex(owner.public_key().as_bytes())},
            "coordinatorHost":{"coordinatorHostId":HOST,"hostKeyEpoch":1,"publicKeyHex":hex(host_key.public_key().as_bytes())},
            "approvedNodes":[{"nodeId":id,"role":"mac_qa_node","hostKeyEpoch":1,
                "publicKeyHex":hex(key.public_key().as_bytes()),"approved":true,"allowedPermissionScopes":["qa:node"]}],
            "authSession":{"authSessionId":id,"nodeId":id,"active":true}
        })).unwrap();
        save_trust_store(&dir, &store).unwrap();
        let verified =
            verify_hybrid_trust_store_for_qa_node(&store, id, HOST, std::slice::from_ref(&project))
                .unwrap();
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(dir.join("qa-relay.json"))
            .unwrap();
        serde_json::to_writer(file,&json!({
            "relayAddr":addr,"hostId":HOST,"hostKeyEpoch":1,"hostNoisePublic":host_noise.public_key(),
            "deviceId":id,"deviceKeyEpoch":1,"permissionEpoch":1,
            "noisePrivate":secret
        })).unwrap();
        issue(&dir, id, 1, now() / 1000 + 30);
        let record = ApprovedDeviceRecord {
            device_id: id.into(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*key.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: "qa:node".into(),
            can_approve_enrollments: false,
            project_scope_restricted: true,
            allowed_project_ids: vec![project.clone()],
            approved_by: "qr:test".into(),
            approved_at_ms: now() - 1000,
            expires_at_ms: (id == "expired").then(|| now() - 1),
            revoked_at_ms: None,
        };
        let (channel, mut identity) = load_relay(&dir, store, &verified).unwrap();
        assert!(
            matches!(&identity.signing_key,QaSigningKey::SecureEnclave{node_id,public_key} if node_id==id && public_key.ct_eq(&key.public_key()))
        );
        identity.signing_key = QaSigningKey::InMemory(key);
        let transport = Arc::new(channel.into_transport(identity));
        let claim = ClaimJobRequest {
            node_id: id.into(),
            platforms: vec!["android".into()],
            project_ids: vec![project.clone()],
            lease_ttl_ms: 60000,
        };
        if id == "unapproved" {
            assert!(transport.claim(&claim).await.is_err());
            continue;
        }
        state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .seed_approved_device(record)
            .unwrap();
        if id == "expired" {
            assert!(transport.claim(&claim).await.is_err());
            assert!(
                state
                    .encrypted_remote_hub
                    .lock()
                    .unwrap()
                    .active_generation(id)
                    .is_none()
            );
            continue;
        }
        db.register_qa_node(&json!({"nodeId":id,"sessionId":id,"label":id,"platforms":["android"],"projectIds":[project]})).unwrap();
        let device = format!("emu-{id}");
        let reg: RegisterNodeRequest = serde_json::from_value(json!({
            "nodeId":id,"label":id,"platforms":["android"],"projectIds":[project],
            "simulators":[{"platform":"android","udidOrAvd":device,"name":device,"state":"device"}]
        }))
        .unwrap();
        transport.register(&reg).await.unwrap();
        let rid = format!("req-{id}");
        post(port,"/api/qa/requests",json!({"requestId":rid,"projectId":project,"afRun":format!("run-{id}"),"roomId":"original","commitSha":"abc1234","suiteId":"smoke","requiredPlatforms":["android"]})).await;
        post(
            port,
            &format!("/api/qa/requests/{rid}/approve"),
            json!({"approvedBy":"owner"}),
        )
        .await;
        let job = transport.claim(&claim).await.unwrap().unwrap();
        assert_eq!(job.request_id, rid);
        transport.started(&job, id, &device, 60000).await.unwrap();
        workers.push((dir, transport, claim, job, device));
    }
    for (dir, transport, claim, job, device) in workers {
        let id = &claim.node_id;
        let rid = &job.request_id;
        let lid = &job.lease_id;
        assert!(
            transport
                .heartbeat(rid, "android", 1, lid, id, 60000)
                .await
                .unwrap()
                .confirms_running_lease()
        );
        let mut report:ReportAttemptRequest=serde_json::from_value(json!({
            "nodeId":id,"leaseId":lid,"deviceId":device,"devices":[{"id":device,"platform":"android"}],
            "verdict":"BLOCKED","reasonCode":"interrupted"
        })).unwrap();
        let digest = af_redact::sha256_hex(&serde_json::to_vec(&report).unwrap());
        report.result_sha256 = Some(digest.clone());
        let options = RunOptions::from_config_path(&dir.join("config.json"));
        let journal = JobJournal::for_coordinator(&options.journal_dir, HOST).unwrap();
        let entry = JournalEntry::new_reserved(
            rid.clone(),
            "android".into(),
            1,
            "qa-run".into(),
            lid.clone(),
        );
        journal.reserve_exclusive(&entry).unwrap();
        journal
            .update_atomic(&entry.with_reporting(lid.clone(), report.clone(), digest))
            .unwrap();
        transport.report(rid, "android", 1, &report).await.unwrap();
        let generation = transport.active_connection_generation().await.unwrap();
        let mut revoked = af_qa_node::hybrid_runtime::load_trust_store(&dir).unwrap();
        let approved = revoked.clone();
        revoked.revoke_auth_session();
        save_trust_store(&dir, &revoked).unwrap();
        assert!(
            matches!(transport.claim(&claim).await,Err(ClientError::Forbidden{ref code,..}) if code=="qa_remote_not_approved")
        );
        save_trust_store(&dir, &approved).unwrap();
        issue(&dir, id, 2, now() / 1000 - 1);
        assert!(
            matches!(transport.claim(&claim).await,Err(ClientError::Forbidden{ref code,..}) if code=="qa_remote_not_approved")
        );
        issue(&dir, id, 3, now() / 1000 + 30);
        let runner = QaNodeRunner::with_coordinator_transport(
            NodeConfig {
                url: String::new(),
                node_id: id.clone(),
                session_id: id.clone(),
                bearer_token: String::new(),
                device_name: id.clone(),
                platforms: claim.platforms.clone(),
                project_ids: claim.project_ids.clone(),
                paired_at: String::new(),
            },
            HOST,
            transport.clone(),
            Arc::new(SystemDeviceProbe::default()),
            Arc::new(AppQaCliExecutor::new("app-qa")),
            options,
        )
        .unwrap();
        assert_eq!(runner.recover_stale_journals().await.unwrap(), 1);
        assert!(
            matches!(&journal.list_entries().unwrap()[0].state,JournalState::Completed{outcome,..} if outcome=="reported")
        );
        assert!(transport.active_connection_generation().await.unwrap() > generation);
        assert_eq!(runner.recover_stale_journals().await.unwrap(), 0);
        let events = db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type='qa.result' AND json_extract(payload,'$.requestId')=?1",
                [rid],|r|r.get::<_,i64>(0)
            )?)
        }).unwrap();
        assert_eq!(events, 1);
        state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .revoke_device(id, now())
            .unwrap();
        assert!(transport.claim(&claim).await.is_err());
    }
    let (status, room) =
        send_json_auth(port, "GET", "/api/rooms/original", Some(TEST_TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    let requests = room["qaRequests"].as_array().unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!(request["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(request["attempts"][0]["verdict"], "BLOCKED");
    }
    state.remote_relay_egress.shutdown().await;
    relay.shutdown().await;
    task.abort();
    let _ = task.await;
    state.release_lock();
    fs::remove_dir_all(root).unwrap();
}
