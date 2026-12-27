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
        "/api/projects/proj-1/self-improvement/arch-proposals",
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
