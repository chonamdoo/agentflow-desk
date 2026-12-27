#![forbid(unsafe_code)]

#[path = "support/qa_evidence.rs"]
mod qa_evidence;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use af_skill_bundle::qa_summary::{
    QaAttemptInput, QaAttemptState, QaOverallVerdict, QaPlatform, QaRequestInput, QaRequestState,
    QaRequestSummary, QaTestResultInput, QaVerdict, build_qa_request_summary,
};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-qa-binding-reg-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    let bytes = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("encode")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn spawn_test_server(
    label: &str,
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
        version: "0.7.10-qa-binding-reg".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: format!("inst-qa-binding-{label}"),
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

async fn create_project_and_node(port: u16, repo_path: &std::path::Path, node_id: &str) -> String {
    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_path.display().to_string(), "name": "QaBindingProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, reg) = send_json(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&json!({
            "nodeId": node_id,
            "sessionId": format!("sess-{node_id}"),
            "label": "qa-reg-mac",
            "platforms": ["android", "ios"],
            "projectIds": [pid],
            "simulators": [
                { "platform": "android", "udidOrAvd": format!("{node_id}-android") },
                { "platform": "ios", "udidOrAvd": format!("{node_id}-ios") }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reg["online"], true);
    pid
}

async fn create_and_approve_request(port: u16, payload: Value) -> Value {
    let (st, created) = send_json(port, "POST", "/api/qa/requests", Some(&payload)).await;
    assert_eq!(st, StatusCode::CREATED, "create failed: {created}");
    let rid = created["requestId"].as_str().expect("requestId");
    let (st, approved) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{rid}/approve"),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "approve failed: {approved}");
    approved
}

async fn claim_and_start_job(
    port: u16,
    node_id: &str,
    platform: &str,
) -> (Value, String, String, i64) {
    let (st, claimed) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&json!({
            "nodeId": node_id,
            "platforms": [platform],
            "leaseTtlMs": 30_000
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let job = claimed["job"].clone();
    assert!(!job.is_null(), "expected job to be claimed: {claimed}");
    let rid = job["requestId"].as_str().expect("requestId").to_string();
    let lease_id = job["leaseId"].as_str().expect("leaseId").to_string();
    let attempt = job["attempt"].as_i64().expect("attempt");

    let device_id = format!("{node_id}-{platform}");
    let (st, started) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{rid}/{platform}/{attempt}/started"),
        Some(&json!({ "leaseId": lease_id, "nodeId": node_id, "deviceId": device_id, "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "start failed: {started}");
    assert_eq!(started["state"], "running");
    qa_evidence::upload_qa_evidence(port, TEST_TOKEN, &rid, platform, attempt).await;
    (job, rid, lease_id, attempt)
}

fn find_attempt<'a>(req: &'a Value, platform: &str, attempt: i64) -> &'a Value {
    req["attempts"]
        .as_array()
        .expect("attempts array")
        .iter()
        .find(|a| a["platform"] == platform && a["attempt"] == attempt)
        .expect("matching attempt")
}

fn summary_from_http_request(req: &Value) -> QaRequestSummary {
    let required_platforms = req["requiredPlatforms"]
        .as_array()
        .expect("requiredPlatforms")
        .iter()
        .filter_map(Value::as_str)
        .filter_map(QaPlatform::parse)
        .collect();
    let request_state =
        QaRequestState::parse(req["state"].as_str().expect("state")).expect("valid request state");
    let execution_approved = req["approvedAt"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty());

    let attempts = req["attempts"]
        .as_array()
        .expect("attempts")
        .iter()
        .map(|att| {
            let platform =
                QaPlatform::parse(att["platform"].as_str().expect("platform")).expect("platform");
            let attempt = att["attempt"].as_i64().expect("attempt");
            let state = QaAttemptState::parse(att["state"].as_str().expect("state"));
            let verdict = att["verdict"].as_str().map(QaVerdict::parse);
            let result = att.get("result").filter(|r| !r.is_null());
            let built_commit_sha = result
                .and_then(|r| r["builtCommitSha"].as_str())
                .map(ToString::to_string);
            let required_test_ids = result
                .and_then(|r| r["requiredTestIds"].as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let tests = result
                .and_then(|r| r["tests"].as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|t| {
                            Some(QaTestResultInput {
                                id: t["id"].as_str()?.to_string(),
                                status: t["status"].as_str()?.to_string(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let result_sha256 = result
                .and_then(|r| r["resultSha256"].as_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let has_failed_step = att["failedStep"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty());
            QaAttemptInput {
                platform,
                attempt,
                state,
                verdict,
                code: att["code"].as_str().map(ToString::to_string),
                built_commit_sha,
                required_test_ids,
                tests,
                result_sha256,
                has_failed_step,
                has_summary_payload: false,
            }
        })
        .collect();

    build_qa_request_summary(&QaRequestInput {
        request_id: req["requestId"].as_str().expect("requestId").to_string(),
        commit_sha: req["commitSha"].as_str().expect("commitSha").to_string(),
        suite_id: req["suiteId"].as_str().expect("suiteId").to_string(),
        suite_version: req["suiteVersion"]
            .as_str()
            .expect("suiteVersion")
            .to_string(),
        required_platforms,
        request_state,
        execution_approved,
        attempts,
    })
}

#[tokio::test]
async fn qa_build_binding_regression_scenario_a_different_commits() {
    let (root, port, state, task) = spawn_test_server("scenario-a").await;
    let pid = create_project_and_node(port, &root.join("repo"), "node-a").await;

    let commit_a = "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111";
    let commit_b = "bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222";
    let sha_a = "1".repeat(64);
    let sha_b = "2".repeat(64);

    create_and_approve_request(
        port,
        json!({
            "requestId": "req-build-a",
            "projectId": pid,
            "afRun": "run-build-a",
            "commitSha": commit_a,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"],
            "expectedArtifactSha256": sha_a
        }),
    )
    .await;
    let (job_a, rid_a, lease_a, att_a) = claim_and_start_job(port, "node-a", "android").await;
    assert_eq!(rid_a, "req-build-a");
    assert_eq!(job_a["expectedArtifactSha256"], sha_a);

    create_and_approve_request(
        port,
        json!({
            "requestId": "req-build-b",
            "projectId": pid,
            "afRun": "run-build-b",
            "commitSha": commit_b,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256": sha_b
        }),
    )
    .await;
    let (_, rid_b_and, lease_b_and, att_b_and) =
        claim_and_start_job(port, "node-a", "android").await;
    assert_eq!(rid_b_and, "req-build-b");
    let (_, rid_b_ios, lease_b_ios, att_b_ios) = claim_and_start_job(port, "node-a", "ios").await;
    assert_eq!(rid_b_ios, "req-build-b");

    let (st_a_rep, rep_a) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{rid_a}/android/{att_a}/report"),
        Some(&json!({
            "requestId": rid_a,
            "platform": "android",
            "attempt": att_a,
            "leaseId": lease_a,
            "nodeId": "node-a",
            "deviceId": "node-a-android",
            "verdict": "PASS",
            "builtCommitSha": commit_a,
            "checkoutSha": commit_a,
            "artifactSha256": sha_a,
            "installedSha256": sha_a,
            "appQaRunId": format!("dq-{rid_a}-android-{att_a}"),
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "node-a-android" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "node-a-android" }
            ]
        })),
    )
    .await;
    assert_eq!(st_a_rep, StatusCode::OK);
    assert_eq!(rep_a["state"], "reported");
    assert_eq!(rep_a["verdict"], "PASS");
    assert_eq!(rep_a["bindingChain"]["matched"], true);

    let (st_get_a, state_a) = send_json(port, "GET", "/api/qa/requests/req-build-a", None).await;
    let (st_get_b, state_b) = send_json(port, "GET", "/api/qa/requests/req-build-b", None).await;
    assert_eq!(st_get_a, StatusCode::OK);
    assert_eq!(st_get_b, StatusCode::OK);
    println!("Scenario A Build A state: {state_a}");
    println!("Scenario A Build B state before attacks: {state_b}");

    let b_android = find_attempt(&state_b, "android", att_b_and);
    assert_ne!(b_android["verdict"], "PASS");
    assert_eq!(b_android["state"], "running");

    let (st_stale_lease, stale_lease_err) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-build-b/android/{att_b_and}/report"),
        Some(&json!({
            "leaseId": lease_a,
            "nodeId": "node-a",
            "verdict": "PASS",
            "builtCommitSha": commit_b,
            "checkoutSha": commit_b,
            "artifactSha256": sha_b,
            "installedSha256": sha_b,
            "appQaRunId": format!("dq-req-build-b-android-{att_b_and}"),
            "requiredTestIds": ["smoke.login"],
            "tests": [{ "id": "smoke.login", "status": "PASS" }]
        })),
    )
    .await;
    assert_eq!(st_stale_lease, StatusCode::CONFLICT);
    assert_eq!(stale_lease_err["error"]["code"], "stale_lease");

    let (st_target_mismatch, target_mismatch_err) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-build-b/android/{att_b_and}/report"),
        Some(&json!({
            "requestId": "req-build-a",
            "platform": "android",
            "attempt": att_b_and,
            "leaseId": lease_b_and,
            "nodeId": "node-a",
            "verdict": "PASS",
            "builtCommitSha": commit_b,
            "checkoutSha": commit_b,
            "artifactSha256": sha_b,
            "installedSha256": sha_b,
            "appQaRunId": format!("dq-req-build-b-android-{att_b_and}"),
            "requiredTestIds": ["smoke.login"],
            "tests": [{ "id": "smoke.login", "status": "PASS" }]
        })),
    )
    .await;
    assert_eq!(st_target_mismatch, StatusCode::CONFLICT);
    assert_eq!(
        target_mismatch_err["error"]["code"],
        "report_target_mismatch"
    );

    let (st_plat_mismatch, plat_mismatch_err) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-build-b/android/{att_b_and}/report"),
        Some(&json!({
            "requestId": "req-build-b",
            "platform": "ios",
            "attempt": att_b_and,
            "leaseId": lease_b_and,
            "nodeId": "node-a",
            "verdict": "PASS"
        })),
    )
    .await;
    assert_eq!(st_plat_mismatch, StatusCode::CONFLICT);
    assert_eq!(plat_mismatch_err["error"]["code"], "report_target_mismatch");

    let (st_att_mismatch, att_mismatch_err) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-build-b/android/{att_b_and}/report"),
        Some(&json!({
            "requestId": "req-build-b",
            "platform": "android",
            "attempt": 99,
            "leaseId": lease_b_and,
            "nodeId": "node-a",
            "verdict": "PASS"
        })),
    )
    .await;
    assert_eq!(st_att_mismatch, StatusCode::CONFLICT);
    assert_eq!(att_mismatch_err["error"]["code"], "report_target_mismatch");

    let (st_wrong_commit, wrong_commit_rep) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-build-b/android/{att_b_and}/report"),
        Some(&json!({
            "requestId": "req-build-b",
            "platform": "android",
            "attempt": att_b_and,
            "leaseId": lease_b_and,
            "nodeId": "node-a",
            "verdict": "PASS",
            "builtCommitSha": commit_a,
            "checkoutSha": commit_a,
            "artifactSha256": sha_b,
            "installedSha256": sha_b,
            "appQaRunId": format!("dq-req-build-b-android-{att_b_and}"),
            "requiredTestIds": ["smoke.login"],
            "tests": [{ "id": "smoke.login", "status": "PASS" }]
        })),
    )
    .await;
    assert_eq!(st_wrong_commit, StatusCode::OK);
    assert_eq!(wrong_commit_rep["state"], "reported");
    assert_eq!(wrong_commit_rep["verdict"], "BLOCKED");
    assert_eq!(wrong_commit_rep["reasonCode"], "binding_mismatch");
    assert_eq!(wrong_commit_rep["bindingChain"]["matched"], false);

    let (st_no_ev, no_ev_rep) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-build-b/ios/{att_b_ios}/report"),
        Some(&json!({
            "leaseId": lease_b_ios,
            "nodeId": "node-a",
            "verdict": "PASS"
        })),
    )
    .await;
    assert_eq!(st_no_ev, StatusCode::OK);
    assert_eq!(no_ev_rep["state"], "reported");
    assert_eq!(no_ev_rep["verdict"], "BLOCKED");
    assert_eq!(no_ev_rep["reasonCode"], "binding_mismatch");
    assert_eq!(no_ev_rep["bindingChain"]["matched"], false);

    let (st_get_b_after, state_b_after) =
        send_json(port, "GET", "/api/qa/requests/req-build-b", None).await;
    assert_eq!(st_get_b_after, StatusCode::OK);
    println!("Scenario A Build B state after attacks: {state_b_after}");
    let summary_b = summary_from_http_request(&state_b_after);
    assert_eq!(summary_b.overall.verdict, QaOverallVerdict::Blocked);

    state.db.as_ref().expect("db").close().expect("close db");
    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_build_binding_regression_scenario_b_same_commit_different_artifacts_and_rerun() {
    let (root, port, state, task) = spawn_test_server("scenario-b").await;
    let pid = create_project_and_node(port, &root.join("repo"), "node-b").await;

    let sha_same = "cccc3333cccc3333cccc3333cccc3333cccc3333";
    let hash_a_android = "a".repeat(64);
    let hash_a_ios = "b".repeat(64);
    let hash_b_android = "c".repeat(64);
    let hash_b_ios = "d".repeat(64);

    let (st_bad_hash, bad_hash_err) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "projectId": pid,
            "afRun": "run-bad-hash",
            "commitSha": sha_same,
            "requiredPlatforms": ["android"],
            "expectedArtifactSha256": "not-64-hex"
        })),
    )
    .await;
    assert_eq!(st_bad_hash, StatusCode::BAD_REQUEST);
    assert_eq!(
        bad_hash_err["error"]["code"],
        "invalid_expected_artifact_sha256"
    );

    let req_a = create_and_approve_request(
        port,
        json!({
            "requestId": "req-same-a",
            "projectId": pid,
            "afRun": "run-same-commit",
            "commitSha": sha_same,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": {
                "android": hash_a_android.to_ascii_uppercase(),
                "ios": hash_a_ios
            }
        }),
    )
    .await;
    assert_eq!(req_a["expectedArtifacts"]["android"], hash_a_android);
    assert_eq!(req_a["expectedArtifacts"]["ios"], hash_a_ios);

    let (st_spec_mismatch_and, spec_mismatch_and) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "projectId": pid,
            "afRun": "run-same-commit",
            "commitSha": sha_same,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": {
                "android": hash_b_android,
                "ios": hash_a_ios
            }
        })),
    )
    .await;
    assert_eq!(st_spec_mismatch_and, StatusCode::CONFLICT);
    assert_eq!(
        spec_mismatch_and["error"]["code"],
        "qa_request_spec_mismatch"
    );

    let (st_spec_mismatch_ios, spec_mismatch_ios) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "projectId": pid,
            "afRun": "run-same-commit",
            "commitSha": sha_same,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": {
                "android": hash_a_android,
                "ios": hash_b_ios
            }
        })),
    )
    .await;
    assert_eq!(st_spec_mismatch_ios, StatusCode::CONFLICT);
    assert_eq!(
        spec_mismatch_ios["error"]["code"],
        "qa_request_spec_mismatch"
    );

    for plat in ["android", "ios"] {
        let expected_hash = if plat == "android" {
            &hash_a_android
        } else {
            &hash_a_ios
        };
        let (_, rid, lid, att) = claim_and_start_job(port, "node-b", plat).await;
        assert_eq!(rid, "req-same-a");
        let (st_rep, rep) = send_json(
            port,
            "POST",
            &format!("/api/qa-node/jobs/{rid}/{plat}/{att}/report"),
            Some(&json!({
                "leaseId": lid,
                "nodeId": "node-b",
                "deviceId": format!("node-b-{plat}"),
                "verdict": "PASS",
                "builtCommitSha": sha_same,
                "checkoutSha": sha_same,
                "artifactSha256": expected_hash,
                "installedSha256": expected_hash,
                "appQaRunId": format!("dq-{rid}-{plat}-{att}"),
                "requiredTestIds": ["smoke.launch", "smoke.sync"],
                "tests": [
                    { "id": "smoke.launch", "status": "PASS", "deviceId": format!("node-b-{plat}") },
                    { "id": "smoke.sync", "status": "PASS", "deviceId": format!("node-b-{plat}") }
                ]
            })),
        )
        .await;
        assert_eq!(st_rep, StatusCode::OK);
        assert_eq!(rep["verdict"], "PASS");
    }

    let (st_rerun, rerun_and) = send_json(
        port,
        "POST",
        "/api/qa/requests/req-same-a/jobs/android/rerun",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_rerun, StatusCode::CREATED);
    assert_eq!(rerun_and["attempt"], 2);
    assert_eq!(rerun_and["state"], "queued");

    let (st_get_rerun, req_a_rerun) =
        send_json(port, "GET", "/api/qa/requests/req-same-a", None).await;
    assert_eq!(st_get_rerun, StatusCode::OK);
    let summary_rerun = summary_from_http_request(&req_a_rerun);
    assert_eq!(summary_rerun.overall.verdict, QaOverallVerdict::Queued);
    assert_eq!(
        summary_rerun.overall.undetermined_platforms,
        vec![QaPlatform::Android]
    );
    let android_summary = summary_rerun
        .platforms
        .iter()
        .find(|p| p.platform == QaPlatform::Android)
        .expect("android summary");
    assert_eq!(android_summary.attempt, Some(2));
    assert_eq!(android_summary.state, QaAttemptState::Queued);
    assert_eq!(android_summary.verdict, None);

    let (st_cancel_rerun, _) = send_json(
        port,
        "POST",
        "/api/qa/requests/req-same-a/jobs/android/2/cancel",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_cancel_rerun, StatusCode::OK);

    create_and_approve_request(
        port,
        json!({
            "requestId": "req-same-b",
            "projectId": pid,
            "afRun": "run-same-commit-b",
            "commitSha": sha_same,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": {
                "android": hash_b_android,
                "ios": hash_b_ios
            }
        }),
    )
    .await;

    for (plat, stale_hash_a, expected_hash_b) in [
        ("android", &hash_a_android, &hash_b_android),
        ("ios", &hash_a_ios, &hash_b_ios),
    ] {
        let (job, rid, lid, att) = claim_and_start_job(port, "node-b", plat).await;
        assert_eq!(rid, "req-same-b");
        assert_eq!(job["expectedArtifactSha256"], *expected_hash_b);
        let (st_rep, rep) = send_json(
            port,
            "POST",
            &format!("/api/qa-node/jobs/{rid}/{plat}/{att}/report"),
            Some(&json!({
                "leaseId": lid,
                "nodeId": "node-b",
                "verdict": "PASS",
                "builtCommitSha": sha_same,
                "checkoutSha": sha_same,
                "artifactSha256": stale_hash_a,
                "installedSha256": stale_hash_a,
                "appQaRunId": format!("dq-{rid}-{plat}-{att}"),
                "requiredTestIds": ["smoke.core"],
                "tests": [{ "id": "smoke.core", "status": "PASS" }]
            })),
        )
        .await;
        assert_eq!(st_rep, StatusCode::OK);
        assert_eq!(rep["state"], "reported");
        assert_eq!(rep["verdict"], "BLOCKED");
        assert_eq!(rep["reasonCode"], "binding_mismatch");
        assert_eq!(rep["bindingChain"]["matched"], false);
        assert_eq!(
            rep["bindingChain"]["expectedArtifactSha256"],
            *expected_hash_b
        );
    }

    let (st_get_b, req_b) = send_json(port, "GET", "/api/qa/requests/req-same-b", None).await;
    assert_eq!(st_get_b, StatusCode::OK);
    let summary_b = summary_from_http_request(&req_b);
    assert_eq!(summary_b.overall.verdict, QaOverallVerdict::Blocked);

    state.db.as_ref().expect("db").close().expect("close db");
    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_build_binding_regression_scenario_c_control_pass() {
    let (root, port, state, task) = spawn_test_server("scenario-c").await;
    let pid = create_project_and_node(port, &root.join("repo"), "node-c").await;

    let commit_b = "dddd4444dddd4444dddd4444dddd4444dddd4444";
    let expected_android = "e".repeat(64);
    let expected_ios = "f".repeat(64);

    create_and_approve_request(
        port,
        json!({
            "requestId": "req-ctrl-b",
            "projectId": pid,
            "afRun": "run-ctrl-b",
            "commitSha": commit_b,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": {
                "android": expected_android,
                "ios": expected_ios
            }
        }),
    )
    .await;

    let mut accepted = Vec::new();
    for (plat, expected_sha) in [("android", &expected_android), ("ios", &expected_ios)] {
        let (job, rid, lid, att) = claim_and_start_job(port, "node-c", plat).await;
        assert_eq!(rid, "req-ctrl-b");
        assert_eq!(job["expectedArtifactSha256"], *expected_sha);
        let path = format!("/api/qa-node/jobs/{rid}/{plat}/{att}/report");
        let report = json!({
            "afRun": "run-ctrl-b",
            "requestId": rid,
            "platform": plat,
            "attempt": att,
            "leaseId": lid,
            "nodeId": "node-c",
            "deviceId": format!("node-c-{plat}"),
            "verdict": "PASS",
            "builtCommitSha": commit_b,
            "checkoutSha": commit_b,
            "artifactSha256": expected_sha,
            "installedSha256": expected_sha,
            "appQaRunId": format!("dq-{rid}-{plat}-{att}"),
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": format!("node-c-{plat}") },
                { "id": "smoke.sync", "status": "PASS", "deviceId": format!("node-c-{plat}") }
            ]
        });
        let request_path = format!("/api/qa/requests/{rid}");
        let (status, before) = send_json(port, "GET", &request_path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(find_attempt(&before, plat, att)["state"], "running");
        for (field, value, status, code) in [
            (
                "nodeId",
                "node-other",
                StatusCode::FORBIDDEN,
                "lease_owner_mismatch",
            ),
            (
                "afRun",
                "run-other",
                StatusCode::CONFLICT,
                "report_target_mismatch",
            ),
        ] {
            let mut foreign = report.clone();
            foreign[field] = json!(value);
            for route in [path.as_str(), "/api/qa-node/report"] {
                let (actual, error) = send_json(port, "POST", route, Some(&foreign)).await;
                assert_eq!(actual, status, "{plat} {route} {field}: {error}");
                assert_eq!(error["error"]["code"], code);
                let (actual, after) = send_json(port, "GET", &request_path, None).await;
                assert_eq!(actual, StatusCode::OK);
                assert_eq!(
                    before["attempts"], after["attempts"],
                    "{plat} {route} {field}"
                );
            }
        }
        let (st_rep, rep) = send_json(port, "POST", &path, Some(&report)).await;
        assert_eq!(st_rep, StatusCode::OK);
        assert_eq!(rep["state"], "reported");
        assert_eq!(rep["verdict"], "PASS");
        assert_eq!(rep["bindingChain"]["matched"], true);
        assert_eq!(rep["bindingChain"]["expectedArtifactSha256"], *expected_sha);
        assert_eq!(rep["isAfRunDone"], false);
        assert_eq!(rep["result"]["isAfRunDone"], false);
        accepted.push((plat, att, report));
    }

    let (st_get, req_ctrl) = send_json(port, "GET", "/api/qa/requests/req-ctrl-b", None).await;
    assert_eq!(st_get, StatusCode::OK);
    assert_eq!(req_ctrl["isAfRunDone"], false);
    let summary = summary_from_http_request(&req_ctrl);
    assert_eq!(summary.overall.verdict, QaOverallVerdict::Pass);
    assert!(!summary.is_af_run_done);

    for (plat, previous, mut report) in accepted {
        let rerun_path = format!("/api/qa/requests/req-ctrl-b/jobs/{plat}/rerun");
        let (status, _) = send_json(port, "POST", &rerun_path, Some(&json!({}))).await;
        assert_eq!(status, StatusCode::CREATED);
        let (_, rid, lease, attempt) = claim_and_start_job(port, "node-c", plat).await;
        assert_eq!(rid, "req-ctrl-b");
        assert_eq!(attempt, previous + 1);
        report["attempt"] = json!(attempt);
        report["leaseId"] = json!(lease);
        let path = format!("/api/qa-node/jobs/{rid}/{plat}/{attempt}/report");
        let (status, blocked) = send_json(port, "POST", &path, Some(&report)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(blocked["verdict"], "BLOCKED");
        assert_eq!(blocked["reasonCode"], "binding_mismatch");
        assert_eq!(blocked["bindingChain"]["matched"], false);

        let (status, saved) = send_json(port, "GET", "/api/qa/requests/req-ctrl-b", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(find_attempt(&saved, plat, previous)["verdict"], "PASS");
        assert_eq!(find_attempt(&saved, plat, attempt)["verdict"], "BLOCKED");
    }

    state.db.as_ref().expect("db").close().expect("close db");
    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_build_binding_regression_scenario_d_android_pass_ios_cancelled() {
    let (root, port, state, task) = spawn_test_server("scenario-d").await;
    let pid = create_project_and_node(port, &root.join("repo"), "node-d").await;

    let commit_d = "eeee5555eeee5555eeee5555eeee5555eeee5555";
    let sha_and = "9".repeat(64);
    let sha_ios = "8".repeat(64);

    create_and_approve_request(
        port,
        json!({
            "requestId": "req-dual-d",
            "projectId": pid,
            "afRun": "run-dual-d",
            "commitSha": commit_d,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": {
                "android": sha_and,
                "ios": sha_ios
            }
        }),
    )
    .await;

    let (_, rid_and, lid_and, att_and) = claim_and_start_job(port, "node-d", "android").await;
    let (st_rep, rep_and) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{rid_and}/android/{att_and}/report"),
        Some(&json!({
            "requestId": rid_and,
            "platform": "android",
            "attempt": att_and,
            "leaseId": lid_and,
            "nodeId": "node-d",
            "deviceId": "node-d-android",
            "verdict": "PASS",
            "builtCommitSha": commit_d,
            "checkoutSha": commit_d,
            "artifactSha256": sha_and,
            "installedSha256": sha_and,
            "appQaRunId": format!("dq-{rid_and}-android-{att_and}"),
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "node-d-android" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "node-d-android" }
            ]
        })),
    )
    .await;
    assert_eq!(st_rep, StatusCode::OK);
    assert_eq!(rep_and["state"], "reported");
    assert_eq!(rep_and["verdict"], "PASS");

    let (st_cancel, cancelled_ios) = send_json(
        port,
        "POST",
        "/api/qa/requests/req-dual-d/jobs/ios/1/cancel",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_cancel, StatusCode::OK);
    assert_eq!(cancelled_ios["state"], "cancelled");

    let (st_get, req_d) = send_json(port, "GET", "/api/qa/requests/req-dual-d", None).await;
    assert_eq!(st_get, StatusCode::OK);
    assert_eq!(req_d["isAfRunDone"], false);
    let and_att = find_attempt(&req_d, "android", 1);
    let ios_att = find_attempt(&req_d, "ios", 1);
    assert_eq!(and_att["state"], "reported");
    assert_eq!(and_att["verdict"], "PASS");
    assert_eq!(ios_att["state"], "cancelled");

    let summary = summary_from_http_request(&req_d);
    assert_ne!(summary.overall.verdict, QaOverallVerdict::Pass);
    assert_eq!(summary.overall.verdict, QaOverallVerdict::Queued);
    assert_eq!(
        summary.overall.undetermined_platforms,
        vec![QaPlatform::Ios]
    );
    assert!(!summary.is_af_run_done);

    state.db.as_ref().expect("db").close().expect("close db");
    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_build_binding_regression_leased_no_expected_and_unleased_rejected() {
    let (root, port, state, task) = spawn_test_server("compat").await;
    let pid = create_project_and_node(port, &root.join("repo"), "node-compat").await;

    let legacy_req = create_and_approve_request(
        port,
        json!({
            "requestId": "req-legacy-compat",
            "projectId": pid,
            "afRun": "run-legacy-compat",
            "commitSha": "1234567",
            "suiteId": "smoke",
            "suiteVersion": "1",
            "requiredPlatforms": ["android", "ios"]
        }),
    )
    .await;
    assert_eq!(legacy_req["expectedArtifacts"], json!({}));

    let (_, _, lid_and, att_and) = claim_and_start_job(port, "node-compat", "android").await;
    let (st_leased_no_ev, rep_leased_no_ev) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-legacy-compat/android/{att_and}/report"),
        Some(&json!({
            "leaseId": lid_and,
            "nodeId": "node-compat",
            "verdict": "PASS"
        })),
    )
    .await;
    assert_eq!(st_leased_no_ev, StatusCode::OK);
    assert_eq!(rep_leased_no_ev["state"], "reported");
    assert_eq!(rep_leased_no_ev["verdict"], "BLOCKED");
    assert_eq!(rep_leased_no_ev["reasonCode"], "binding_mismatch");
    assert_eq!(rep_leased_no_ev["bindingChain"]["matched"], false);

    let (st_unleased_legacy, rep_unleased_legacy) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-legacy-compat/ios/1/report",
        Some(&json!({ "verdict": "PASS" })),
    )
    .await;
    assert_eq!(st_unleased_legacy, StatusCode::CONFLICT);
    assert_eq!(rep_unleased_legacy["error"]["code"], "lease_required");

    let pinned_sha = "7".repeat(64);
    let pinned_req = create_and_approve_request(
        port,
        json!({
            "requestId": "req-pinned-unleased",
            "projectId": pid,
            "afRun": "run-pinned-unleased",
            "commitSha": "1234567",
            "suiteId": "smoke",
            "suiteVersion": "1",
            "requiredPlatforms": ["android"],
            "expectedArtifactSha256": pinned_sha
        }),
    )
    .await;
    assert_eq!(pinned_req["expectedArtifacts"]["android"], pinned_sha);
    assert_ne!(pinned_req["payloadSha256"], legacy_req["payloadSha256"]);

    let (st_unleased_pinned, rep_unleased_pinned) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-pinned-unleased/android/1/report",
        Some(&json!({ "verdict": "PASS" })),
    )
    .await;
    assert_eq!(st_unleased_pinned, StatusCode::CONFLICT);
    assert_eq!(rep_unleased_pinned["error"]["code"], "lease_required");

    let (_, _, lid_pinned, att_pinned) = claim_and_start_job(port, "node-compat", "android").await;
    let (st_leased_pinned, rep_leased_pinned) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/req-pinned-unleased/android/{att_pinned}/report"),
        Some(&json!({
            "leaseId": lid_pinned,
            "nodeId": "node-compat",
            "verdict": "PASS"
        })),
    )
    .await;
    assert_eq!(st_leased_pinned, StatusCode::OK);
    assert_eq!(rep_leased_pinned["state"], "reported");
    assert_eq!(rep_leased_pinned["verdict"], "BLOCKED");
    assert_eq!(rep_leased_pinned["reasonCode"], "binding_mismatch");
    assert_eq!(rep_leased_pinned["bindingChain"]["matched"], false);
    assert_eq!(
        rep_leased_pinned["bindingChain"]["expectedArtifactSha256"],
        pinned_sha
    );

    state.db.as_ref().expect("db").close().expect("close db");
    task.abort();
    let _ = fs::remove_dir_all(&root);
}
