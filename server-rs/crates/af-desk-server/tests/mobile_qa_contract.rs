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
        "af-desk-qa-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_raw(
    port: u16,
    method: &str,
    path: &str,
    content_type: Option<&str>,
    body: Vec<u8>,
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
    if let Some(ct) = content_type {
        builder = builder.header("content-type", ct);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(body)))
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

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    match json_body {
        Some(v) => {
            let bytes = serde_json::to_vec(v).expect("encode");
            send_raw(port, method, path, Some("application/json"), bytes).await
        }
        None => send_raw(port, method, path, None, Vec::new()).await,
    }
}

fn assert_qa_attempt_contract(attempt: &Value, expected_platform: &str, expected_num: i64) {
    assert_eq!(attempt["platform"], expected_platform);
    assert_eq!(attempt["attempt"], expected_num);
    assert_eq!(attempt["isAfRunDone"], json!(false));
    assert!(attempt["requestId"].is_string());
    assert!(attempt["state"].is_string());
    assert!(attempt["cause"].is_string());
    assert!(attempt["artifacts"].is_array());
}

fn assert_qa_request_contract(req: &Value) {
    assert_eq!(req["isAfRunDone"], json!(false));
    assert!(req["requestId"].is_string());
    assert!(req["payloadSha256"].is_string());
    assert!(req["attempts"].is_array());
    for attempt in req["attempts"].as_array().expect("attempts array") {
        assert_eq!(attempt["isAfRunDone"], json!(false));
        assert!(attempt["artifacts"].is_array());
    }
}

#[tokio::test]
async fn mobile_qa_dto_and_route_contracts_match_ios_and_android_clients() {
    let root = temp_dir("contract");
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
        version: "0.7.10-qa".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-qa".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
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
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, created_proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_dir.display().to_string(), "name": "MobileQAProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, created_qa) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "projectId": pid,
            "afRun": "run-mobile-1",
            "cardKey": "card-42",
            "commitSha": "deadbeef1234",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_qa_request_contract(&created_qa);
    let qid = created_qa["requestId"].as_str().expect("qid").to_string();
    let payload_sha = created_qa["payloadSha256"]
        .as_str()
        .expect("payloadSha256")
        .to_string();

    let (st, mismatch_err) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/approve"),
        Some(&json!({
            "approvedBy": "mobile_owner",
            "expectedPayloadSha256": "0".repeat(64)
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(mismatch_err["error"]["code"], "payload_sha256_mismatch");

    let (st, approved) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/approve"),
        Some(&json!({
            "approvedBy": "mobile_owner",
            "expectedPayloadSha256": payload_sha
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(approved["state"], "approved");
    assert_eq!(approved["approvedBy"], "local-human");
    assert_eq!(approved["approvedByKind"], "desktop_owner");
    assert_qa_request_contract(&approved);
    let approved_attempts = approved["attempts"].as_array().expect("attempts");
    assert_eq!(approved_attempts.len(), 1);
    assert_qa_attempt_contract(&approved_attempts[0], "android", 1);

    let (st, _) = send_raw(
        port,
        "PUT",
        &format!("/api/qa-node/jobs/{qid}/android/1/artifacts/shot-1.png"),
        Some("image/png"),
        b"\x89PNG\r\n\x1a\n\x00".to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, fetched) = send_json(port, "GET", &format!("/api/qa/requests/{qid}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_qa_request_contract(&fetched);
    let fetched_artifacts = fetched["attempts"][0]["artifacts"]
        .as_array()
        .expect("artifacts");
    assert_eq!(fetched_artifacts.len(), 1);
    assert_eq!(fetched_artifacts[0]["artifactId"], "shot-1.png");
    assert_eq!(fetched_artifacts[0]["kind"], "evidence");
    assert_eq!(
        fetched_artifacts[0]["relPath"],
        format!("{qid}/android/1/shot-1.png")
    );
    assert_eq!(fetched_artifacts[0]["bytes"], 9);

    let (st, listed) = send_json(
        port,
        "GET",
        &format!("/api/qa/requests?projectId={pid}&afRun=run-mobile-1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let list_items = listed["requests"].as_array().expect("requests");
    assert_eq!(list_items.len(), 1);
    assert_qa_request_contract(&list_items[0]);
    assert_eq!(
        list_items[0]["attempts"][0]["artifacts"][0]["relPath"],
        format!("{qid}/android/1/shot-1.png")
    );

    let (st, bogus_verdict) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{qid}/android/1/report"),
        Some(&json!({ "verdict": "bogus" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bogus_verdict["error"]["code"], "invalid_verdict");

    let (st, unleased_rejected) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{qid}/android/1/report"),
        Some(&json!({ "verdict": "pass" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(unleased_rejected["error"]["code"], "lease_required");

    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&json!({
            "nodeId": "node-contract-1",
            "sessionId": "sess-contract-1",
            "platforms": ["android"],
            "projectIds": [pid],
            "simulators": [{ "platform": "android", "udidOrAvd": "contract-android" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, claimed) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&json!({
            "nodeId": "node-contract-1",
            "platforms": ["android"],
            "leaseTtlMs": 30_000
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let lease_1 = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    let (st, _) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{qid}/android/1/started"),
        Some(&json!({ "leaseId": lease_1, "nodeId": "node-contract-1", "deviceId": "contract-android" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let artifact_sha = "a".repeat(64);
    qa_evidence::upload_qa_evidence(port, TEST_TOKEN, &qid, "android", 1).await;
    let (st, reported) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{qid}/android/1/report"),
        Some(&json!({
            "leaseId": lease_1,
            "nodeId": "node-contract-1",
            "deviceId": "contract-android",
            "verdict": "pass",
            "builtCommitSha": "deadbeef1234",
            "checkoutSha": "deadbeef1234",
            "artifactSha256": artifact_sha,
            "installedSha256": artifact_sha,
            "appQaRunId": format!("dq-{qid}-android-1"),
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_qa_attempt_contract(&reported, "android", 1);
    assert_eq!(reported["state"], "reported");
    assert_eq!(reported["verdict"], "PASS");
    assert_eq!(reported["bindingChain"]["matched"], true);
    assert_eq!(reported["result"]["status"], "PASS");
    assert_eq!(reported["result"]["isAfRunDone"], json!(false));

    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa/requests/missing-req/jobs/android/rerun",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/jobs/ios/rerun"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, rerun) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/jobs/android/rerun"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_qa_attempt_contract(&rerun, "android", 2);
    assert_eq!(rerun["state"], "queued");
    assert_eq!(rerun["cause"], "human_rerun");
    assert_eq!(rerun["artifacts"], json!([]));

    let (st, cancelled) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/jobs/android/2/cancel"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_qa_attempt_contract(&cancelled, "android", 2);
    assert_eq!(cancelled["state"], "cancelled");
    assert!(cancelled["cancelRequestedAt"].is_string());

    let (st, _) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/jobs/android/0/cancel"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, reported_cancel_err) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/jobs/android/1/cancel"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        reported_cancel_err["error"]["code"],
        "attempt_already_reported"
    );

    let (st, rerun_fail) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/jobs/android/rerun"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(rerun_fail["attempt"], 3);

    for (idx, (raw, expected)) in [
        ("fail", "FAIL"),
        ("blocked", "BLOCKED"),
        ("Unknown", "unknown"),
    ]
    .into_iter()
    .enumerate()
    {
        let attempt_num = if idx == 0 {
            3
        } else {
            let (st, rerun_next) = send_json(
                port,
                "POST",
                &format!("/api/qa/requests/{qid}/jobs/android/rerun"),
                Some(&json!({})),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED);
            rerun_next["attempt"].as_i64().expect("attempt")
        };
        let (st, claimed_next) = send_json(
            port,
            "POST",
            "/api/qa-node/claim",
            Some(&json!({
                "nodeId": "node-contract-1",
                "platforms": ["android"],
                "leaseTtlMs": 30_000
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let lid = claimed_next["job"]["leaseId"]
            .as_str()
            .expect("leaseId")
            .to_string();
        assert_eq!(claimed_next["job"]["attempt"], attempt_num);
        let (st, _) = send_json(
            port,
            "POST",
            &format!("/api/qa-node/jobs/{qid}/android/{attempt_num}/started"),
            Some(&json!({ "leaseId": lid, "nodeId": "node-contract-1" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        qa_evidence::upload_qa_evidence(port, TEST_TOKEN, &qid, "android", attempt_num).await;

        let (st, rep) = send_json(
            port,
            "POST",
            &format!("/api/qa-node/jobs/{qid}/android/{attempt_num}/report"),
            Some(&json!({
                "leaseId": lid,
                "nodeId": "node-contract-1",
                "verdict": raw
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(rep["verdict"], expected);
        assert_eq!(rep["result"]["status"], expected);
    }

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}
