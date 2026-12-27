#![forbid(unsafe_code)]

#[path = "../support/qa_evidence.rs"]
mod qa_evidence;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::Connection;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{spawn_server, spawn_server_without_af_projector};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, HOST, ORIGIN, SET_COOKIE};
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "qa-pr8q-e2e-test-token-0123456789abcdef0123456789abcdef012345";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-pr8q-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    test_config_with_attach(data_dir, lock_dir, None)
}

fn test_config_with_attach(data_dir: &Path, lock_dir: &Path, attach_port: Option<u16>) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.15-pr8q-e2e".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-pr8q-e2e".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    }
}

async fn http_req_with_headers(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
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
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = Request::builder().method(method).uri(path);
    let has_host = headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"));
    if !has_host {
        builder = builder.header(HOST, format!("127.0.0.1:{port}"));
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if !bytes.is_empty() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let resp_headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, resp_headers, parsed)
}

async fn http_req_with_token(
    port: u16,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if !bytes.is_empty() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(bytes)))
        .expect("build request");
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

async fn pair_mobile_session(port: u16, scope: &str, device_name: &str) -> (String, String) {
    let (st, pair_res) = http_req_with_token(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(json!({
            "scope": scope,
            "allowLoopback": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "issue pair code: {pair_res}");
    let code = pair_res["code"].as_str().expect("pair code").to_string();

    let (st, exchange_res) = http_req_with_token(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": code,
            "deviceName": device_name,
            "scope": scope
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange: {exchange_res}");
    let session_id = exchange_res["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let token = exchange_res["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string();
    (session_id, token)
}

fn seed_projection_db(data_dir: &Path, af_proj_id: &str, repo_path: &Path, pr_sha: &str) {
    let db_path = data_dir.join("projection.db");
    let conn = Connection::open(&db_path).expect("open projection.db");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT);
         CREATE TABLE IF NOT EXISTS runs (origin TEXT, project TEXT NOT NULL, run TEXT NOT NULL, card_state TEXT NOT NULL, desired TEXT NOT NULL, row_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS cards (project TEXT NOT NULL, key TEXT NOT NULL, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT);
         CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
    )
    .expect("create projection schema");
    conn.execute(
        "INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?1, ?2, NULL)",
        [af_proj_id, &repo_path.display().to_string()],
    )
    .expect("insert project");
    let board_json = json!({
        "prs": [
            {
                "run": "run-with-pr",
                "sha": pr_sha,
                "url": "https://github.com/example/repo/pull/42",
                "merged": false
            }
        ]
    })
    .to_string();
    conn.execute(
        "INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)",
        [&format!("project_board:{af_proj_id}"), &board_json],
    )
    .expect("insert project_board meta");
    conn.execute(
        "INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES ('local', ?1, 'run-with-pr', 'RUNNING', 'run', '{}')",
        [af_proj_id],
    )
    .expect("insert run-with-pr");
    conn.execute(
        "INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES ('local', ?1, 'run-without-pr', 'RUNNING', 'run', '{}')",
        [af_proj_id],
    )
    .expect("insert run-without-pr");
}

#[tokio::test]
async fn qa_report_requires_lease_and_binding_evidence_and_first_wins() {
    let root = unique_temp_dir("report-lease-evidence");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let handle = spawn_server_without_af_projector(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st, proj) = http_req_with_token(
        port,
        Method::POST,
        "/api/projects",
        Some(TEST_TOKEN),
        Some(json!({ "name": "QaLeaseRepo", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let commit_sha = "1234567890abcdef1234567890abcdef12345678";
    let (st, created) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-e2e-lease-1",
            "projectId": pid,
            "afRun": "run-e2e-1",
            "cardKey": "card:e2e-1",
            "commitSha": commit_sha,
            "suiteId": "smoke",
            "suiteVersion": "1",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st, approved) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests/req-e2e-lease-1/approve",
        Some(TEST_TOKEN),
        Some(json!({ "approvedBy": "spoofed-human" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(approved["approvedBy"], "local-human");
    assert_eq!(approved["approvedByKind"], "desktop_owner");

    for verdict in ["pass", "fail", "blocked", "unknown"] {
        let (st, rej) = http_req_with_token(
            port,
            Method::POST,
            "/api/qa-node/jobs/req-e2e-lease-1/android/1/report",
            Some(TEST_TOKEN),
            Some(json!({ "verdict": verdict })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "unleased report ({verdict}) must fail 409: {rej}"
        );
        assert_eq!(rej["error"]["code"], "lease_required");
    }

    let (st, after_unleased) = http_req_with_token(
        port,
        Method::GET,
        "/api/qa/requests/req-e2e-lease-1",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after_unleased["attempts"][0]["state"], "queued");
    assert!(after_unleased["attempts"][0]["verdict"].is_null());

    let (st, _) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/register",
        Some(TEST_TOKEN),
        Some(json!({
            "nodeId": "node-e2e-1",
            "sessionId": "sess-e2e-1",
            "platforms": ["android"],
            "projectIds": [pid],
            "simulators": [{ "platform": "android", "udidOrAvd": "registered-device" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, claimed_1) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/claim",
        Some(TEST_TOKEN),
        Some(json!({ "nodeId": "node-e2e-1", "platforms": ["android"], "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let lease_1 = claimed_1["job"]["leaseId"]
        .as_str()
        .expect("lease_1")
        .to_string();

    let (st, leased_not_started) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/1/report",
        Some(TEST_TOKEN),
        Some(json!({ "leaseId": lease_1, "nodeId": "node-e2e-1", "verdict": "PASS" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{leased_not_started}");
    assert_eq!(leased_not_started["error"]["code"], "invalid_attempt_state");

    let (st, _) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/1/started",
        Some(TEST_TOKEN),
        Some(json!({ "leaseId": lease_1, "nodeId": "node-e2e-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, no_ev_pass) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/1/report",
        Some(TEST_TOKEN),
        Some(json!({ "leaseId": lease_1, "nodeId": "node-e2e-1", "verdict": "PASS" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{no_ev_pass}");
    assert_eq!(no_ev_pass["verdict"], "BLOCKED");
    assert_eq!(no_ev_pass["reasonCode"], "binding_mismatch");
    assert_eq!(no_ev_pass["bindingChain"]["matched"], false);

    let (st, rerun_2) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests/req-e2e-lease-1/jobs/android/rerun",
        Some(TEST_TOKEN),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(rerun_2["attempt"], 2);

    let (st, claimed_2) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/claim",
        Some(TEST_TOKEN),
        Some(json!({ "nodeId": "node-e2e-1", "platforms": ["android"], "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let lease_2 = claimed_2["job"]["leaseId"]
        .as_str()
        .expect("lease_2")
        .to_string();
    let (st, _) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/2/started",
        Some(TEST_TOKEN),
        Some(json!({ "leaseId": lease_2, "nodeId": "node-e2e-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let artifact_sha = "b".repeat(64);
    let (st, missing_run_id) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/2/report",
        Some(TEST_TOKEN),
        Some(json!({
            "leaseId": lease_2,
            "nodeId": "node-e2e-1",
            "verdict": "PASS",
            "builtCommitSha": commit_sha,
            "checkoutSha": commit_sha,
            "artifactSha256": artifact_sha,
            "installedSha256": artifact_sha,
            "requiredTestIds": ["smoke.boot"],
            "tests": [{ "id": "smoke.boot", "status": "PASS" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{missing_run_id}");
    assert_eq!(missing_run_id["verdict"], "BLOCKED");
    assert_eq!(missing_run_id["reasonCode"], "binding_mismatch");
    assert_eq!(missing_run_id["bindingChain"]["matched"], false);

    let (st, rerun_3) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests/req-e2e-lease-1/jobs/android/rerun",
        Some(TEST_TOKEN),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(rerun_3["attempt"], 3);

    let (st, claimed_3) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/claim",
        Some(TEST_TOKEN),
        Some(json!({ "nodeId": "node-e2e-1", "platforms": ["android"], "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let lease_3 = claimed_3["job"]["leaseId"]
        .as_str()
        .expect("lease_3")
        .to_string();
    let (st, _) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/3/started",
        Some(TEST_TOKEN),
        Some(
            json!({ "leaseId": lease_3, "nodeId": "node-e2e-1", "deviceId": "registered-device" }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, foreign_device_rejected) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/3/report",
        Some(TEST_TOKEN),
        Some(json!({
            "leaseId": lease_3,
            "nodeId": "node-e2e-1",
            "afRun": "run-e2e-1",
            "verdict": "PASS",
            "deviceId": "foreign-device",
            "builtCommitSha": commit_sha,
            "checkoutSha": commit_sha,
            "artifactSha256": artifact_sha,
            "installedSha256": artifact_sha,
            "appQaRunId": "dq-req-e2e-lease-1-android-3",
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "foreign-device" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{foreign_device_rejected}");
    assert_eq!(
        foreign_device_rejected["error"]["code"],
        "report_target_mismatch"
    );

    let (st, null_platform_mixed_rejected) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/3/report",
        Some(TEST_TOKEN),
        Some(json!({
            "leaseId": lease_3,
            "nodeId": "node-e2e-1",
            "afRun": "run-e2e-1",
            "verdict": "PASS",
            "deviceId": "registered-device",
            "devices": [
                { "id": "registered-device", "platform": "android" },
                { "id": "foreign-device", "platform": null }
            ],
            "builtCommitSha": commit_sha,
            "checkoutSha": commit_sha,
            "artifactSha256": artifact_sha,
            "installedSha256": artifact_sha,
            "appQaRunId": "dq-req-e2e-lease-1-android-3",
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "registered-device" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{null_platform_mixed_rejected}");
    assert_eq!(
        null_platform_mixed_rejected["error"]["code"],
        "report_target_mismatch"
    );

    qa_evidence::upload_qa_evidence(port, TEST_TOKEN, "req-e2e-lease-1", "android", 3).await;
    let report = json!({
        "leaseId": lease_3,
        "nodeId": "node-e2e-1",
        "afRun": "run-e2e-1",
        "verdict": "PASS",
        "deviceId": "registered-device",
        "devices": [{ "id": "registered-device", "platform": "android" }],
        "builtCommitSha": commit_sha,
        "checkoutSha": commit_sha,
        "artifactSha256": artifact_sha,
        "installedSha256": artifact_sha,
        "appQaRunId": "dq-req-e2e-lease-1-android-3",
        "requiredTestIds": ["smoke.launch"],
        "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "registered-device" }]
    });
    let report_path = "/api/qa-node/jobs/req-e2e-lease-1/android/3/report";
    for (field, value, status, code) in [
        (
            "nodeId",
            "node-e2e-2",
            StatusCode::FORBIDDEN,
            "lease_owner_mismatch",
        ),
        (
            "afRun",
            "run-e2e-2",
            StatusCode::CONFLICT,
            "report_target_mismatch",
        ),
    ] {
        let mut other = report.clone();
        other[field] = json!(value);
        let (st, rejected) = http_req_with_token(
            port,
            Method::POST,
            report_path,
            Some(TEST_TOKEN),
            Some(other),
        )
        .await;
        assert_eq!(st, status, "{field}: {rejected}");
        assert_eq!(rejected["error"]["code"], code, "{field}");
    }
    let (st, valid_pass) = http_req_with_token(
        port,
        Method::POST,
        report_path,
        Some(TEST_TOKEN),
        Some(report),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{valid_pass}");
    assert_eq!(valid_pass["state"], "reported");
    assert_eq!(valid_pass["verdict"], "PASS");
    assert_eq!(valid_pass["bindingChain"]["matched"], true);
    assert_eq!(valid_pass["isAfRunDone"], json!(false));

    let (st, overwrite_conflict) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa-node/jobs/req-e2e-lease-1/android/3/report",
        Some(TEST_TOKEN),
        Some(json!({
            "leaseId": lease_3,
            "nodeId": "node-e2e-1",
            "afRun": "run-e2e-1",
            "verdict": "FAIL",
            "deviceId": "registered-device",
            "builtCommitSha": commit_sha,
            "checkoutSha": commit_sha,
            "artifactSha256": artifact_sha,
            "installedSha256": artifact_sha,
            "appQaRunId": "dq-req-e2e-lease-1-android-3",
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "FAIL", "deviceId": "registered-device" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{overwrite_conflict}");
    assert_eq!(overwrite_conflict["error"]["code"], "result_conflict");

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_approver_is_derived_from_authenticated_session_and_idempotent_cas() {
    let root = unique_temp_dir("session-approver");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let handle = spawn_server(test_config_with_attach(&data_dir, &lock_dir, Some(0)), None)
        .await
        .expect("spawn server");
    let port = handle.port();
    let attach_port = handle.ssh_attach_port().expect("ssh_attach_port active");

    let (st, proj) = http_req_with_token(
        port,
        Method::POST,
        "/api/projects",
        Some(TEST_TOKEN),
        Some(json!({ "name": "QaApproverRepo", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (mobile_std_sid, mobile_std_token) =
        pair_mobile_session(port, "mobile:standard", "MobileOwner").await;
    let (_, mobile_ro_token) = pair_mobile_session(port, "mobile:readonly", "MobileViewer").await;

    let (st, devices_res) = http_req_with_token(
        port,
        Method::GET,
        "/api/mobile/devices",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{devices_res}");
    let registered_mobile_name = devices_res["devices"]
        .as_array()
        .expect("devices array")
        .iter()
        .find(|d| d["id"].as_str() == Some(mobile_std_sid.as_str()))
        .and_then(|d| d["label"].as_str())
        .expect("registered mobile device label")
        .to_string();
    assert_eq!(registered_mobile_name, "MobileOwner");

    let (st, req1) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-appr-1",
            "projectId": pid,
            "afRun": "run-appr-1",
            "commitSha": "abcdef1234567890",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{req1}");

    let (st, approved_desktop) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests/req-appr-1/approve",
        Some(TEST_TOKEN),
        Some(json!({ "approvedBy": "forged-body-actor" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved_desktop}");
    assert_eq!(approved_desktop["approvedBy"], "local-human");
    assert_eq!(approved_desktop["approvedByKind"], "desktop_owner");
    let first_approved_at = approved_desktop["approvedAt"]
        .as_str()
        .expect("approvedAt")
        .to_string();

    let (st, approved_again_by_mobile) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests/req-appr-1/approve",
        Some(&mobile_std_token),
        Some(json!({ "approvedBy": "another-forged-actor" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved_again_by_mobile}");
    assert_eq!(approved_again_by_mobile["approvedBy"], "local-human");
    assert_eq!(approved_again_by_mobile["approvedByKind"], "desktop_owner");
    assert_eq!(approved_again_by_mobile["approvedAt"], first_approved_at);

    let (st, req2) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-appr-2",
            "projectId": pid,
            "afRun": "run-appr-2",
            "commitSha": "abcdef1234567890",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{req2}");

    let (st, ro_denied) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests/req-appr-2/approve",
        Some(&mobile_ro_token),
        Some(json!({ "approvedBy": "local-human" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_denied}");

    let (st, still_draft) = http_req_with_token(
        port,
        Method::GET,
        "/api/qa/requests/req-appr-2",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(still_draft["state"], "draft");
    assert!(still_draft["approvedBy"].is_null());
    assert!(still_draft["approvedByKind"].is_null());

    let (st, approved_mobile) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests/req-appr-2/approve",
        Some(&mobile_std_token),
        Some(json!({ "approvedBy": "spoofed-admin" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved_mobile}");
    assert_eq!(approved_mobile["state"], "approved");
    assert_eq!(approved_mobile["approvedBy"], registered_mobile_name);
    assert_eq!(approved_mobile["approvedByKind"], "mobile_standard");
    assert!(
        !approved_mobile.to_string().contains(&mobile_std_sid),
        "internal mobile session UUID must never appear in QA approval response: {approved_mobile}"
    );

    let (st, req3) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-appr-3",
            "projectId": pid,
            "afRun": "run-appr-3",
            "commitSha": "abcdef1234567890",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{req3}");

    let (st, issued_attach) = http_req_with_token(
        port,
        Method::POST,
        "/api/auth/device/issue",
        Some(TEST_TOKEN),
        Some(json!({ "label": "MacBook Pro SSH" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "issue ssh attach: {issued_attach}");
    let attach_code = issued_attach["code"].as_str().expect("attach code");
    let attach_host = format!("127.0.0.1:{attach_port}");
    let attach_origin = format!("http://{attach_host}");
    let (st, ex_headers, exchanged_attach) = http_req_with_headers(
        attach_port,
        Method::POST,
        "/api/auth/device/exchange",
        &[("host", &attach_host), ("origin", &attach_origin)],
        Some(json!({
            "code": attach_code,
            "deviceLabel": "MacBook Pro SSH",
            "instanceId": handle.instance_id(),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "exchange ssh attach: {exchanged_attach}"
    );
    let attach_session_id = exchanged_attach["sessionId"]
        .as_str()
        .expect("attach sessionId")
        .to_string();
    let cookie_prefix = format!("codeden_attach_{attach_port}=");
    let cookie_pair = ex_headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|raw| {
            let first = raw.split(';').next()?.trim();
            first.starts_with(&cookie_prefix).then(|| first.to_string())
        })
        .expect("attach set-cookie");

    let (st, _, approved_ssh) = http_req_with_headers(
        attach_port,
        Method::POST,
        "/api/qa/requests/req-appr-3/approve",
        &[
            ("host", &attach_host),
            (ORIGIN.as_str(), &attach_origin),
            (COOKIE.as_str(), &cookie_pair),
        ],
        Some(json!({ "approvedBy": "spoofed-ssh-owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved_ssh}");
    assert_eq!(approved_ssh["state"], "approved");
    assert_eq!(approved_ssh["approvedBy"], "MacBook Pro SSH");
    assert_eq!(approved_ssh["approvedByKind"], "ssh_attach");
    assert!(
        !approved_ssh.to_string().contains(&attach_session_id),
        "internal ssh attach session UUID must never appear in QA approval response: {approved_ssh}"
    );

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_request_commit_sha_resolves_from_af_projection_and_fails_closed() {
    let root = unique_temp_dir("projection-sha");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let pr_sha = "abcdef1234567890abcdef1234567890abcdef12";
    seed_projection_db(&data_dir, "af-proj-1", &repo_dir, pr_sha);

    let handle = spawn_server_without_af_projector(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st, proj) = http_req_with_token(
        port,
        Method::POST,
        "/api/projects",
        Some(TEST_TOKEN),
        Some(json!({ "name": "QaProjShaRepo", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, created_web_style) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-web-proj-1",
            "projectId": pid,
            "afRun": "run-with-pr",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_web_style}");
    assert_eq!(created_web_style["commitSha"], pr_sha);

    let (st, created_empty_sha) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-web-proj-empty-sha",
            "projectId": pid,
            "afRun": "run-with-pr",
            "commitSha": "",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created_empty_sha}");
    assert_eq!(created_empty_sha["request"]["commitSha"], pr_sha);
    assert_eq!(created_empty_sha["grouped"], true);

    let (st, no_pr_omitted_sha) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-web-nopr-omitted-sha",
            "projectId": pid,
            "afRun": "run-without-pr",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_pr_omitted_sha}");
    assert_eq!(no_pr_omitted_sha["error"]["code"], "pr_required");

    let (st, spoofed_sha) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-web-spoof-1",
            "projectId": pid,
            "afRun": "run-with-pr",
            "commitSha": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{spoofed_sha}");
    assert_eq!(spoofed_sha["error"]["code"], "commit_sha_mismatch");

    let (st, no_pr_run) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-web-nopr-1",
            "projectId": pid,
            "afRun": "run-without-pr",
            "commitSha": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_pr_run}");
    assert_eq!(no_pr_run["error"]["code"], "pr_required");

    let (st, unknown_run) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-web-unknown-run-1",
            "projectId": pid,
            "afRun": "run-unknown-999",
            "commitSha": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{unknown_run}");
    assert_eq!(unknown_run["error"]["code"], "pr_required");

    let (st, omitted_af_run) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-web-omitted-run-1",
            "projectId": pid,
            "commitSha": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{omitted_af_run}");
    assert_eq!(omitted_af_run["error"]["code"], "invalid_request");

    let incomplete_db_path = data_dir.join("projection.db");
    let _ = fs::remove_file(&incomplete_db_path);
    {
        let conn = Connection::open(&incomplete_db_path).expect("open incomplete projection.db");
        conn.execute_batch("CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT NOT NULL);")
            .expect("create partial table");
    }
    let (st, incomplete_res) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-incomplete-proj-1",
            "projectId": pid,
            "afRun": "run-with-pr",
            "commitSha": pr_sha,
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::INTERNAL_SERVER_ERROR,
        "incomplete projection.db (<3 tables) must fail closed: {incomplete_res}"
    );

    fs::write(
        data_dir.join("projection.db"),
        b"not-a-valid-sqlite-database",
    )
    .expect("corrupt projection.db");
    let (st, corrupt_res) = http_req_with_token(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(json!({
            "requestId": "req-corrupt-proj-1",
            "projectId": pid,
            "afRun": "run-with-pr",
            "commitSha": pr_sha,
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{corrupt_res}");

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
