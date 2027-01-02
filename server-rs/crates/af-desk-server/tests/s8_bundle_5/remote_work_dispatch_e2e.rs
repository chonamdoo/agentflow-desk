use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::remote_trust::{REMOTE_EVENT_WORK_LEASE_EXPIRED, REMOTE_EVENT_WORK_LEASE_RESULT};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::encrypted_remote_ingress::{
    ENCRYPTED_REMOTE_CAPABILITY_ID, RemoteWorkTestCluster, VerifiedRemoteSession,
};
use af_desk_server::server::{
    RunningServer, ServerState, dispatch_encrypted_remote_http_request, spawn_server,
};
use af_protocol::RedactedBytes;
use af_protocol::capabilities::CAPABILITY_UNAVAILABLE_CODE;
use af_protocol::hybrid_worker::{
    ChunkedEvidenceHeader, CloudWebTaskLease, EvidenceUploadReservation, FixedCloudExecutor,
    FixedMacExecutor, HYBRID_EVIDENCE_MAX_TOTAL_BYTES, HYBRID_EVIDENCE_MIN_FREE_BYTES,
    OwnerApprovedCloudPlan, OwnerApprovedPlan, QaCompletionPayload, SignedCloudCapabilities,
    SignedWorkerCapabilities, WorkerCapabilityTag, WorkerNodeRole, WorkerTaskLease,
};
use bytes::Bytes;
use http::{HeaderMap, Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "4291429142914291429142914291429142914291429142914291429142914291";
const HOST_ID: &str = "host-seoul-4291";
const PROJECT_ID: &str = "proj-4291";
const SESSION_ID: &str = "sess-4291";
const COMMIT_SHA: &str = "1111111111111111111111111111111111111111";
const PLAN_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BUNDLE_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const EVIDENCE_SHA: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const RESULT_SHA_2: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

struct LeaseSpec<'a> {
    lease_id: &'a str,
    target_node_id: &'a str,
    request_id: &'a str,
    platform: &'a str,
    attempt: i64,
    plan_id: &'a str,
    slice_id: &'a str,
    executor: FixedMacExecutor,
    issued_at_ms: u64,
    expires_at_ms: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

async fn spawn_isolated_server(label: &str) -> (PathBuf, RunningServer) {
    let root = std::env::temp_dir().join(format!(
        "af-desk-remote-work-{label}-{}",
        uuid::Uuid::new_v4()
    ));
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    let cfg = Config {
        host: "127.0.0.1".to_owned(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_owned(),
        version: "0.7.10-test".to_owned(),
        instance_id: HOST_ID.to_owned(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        web_dir: None,
        host_mode: HostMode::Normal,
        headless_host: false,
        enable_ssh_attach: false,
    };
    let server = spawn_server(cfg, None).await.expect("spawn server");
    (root, server)
}

async fn owner_http(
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
    let payload = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("encode")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn remote_http(
    state: &Arc<ServerState>,
    session: &VerifiedRemoteSession,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut headers = HeaderMap::new();
    let raw = match body {
        Some(v) => {
            headers.insert("content-type", "application/json".parse().unwrap());
            Bytes::from(serde_json::to_vec(v).expect("encode"))
        }
        None => Bytes::new(),
    };
    let resp = dispatch_encrypted_remote_http_request(
        Arc::clone(state),
        session.clone(),
        method,
        path.parse().expect("uri"),
        headers,
        raw,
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
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

fn seed_session(state: &ServerState, session_id: &str, project_id: &str) {
    let work_key = format!("wk-{session_id}");
    state
        .db
        .as_ref()
        .expect("db")
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions(
                    id, project_id, role, started_by, purpose, work_key, scope, provider,
                    autonomy, status, cwd, created_at, updated_at
                 ) VALUES (?1, ?2, 'pm', 'human', '4291-dispatch', ?3, 'project',
                           'claude', 'assisted', 'running', '/tmp/4291',
                           '2026-12-29T00:00:00Z', '2026-12-29T00:00:00Z')",
                [session_id, project_id, work_key.as_str()],
            )?;
            Ok(())
        })
        .expect("seed session");
}

fn make_plan(owner_device_id: &str, now: u64, plan_id: &str) -> OwnerApprovedPlan {
    OwnerApprovedPlan {
        plan_id: plan_id.to_owned(),
        project_id: PROJECT_ID.to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        estop_epoch: 0,
        allowed_executors: vec![
            FixedMacExecutor::IosSimulatorQa,
            FixedMacExecutor::MacosGpuiBuild,
        ],
        allowed_commit_sha: COMMIT_SHA.to_owned(),
        owner_device_id: owner_device_id.to_owned(),
        owner_key_epoch: 1,
        issued_at_ms: now.saturating_sub(1_000),
        expires_at_ms: now.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    }
}

fn make_lease(spec: LeaseSpec<'_>) -> WorkerTaskLease {
    WorkerTaskLease {
        lease_id: spec.lease_id.to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        coordinator_key_epoch: 1,
        target_node_id: spec.target_node_id.to_owned(),
        request_id: spec.request_id.to_owned(),
        platform: spec.platform.to_owned(),
        attempt: spec.attempt,
        plan_id: spec.plan_id.to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        slice_id: spec.slice_id.to_owned(),
        executor: spec.executor,
        commit_sha: COMMIT_SHA.to_owned(),
        bundle_sha256: BUNDLE_SHA.to_owned(),
        bundle_max_bytes: 4096,
        issued_at_ms: spec.issued_at_ms,
        expires_at_ms: spec.expires_at_ms,
        pm_host_signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    }
}

fn count_events(state: &ServerState, event_type: &str) -> i64 {
    state
        .db
        .as_ref()
        .expect("db")
        .with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = ?1",
                [event_type],
                |r| r.get(0),
            )?;
            Ok(count)
        })
        .expect("count events")
}

#[tokio::test]
async fn remote_work_disabled_by_default_fails_closed() {
    let (root, server) = spawn_isolated_server("disabled").await;
    let port = server.state().auth.port;

    for (method, path, payload) in [
        ("GET", "/api/remote-work/status", None),
        ("GET", "/api/remote-work/plans", None),
        ("POST", "/api/remote-work/plans", Some(json!({}))),
        ("POST", "/api/remote-work/cloud-plans", Some(json!({}))),
        (
            "POST",
            "/api/remote-work/plans/plan-disabled/revoke",
            Some(json!({})),
        ),
        ("GET", "/api/remote-work/leases", None),
        ("POST", "/api/remote-work/leases", Some(json!({}))),
        ("POST", "/api/remote-work/cloud-leases", Some(json!({}))),
        ("GET", "/api/remote-work/leases/lease-disabled", None),
        (
            "POST",
            "/api/remote-work/leases/lease-disabled/stop",
            Some(json!({})),
        ),
        ("POST", "/api/remote-work/leases/sweep", Some(json!({}))),
    ] {
        let (status, body) = owner_http(port, method, path, payload.as_ref()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {path}");
        assert_eq!(
            body["error"]["code"], CAPABILITY_UNAVAILABLE_CODE,
            "{method} {path}: {body}"
        );
        assert_eq!(
            body["error"]["capability"], ENCRYPTED_REMOTE_CAPABILITY_ID,
            "{method} {path}: {body}"
        );
        assert_eq!(
            body["error"]["reason"], "disabled",
            "{method} {path}: {body}"
        );
    }

    for (method, path, payload) in [
        ("GET", "/api/remote-work/nonexistent", None),
        ("DELETE", "/api/remote-work/status", None),
        ("POST", "/api/remote-work/status", Some(json!({}))),
        ("GET", "/api/remote-work/cloud-plans", None),
        ("GET", "/api/remote-work/cloud-leases", None),
        ("POST", "/api/remote-work/plans//revoke", Some(json!({}))),
        ("POST", "/api/remote-work/leases/a/b/stop", Some(json!({}))),
        ("GET", "/api/remote-work/leases/", None),
        ("GET", "/api/remote-work/leases/lease-1/extra", None),
    ] {
        let (status, body) = owner_http(port, method, path, payload.as_ref()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
        assert_eq!(
            body["error"]["code"], "not_found",
            "{method} {path}: {body}"
        );
        assert_eq!(
            body["error"]["message"], "Not found",
            "{method} {path}: {body}"
        );
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_work_dispatch_two_devices_success_failure_expiry_and_recovery() {
    let (root, server) = spawn_isolated_server("two-dev").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    seed_session(&state, SESSION_ID, PROJECT_ID);

    let start = now_ms();
    let mut cluster = RemoteWorkTestCluster::setup(db, HOST_ID, PROJECT_ID, start);
    let qa_sess = cluster.qa_session.clone();
    let worker_sess = cluster.worker_session.clone();
    let qa_node_id = cluster.qa_node_id.clone();
    let worker_node_id = cluster.worker_node_id.clone();
    let owner_device_id = cluster.owner_device_id.clone();

    let enabled_hub = std::mem::replace(
        &mut cluster.hub,
        af_desk_server::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(HOST_ID, 1)
            .unwrap(),
    );
    *state.encrypted_remote_hub.lock().unwrap() = enabled_hub;

    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::GET,
        "/api/remote-work/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remote_http(&state, &qa_sess, Method::GET, "/api/workers/status", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::GET,
        "/api/qa-node/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = owner_http(port, "POST", "/api/qa-node/capabilities", Some(&json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = owner_http(port, "POST", "/api/workers/register", Some(&json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let mut plan = make_plan(&owner_device_id, start, "plan-4291");
    cluster.sign_plan(&mut plan);
    let mut lease_qa = make_lease(LeaseSpec {
        lease_id: "lease-qa-1",
        target_node_id: &qa_node_id,
        request_id: "req-qa-1",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-4291",
        slice_id: "slice-qa",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease_qa);

    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease_qa,
            "ownedPaths": ["mobile/ios/App/**"],
            "requiredCapabilities": ["macos", "ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "worker_not_registered");

    let mut bad_role_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacWorker,
        capabilities: vec![WorkerCapabilityTag::Macos],
        allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut bad_role_caps);
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&bad_role_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "worker_role_mismatch");

    let mut qa_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![
            WorkerCapabilityTag::Macos,
            WorkerCapabilityTag::IosSimulator,
        ],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_worker_caps(&mut qa_caps);
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&qa_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "invalid_capabilities_signature");

    cluster.sign_qa_caps(&mut qa_caps);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&qa_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut worker_caps = SignedWorkerCapabilities {
        worker_node_id: worker_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacWorker,
        capabilities: vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
        allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_worker_caps(&mut worker_caps);
    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::POST,
        "/api/workers/register",
        Some(&serde_json::to_value(&worker_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some(&json!({ "online": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease_qa,
            "ownedPaths": ["mobile/ios/App/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "worker_offline");

    for invalid in [
        json!({"online": null}),
        json!({"online": true, "leaseId": "mixed"}),
    ] {
        let (status, body) = remote_http(
            &state,
            &qa_sess,
            Method::POST,
            "/api/qa-node/heartbeat",
            Some(&invalid),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "invalid_heartbeat");
    }

    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease_qa,
            "ownedPaths": [],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "missing_owned_paths");

    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease_qa,
            "ownedPaths": ["mobile/ios/App/**"],
            "requiredCapabilities": ["macos", "ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["lease"]["state"], "leased");
    assert_eq!(body["lease"]["isAfRunDone"], false);
    assert_eq!(body["lease"]["commitSha"], COMMIT_SHA);

    let mut lease_overlap = make_lease(LeaseSpec {
        lease_id: "lease-overlap",
        target_node_id: &worker_node_id,
        request_id: "req-build-ov",
        platform: "macos",
        attempt: 1,
        plan_id: "plan-4291",
        slice_id: "slice-overlap",
        executor: FixedMacExecutor::MacosGpuiBuild,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease_overlap);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease_overlap,
            "ownedPaths": ["mobile/ios/App/Home.swift"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "file_scope_conflict");

    let mut lease_dup_slice = make_lease(LeaseSpec {
        lease_id: "lease-dup-slice",
        target_node_id: &qa_node_id,
        request_id: "req-qa-dup",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-4291",
        slice_id: "slice-qa",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease_dup_slice);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease_dup_slice,
            "ownedPaths": ["mobile/ios/Other/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "lease_slice_unavailable");

    let mut lease_build = make_lease(LeaseSpec {
        lease_id: "lease-build-1",
        target_node_id: &worker_node_id,
        request_id: "req-build-1",
        platform: "macos",
        attempt: 1,
        plan_id: "plan-4291",
        slice_id: "slice-build",
        executor: FixedMacExecutor::MacosGpuiBuild,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease_build);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease_build,
            "ownedPaths": ["experiments/desk-gpui/**"],
            "requiredCapabilities": ["macos", "gpui"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["lease"]["targetNodeId"], worker_node_id);

    let (status, qa_list) =
        remote_http(&state, &qa_sess, Method::GET, "/api/qa-node/leases", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(qa_list["leases"].as_array().unwrap().len(), 1);
    assert_eq!(qa_list["leases"][0]["leaseId"], "lease-qa-1");

    let (status, worker_list) =
        remote_http(&state, &worker_sess, Method::GET, "/api/workers/jobs", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(worker_list["leases"].as_array().unwrap().len(), 1);
    assert_eq!(worker_list["leases"][0]["leaseId"], "lease-build-1");

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::GET,
        "/api/qa-node/leases/lease-build-1",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "lease_node_mismatch");

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-qa-1/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["lease"]["state"], "running");

    let bad_resv = EvidenceUploadReservation {
        upload_id: "up-qa-1".to_owned(),
        lease_id: "lease-qa-1".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: qa_sess.connection_id().to_owned(),
        node_id: qa_node_id.clone(),
        artifact_rel_path: "shots/home.png".to_owned(),
        file_bytes: 128,
        job_used_bytes: 0,
        total_used_bytes: 0,
        available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 1024,
    };
    let chunk = ChunkedEvidenceHeader {
        upload_id: "up-qa-1".to_owned(),
        lease_id: "lease-qa-1".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: qa_sess.connection_id().to_owned(),
        node_id: qa_node_id.clone(),
        artifact_rel_path: "shots/home.png".to_owned(),
        chunk_index: 0,
        total_chunks: 1,
        chunk_bytes: 128,
        total_file_bytes: 128,
        file_sha256: EVIDENCE_SHA.to_owned(),
        chunk_sha256: EVIDENCE_SHA.to_owned(),
    };
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-qa-1/evidence",
        Some(&json!({
            "reservation": bad_resv,
            "chunkHeader": chunk,
            "commitSha": "2222222222222222222222222222222222222222",
            "bundleSha256": BUNDLE_SHA,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "commit_sha_mismatch");

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-qa-1/evidence",
        Some(&json!({
            "reservation": bad_resv,
            "chunkHeader": chunk,
            "commitSha": COMMIT_SHA,
            "bundleSha256": BUNDLE_SHA,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["evidence"]["fileSha256"], EVIDENCE_SHA);

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-qa-1/result",
        Some(&json!({
            "responseId": "resp-run-done",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
            "isAfRunDone": true,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "qa_run_done_forbidden");

    let qa_payload = QaCompletionPayload {
        lease_id: "lease-qa-1".to_owned(),
        node_id: qa_node_id.clone(),
        executor: FixedMacExecutor::IosSimulatorQa,
        passed: true,
        is_af_run_done: false,
        evidence_sha256: EVIDENCE_SHA.to_owned(),
    };
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-qa-1/result",
        Some(&json!({
            "responseId": "resp-qa-1",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
            "commitSha": COMMIT_SHA,
            "bundleSha256": BUNDLE_SHA,
            "sessionId": SESSION_ID,
            "qaCompletion": qa_payload,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["disposition"], "accepted");
    assert_eq!(body["isAfRunDone"], false);
    assert_eq!(body["evidenceCount"], 1);
    assert!(body["eventSeq"].as_i64().is_some());

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-qa-1/result",
        Some(&json!({
            "responseId": "resp-qa-1",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["disposition"], "duplicate");
    assert!(body["eventSeq"].is_null());
    assert_eq!(count_events(&state, REMOTE_EVENT_WORK_LEASE_RESULT), 1);
    assert_eq!(count_events(&state, "run.done"), 0);

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-qa-1/result",
        Some(&json!({
            "responseId": "resp-qa-conflict",
            "passed": false,
            "resultSha256": RESULT_SHA_2,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "lease_result_conflict");

    let (status, detail) =
        owner_http(port, "GET", "/api/remote-work/leases/lease-qa-1", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["lease"]["evidence"].as_array().unwrap().len(), 1);
    assert_eq!(detail["lease"]["isAfRunDone"], false);
    assert_eq!(detail["plan"]["planId"], "plan-4291");

    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::POST,
        "/api/workers/jobs/lease-build-1/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = remote_http(
        &state,
        &worker_sess,
        Method::POST,
        "/api/workers/jobs/lease-build-1/fail",
        Some(&json!({
            "responseId": "resp-build-fail-1",
            "passed": false,
            "resultSha256": RESULT_SHA_2,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["lease"]["state"], "reported");
    assert_eq!(body["lease"]["resultPassed"], false);

    let mut lease_build_bad_retry = make_lease(LeaseSpec {
        lease_id: "lease-build-bad-retry",
        target_node_id: &worker_node_id,
        request_id: "req-build-retry",
        platform: "macos",
        attempt: 1,
        plan_id: "plan-4291",
        slice_id: "slice-build",
        executor: FixedMacExecutor::MacosGpuiBuild,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease_build_bad_retry);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease_build_bad_retry,
            "ownedPaths": ["experiments/desk-gpui/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "lease_attempt_sequence_invalid");

    let mut lease_build_r2 = make_lease(LeaseSpec {
        lease_id: "lease-build-r2",
        target_node_id: &worker_node_id,
        request_id: "req-build-retry",
        platform: "macos",
        attempt: 2,
        plan_id: "plan-4291",
        slice_id: "slice-build",
        executor: FixedMacExecutor::MacosGpuiBuild,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease_build_r2);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease_build_r2,
            "ownedPaths": ["experiments/desk-gpui/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::POST,
        "/api/workers/jobs/lease-build-r2/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let short_now = now_ms();
    let mut lease_prestart_exp = make_lease(LeaseSpec {
        lease_id: "lease-prestart-exp",
        target_node_id: &qa_node_id,
        request_id: "req-qa-prestart-exp",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-4291",
        slice_id: "slice-qa-prestart",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: short_now.saturating_sub(100),
        expires_at_ms: short_now.saturating_add(180),
    });
    cluster.sign_lease(&mut lease_prestart_exp);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease_prestart_exp,
            "ownedPaths": ["mobile/ios/Prestart/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    tokio::time::sleep(Duration::from_millis(260)).await;

    let (status, sweep) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/sweep",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sweep["requeued"], 1);
    assert_eq!(sweep["markedUnknown"], 0);

    let (status, pre) = owner_http(
        port,
        "GET",
        "/api/remote-work/leases/lease-prestart-exp",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pre["lease"]["state"], "queued");
    let (status, still_running) =
        owner_http(port, "GET", "/api/remote-work/leases/lease-build-r2", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(still_running["lease"]["state"], "running");

    let run_now = now_ms();
    let mut lease_run_exp = make_lease(LeaseSpec {
        lease_id: "lease-run-exp",
        target_node_id: &qa_node_id,
        request_id: "req-qa-run-exp",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-4291",
        slice_id: "slice-qa-run-exp",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: run_now.saturating_sub(100),
        expires_at_ms: run_now.saturating_add(220),
    });
    cluster.sign_lease(&mut lease_run_exp);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease_run_exp,
            "ownedPaths": ["mobile/ios/RunExp/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-run-exp/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(280)).await;

    let (status, late_body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-run-exp/result",
        Some(&json!({
            "responseId": "resp-qa-late",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(late_body["error"]["code"], "lease_expired");

    let (status, run_exp_after) =
        owner_http(port, "GET", "/api/remote-work/leases/lease-run-exp", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run_exp_after["lease"]["state"], "unknown");
    assert_eq!(count_events(&state, REMOTE_EVENT_WORK_LEASE_EXPIRED), 1);

    let (status, still_running_2) =
        owner_http(port, "GET", "/api/remote-work/leases/lease-build-r2", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(still_running_2["lease"]["state"], "running");

    {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        hub.revoke_device_durable(db, &qa_node_id, "owner-local", now_ms())
            .unwrap();
    }
    let (status, worker_status) = remote_http(
        &state,
        &worker_sess,
        Method::GET,
        "/api/workers/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(worker_status["online"], true);

    assert_eq!(count_events(&state, "run.done"), 0);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_work_negative_rejections_and_revocation() {
    let (root, server) = spawn_isolated_server("neg").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    seed_session(&state, SESSION_ID, PROJECT_ID);

    let start = now_ms();
    let mut cluster = RemoteWorkTestCluster::setup(db, HOST_ID, PROJECT_ID, start);
    let qa_sess = cluster.qa_session.clone();
    let worker_sess = cluster.worker_session.clone();
    let qa_node_id = cluster.qa_node_id.clone();
    let worker_node_id = cluster.worker_node_id.clone();
    let owner_device_id = cluster.owner_device_id.clone();

    let enabled_hub = std::mem::replace(
        &mut cluster.hub,
        af_desk_server::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(HOST_ID, 1)
            .unwrap(),
    );
    *state.encrypted_remote_hub.lock().unwrap() = enabled_hub;

    let (status, body) =
        owner_http(port, "GET", "/api/remote-work/leases/no-such-lease", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "lease_not_found");

    let mut bad_id_caps = SignedWorkerCapabilities {
        worker_node_id: "other-node".to_owned(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![WorkerCapabilityTag::Macos],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut bad_id_caps);
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&bad_id_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "worker_identity_mismatch");

    let mut bad_epoch_caps = bad_id_caps.clone();
    bad_epoch_caps.worker_node_id = qa_node_id.clone();
    bad_epoch_caps.host_key_epoch = 9;
    cluster.sign_qa_caps(&mut bad_epoch_caps);
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&bad_epoch_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "host_key_epoch_mismatch");

    let mut bad_window_caps = bad_id_caps.clone();
    bad_window_caps.worker_node_id = qa_node_id.clone();
    bad_window_caps.issued_at_ms = start.saturating_add(50_000);
    bad_window_caps.expires_at_ms = start.saturating_add(10_000);
    cluster.sign_qa_caps(&mut bad_window_caps);
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&bad_window_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_worker_capabilities");

    let mut short_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![
            WorkerCapabilityTag::Macos,
            WorkerCapabilityTag::IosSimulator,
        ],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(200),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut short_caps);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&short_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(260)).await;

    let mut plan = make_plan(&owner_device_id, start, "plan-neg");
    cluster.sign_plan(&mut plan);
    let mut lease = make_lease(LeaseSpec {
        lease_id: "lease-neg-1",
        target_node_id: &qa_node_id,
        request_id: "req-neg-1",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-neg",
        slice_id: "slice-neg-1",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease);

    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease,
            "ownedPaths": ["src/neg/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "worker_capabilities_expired");

    let mut qa_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![
            WorkerCapabilityTag::Macos,
            WorkerCapabilityTag::IosSimulator,
        ],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut qa_caps);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&qa_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease,
            "ownedPaths": ["../escape"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_owned_path");

    let mut wrong_host_lease = lease.clone();
    wrong_host_lease.coordinator_host_id = "other-host".to_owned();
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": wrong_host_lease,
            "ownedPaths": ["src/neg/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "coordinator_host_mismatch");

    let mut missing_node_lease = lease.clone();
    missing_node_lease.target_node_id = "node-missing".to_owned();
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": missing_node_lease,
            "ownedPaths": ["src/neg/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "target_node_not_found");

    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": "other-proj",
            "sessionId": SESSION_ID,
            "lease": lease,
            "ownedPaths": ["src/neg/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "project_scope_denied");

    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": lease,
            "ownedPaths": ["src/neg/**"],
            "requiredCapabilities": ["xcode"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "worker_capability_mismatch");

    let mut bad_estop_plan = make_plan(&owner_device_id, start, "plan-estop");
    bad_estop_plan.estop_epoch = 9;
    cluster.sign_plan(&mut bad_estop_plan);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/plans",
        Some(&serde_json::to_value(&bad_estop_plan).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "estop_epoch_mismatch");

    let mut bad_sig_lease = lease.clone();
    bad_sig_lease.commit_sha = "2222222222222222222222222222222222222222".to_owned();
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": bad_sig_lease,
            "ownedPaths": ["src/neg/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "dual_signature_rejected");

    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease,
            "ownedPaths": ["src/neg/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let mut conflict_plan = plan.clone();
    conflict_plan.plan_sha = RESULT_SHA_2.to_owned();
    cluster.sign_plan(&mut conflict_plan);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/plans",
        Some(&serde_json::to_value(&conflict_plan).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "plan_id_conflict");

    let mut dup_lease_id = lease.clone();
    dup_lease_id.slice_id = "slice-neg-id-conflict".to_owned();
    cluster.sign_lease(&mut dup_lease_id);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": dup_lease_id,
            "ownedPaths": ["src/neg-id/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "lease_id_conflict");

    let mut dup_slot = lease.clone();
    dup_slot.lease_id = "lease-neg-slot".to_owned();
    dup_slot.slice_id = "slice-neg-slot".to_owned();
    cluster.sign_lease(&mut dup_slot);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": dup_slot,
            "ownedPaths": ["src/neg-slot/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "lease_slot_unavailable");

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/evidence",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "missing_evidence_reservation");

    let resv = EvidenceUploadReservation {
        upload_id: "up-neg-1".to_owned(),
        lease_id: "lease-neg-1".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: qa_sess.connection_id().to_owned(),
        node_id: qa_node_id.clone(),
        artifact_rel_path: "shots/neg.png".to_owned(),
        file_bytes: 128,
        job_used_bytes: 0,
        total_used_bytes: 0,
        available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 1024,
    };
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/evidence",
        Some(&json!({ "reservation": resv })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "missing_evidence_digest");

    let mut bad_resv = resv.clone();
    bad_resv.node_id = worker_node_id.clone();
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/evidence",
        Some(&json!({ "reservation": bad_resv })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "evidence_binding_mismatch");

    let mut bad_chunk = ChunkedEvidenceHeader {
        upload_id: "up-neg-1".to_owned(),
        lease_id: "lease-neg-1".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: qa_sess.connection_id().to_owned(),
        node_id: qa_node_id.clone(),
        artifact_rel_path: "shots/neg.png".to_owned(),
        chunk_index: 0,
        total_chunks: 1,
        chunk_bytes: 64,
        total_file_bytes: 128,
        file_sha256: EVIDENCE_SHA.to_owned(),
        chunk_sha256: EVIDENCE_SHA.to_owned(),
    };
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/evidence",
        Some(&json!({ "reservation": resv, "chunkHeader": bad_chunk })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_chunk_header");

    bad_chunk.chunk_bytes = 128;
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/evidence",
        Some(&json!({
            "reservation": resv,
            "chunkHeader": bad_chunk,
            "bundleSha256": EVIDENCE_SHA,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "bundle_sha_mismatch");

    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/evidence",
        Some(&json!({ "reservation": resv, "chunkHeader": bad_chunk })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut conflict_chunk = bad_chunk.clone();
    conflict_chunk.file_sha256 = RESULT_SHA_2.to_owned();
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/evidence",
        Some(&json!({ "reservation": resv, "chunkHeader": conflict_chunk })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "evidence_upload_conflict");

    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/result",
        Some(&json!({
            "responseId": "resp-neg-sess",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
            "sessionId": "other-session",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "lease_session_mismatch");

    let qa_mismatch = QaCompletionPayload {
        lease_id: "lease-neg-1".to_owned(),
        node_id: qa_node_id.clone(),
        executor: FixedMacExecutor::IosSimulatorQa,
        passed: false,
        is_af_run_done: false,
        evidence_sha256: EVIDENCE_SHA.to_owned(),
    };
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-neg-1/result",
        Some(&json!({
            "responseId": "resp-neg-qa",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
            "qaCompletion": qa_mismatch,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "qa_completion_mismatch");

    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/lease-neg-1/stop",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut after_stop = make_lease(LeaseSpec {
        lease_id: "lease-neg-after-stop",
        target_node_id: &qa_node_id,
        request_id: "req-neg-after-stop",
        platform: "ios",
        attempt: 2,
        plan_id: "plan-neg",
        slice_id: "slice-neg-1",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut after_stop);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": after_stop,
            "ownedPaths": ["src/neg/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "lease_slice_stopped");

    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/plans/plan-neg/revoke",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut after_revoke = make_lease(LeaseSpec {
        lease_id: "lease-neg-after-rev",
        target_node_id: &qa_node_id,
        request_id: "req-neg-after-rev",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-neg",
        slice_id: "slice-neg-rev",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut after_revoke);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": after_revoke,
            "ownedPaths": ["src/neg-rev/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "plan_revoked");

    let exp_now = now_ms();
    let mut exp_plan = make_plan(&owner_device_id, exp_now, "plan-exp");
    exp_plan.issued_at_ms = exp_now.saturating_sub(100);
    exp_plan.expires_at_ms = exp_now.saturating_add(160);
    cluster.sign_plan(&mut exp_plan);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/plans",
        Some(&serde_json::to_value(&exp_plan).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    tokio::time::sleep(Duration::from_millis(220)).await;
    let mut exp_lease = make_lease(LeaseSpec {
        lease_id: "lease-exp-plan",
        target_node_id: &qa_node_id,
        request_id: "req-exp-plan",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-exp",
        slice_id: "slice-exp",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: exp_now.saturating_sub(50),
        expires_at_ms: exp_now.saturating_add(100),
    });
    cluster.sign_lease(&mut exp_lease);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": exp_lease,
            "ownedPaths": ["src/exp/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["error"]["code"], "plan_expired");

    let mut exp_plan_ok_lease = exp_lease.clone();
    exp_plan_ok_lease.expires_at_ms = now_ms().saturating_add(60_000);
    cluster.sign_lease(&mut exp_plan_ok_lease);
    let mut valid_worker_caps = SignedWorkerCapabilities {
        worker_node_id: worker_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacWorker,
        capabilities: vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
        allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_worker_caps(&mut valid_worker_caps);
    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::POST,
        "/api/workers/register",
        Some(&serde_json::to_value(&valid_worker_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::POST,
        "/api/workers/heartbeat",
        Some(&json!({ "online": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    db.update_remote_device_permissions(
        af_desk_db::remote_trust::UpdateRemoteDevicePermissionsInput {
            host_id: HOST_ID,
            device_id: &worker_node_id,
            permission_scope: af_desk_server::encrypted_remote_ingress::REMOTE_SCOPE_WORKER_BUILD,
            allowed_project_ids: &[PROJECT_ID.to_owned()],
            project_scope_restricted: true,
            can_approve_enrollments: false,
            actor: "owner-local",
            now_ms: now_ms(),
        },
    )
    .unwrap();
    let mut stale_epoch_lease = make_lease(LeaseSpec {
        lease_id: "lease-stale-epoch",
        target_node_id: &worker_node_id,
        request_id: "req-stale-epoch",
        platform: "macos",
        attempt: 1,
        plan_id: "plan-exp",
        slice_id: "slice-stale-epoch",
        executor: FixedMacExecutor::MacosGpuiBuild,
        issued_at_ms: now_ms().saturating_sub(100),
        expires_at_ms: now_ms().saturating_add(60_000),
    });
    cluster.sign_lease(&mut stale_epoch_lease);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": stale_epoch_lease,
            "ownedPaths": ["src/stale-epoch/**"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "device_epoch_mismatch");

    {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        hub.revoke_device_durable(db, &qa_node_id, "owner-local", now_ms())
            .unwrap();
    }
    let (status, body) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/heartbeat",
        Some(&json!({ "online": true })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(matches!(
        body["error"]["code"].as_str(),
        Some("session_closed" | "device_revoked")
    ));

    let (status, _) = owner_http(port, "GET", "/api/remote-work/leases", None).await;
    assert_eq!(status, StatusCode::OK);

    let _ = exp_plan_ok_lease;
    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_work_cloud_web_check_lane_isolated_and_keeps_mac_running() {
    let (root, server) = spawn_isolated_server("cloud-lane").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    seed_session(&state, SESSION_ID, PROJECT_ID);

    let start = now_ms();
    let mut cluster = RemoteWorkTestCluster::setup(db, HOST_ID, PROJECT_ID, start);
    let qa_sess = cluster.qa_session.clone();
    let worker_sess = cluster.worker_session.clone();
    let cloud_sess = cluster.cloud_session.clone();
    let qa_node_id = cluster.qa_node_id.clone();
    let cloud_node_id = cluster.cloud_node_id.clone();
    let owner_device_id = cluster.owner_device_id.clone();

    let enabled_hub = std::mem::replace(
        &mut cluster.hub,
        af_desk_server::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(HOST_ID, 1)
            .unwrap(),
    );
    *state.encrypted_remote_hub.lock().unwrap() = enabled_hub;

    let mut qa_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![WorkerCapabilityTag::IosSimulator],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut qa_caps);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&qa_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) =
        remote_http(&state, &qa_sess, Method::GET, "/api/cloud-web/status", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::GET,
        "/api/cloud-web/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remote_http(
        &state,
        &cloud_sess,
        Method::GET,
        "/api/qa-node/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remote_http(
        &state,
        &cloud_sess,
        Method::GET,
        "/api/workers/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remote_http(
        &state,
        &cloud_sess,
        Method::GET,
        "/api/remote-work/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let mut wrong_role_cloud_caps = SignedCloudCapabilities {
        worker_node_id: cloud_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![WorkerCapabilityTag::WebE2e],
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_cloud_caps(&mut wrong_role_cloud_caps);
    let (status, body) = remote_http(
        &state,
        &cloud_sess,
        Method::POST,
        "/api/cloud-web/capabilities",
        Some(&serde_json::to_value(&wrong_role_cloud_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "worker_role_mismatch");

    let mut cloud_caps = SignedCloudCapabilities {
        worker_node_id: cloud_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::CloudSandbox,
        capabilities: vec![WorkerCapabilityTag::WebE2e],
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_cloud_caps(&mut cloud_caps);
    let (status, _) = remote_http(
        &state,
        &cloud_sess,
        Method::POST,
        "/api/cloud-web/capabilities",
        Some(&serde_json::to_value(&cloud_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut mac_plan = make_plan(&owner_device_id, start, "plan-mac-keep");
    cluster.sign_plan(&mut mac_plan);
    let mut mac_lease = make_lease(LeaseSpec {
        lease_id: "lease-mac-keep",
        target_node_id: &qa_node_id,
        request_id: "req-mac-keep",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-mac-keep",
        slice_id: "slice-mac-keep",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(500),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut mac_lease);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": mac_plan,
            "lease": mac_lease,
            "ownedPaths": ["mobile/ios/**"],
            "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-mac-keep/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut cloud_plan = OwnerApprovedCloudPlan {
        plan_id: "plan-cloud-web".to_owned(),
        project_id: PROJECT_ID.to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        estop_epoch: 0,
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        allowed_commit_sha: COMMIT_SHA.to_owned(),
        owner_device_id: owner_device_id.clone(),
        owner_key_epoch: 1,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_cloud_plan(&mut cloud_plan);

    let mut cloud_on_mac_lease = CloudWebTaskLease {
        lease_id: "lease-cloud-on-mac".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        coordinator_key_epoch: 1,
        target_node_id: qa_node_id.clone(),
        request_id: "req-cloud-on-mac".to_owned(),
        platform: "web".to_owned(),
        attempt: 1,
        plan_id: "plan-cloud-web".to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        slice_id: "slice-cloud-on-mac".to_owned(),
        executor: FixedCloudExecutor::CloudWebE2e,
        commit_sha: COMMIT_SHA.to_owned(),
        bundle_sha256: BUNDLE_SHA.to_owned(),
        bundle_max_bytes: 4096,
        issued_at_ms: start.saturating_sub(500),
        expires_at_ms: start.saturating_add(60_000),
        pm_host_signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_cloud_lease(&mut cloud_on_mac_lease);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/cloud-leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": cloud_plan,
            "lease": cloud_on_mac_lease,
            "ownedPaths": ["app/e2e/bad/**"],
            "requiredCapabilities": ["web_e2e"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "worker_capability_mismatch");

    let mut cloud_lease = cloud_on_mac_lease.clone();
    cloud_lease.lease_id = "lease-cloud-web".to_owned();
    cloud_lease.target_node_id = cloud_node_id.clone();
    cloud_lease.request_id = "req-cloud-web".to_owned();
    cloud_lease.slice_id = "slice-cloud-web".to_owned();
    cluster.sign_cloud_lease(&mut cloud_lease);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/cloud-leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": cloud_plan,
            "lease": cloud_lease,
            "ownedPaths": ["app/e2e/web/**"],
            "requiredCapabilities": ["web_e2e"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, status_body) = owner_http(port, "GET", "/api/remote-work/status", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(status_body["cloudWorkers"].as_array().unwrap().len(), 1);
    assert_eq!(status_body["workers"].as_array().unwrap().len(), 1);

    let (status, _) = remote_http(
        &state,
        &cloud_sess,
        Method::POST,
        "/api/cloud-web/jobs/lease-cloud-web/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = remote_http(
        &state,
        &cloud_sess,
        Method::POST,
        "/api/cloud-web/jobs/lease-cloud-web/result",
        Some(&json!({
            "responseId": "resp-cloud-qa-payload",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
            "qaCompletion": {
                "leaseId": "lease-cloud-web",
                "nodeId": cloud_node_id,
                "executor": "ios.simulator.qa",
                "evidenceSha256": EVIDENCE_SHA,
                "passed": true,
                "isAfRunDone": false
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "qa_completion_rejected");

    {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        hub.revoke_device_durable(db, &cloud_node_id, "owner-local", now_ms())
            .unwrap();
    }

    let (status, mac_res) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-mac-keep/complete",
        Some(&json!({
            "responseId": "resp-mac-keep-done",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mac_res["disposition"], "accepted");
    assert_eq!(mac_res["isAfRunDone"], false);
    assert_eq!(count_events(&state, "run.done"), 0);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_work_r1_project_guard_restart_persistence_evidence_and_auto_sweep() {
    let (root, server) = spawn_isolated_server("r1-guards").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    seed_session(&state, SESSION_ID, PROJECT_ID);

    let start = now_ms();
    let mut cluster = RemoteWorkTestCluster::setup(db, HOST_ID, PROJECT_ID, start);
    let qa_sess = cluster.qa_session.clone();
    let worker_sess = cluster.worker_session.clone();
    let qa_node_id = cluster.qa_node_id.clone();
    let worker_node_id = cluster.worker_node_id.clone();
    let owner_device_id = cluster.owner_device_id.clone();

    let enabled_hub = std::mem::replace(
        &mut cluster.hub,
        af_desk_server::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(HOST_ID, 1)
            .unwrap(),
    );
    *state.encrypted_remote_hub.lock().unwrap() = enabled_hub;

    let mut qa_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![WorkerCapabilityTag::IosSimulator],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut qa_caps);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&qa_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut worker_caps = SignedWorkerCapabilities {
        worker_node_id: worker_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacWorker,
        capabilities: vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
        allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_worker_caps(&mut worker_caps);
    let (status, _) = remote_http(
        &state,
        &worker_sess,
        Method::POST,
        "/api/workers/register",
        Some(&serde_json::to_value(&worker_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut plan = make_plan(&owner_device_id, start, "plan-r1");
    cluster.sign_plan(&mut plan);
    let mut lease_persist = make_lease(LeaseSpec {
        lease_id: "lease-persist",
        target_node_id: &qa_node_id,
        request_id: "req-persist",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-r1",
        slice_id: "slice-persist",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(500),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease_persist);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease_persist,
            "ownedPaths": ["src/persist/**"],
            "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let wrong_proj_sess = {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        hub.narrow_session_projects_for_test(qa_sess.connection_id(), vec!["proj-other".to_owned()])
    };
    let (status, body) = remote_http(
        &state,
        &wrong_proj_sess,
        Method::GET,
        "/api/qa-node/leases/lease-persist",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "project_scope_denied");
    for (path, payload) in [
        ("/api/qa-node/leases/lease-persist/ack", json!({})),
        (
            "/api/qa-node/leases/lease-persist/evidence",
            json!({ "reservation": Value::Null }),
        ),
        (
            "/api/qa-node/leases/lease-persist/result",
            json!({
                "responseId": "resp-wrong-proj",
                "passed": true,
                "resultSha256": EVIDENCE_SHA,
            }),
        ),
    ] {
        let (status, body) =
            remote_http(&state, &wrong_proj_sess, Method::POST, path, Some(&payload)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "path {path}");
        assert_eq!(body["error"]["code"], "project_scope_denied", "path {path}");
    }

    let mut restarted_hub =
        af_desk_server::encrypted_remote_ingress::restarted_hub_for_test(db, HOST_ID, 1, start);
    restarted_hub
        .register_worker_capabilities(&db, &worker_sess, &worker_caps, start)
        .unwrap();
    *state.encrypted_remote_hub.lock().unwrap() = restarted_hub;

    let mut conflict_lease = make_lease(LeaseSpec {
        lease_id: "lease-after-restart",
        target_node_id: &worker_node_id,
        request_id: "req-after-restart",
        platform: "macos",
        attempt: 1,
        plan_id: "plan-r1",
        slice_id: "slice-after-restart",
        executor: FixedMacExecutor::MacosGpuiBuild,
        issued_at_ms: start.saturating_sub(200),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut conflict_lease);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": conflict_lease,
            "ownedPaths": ["src/persist/file.rs"],
            "requiredCapabilities": ["macos"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "file_scope_conflict");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE remote_work_leases SET owned_paths_json = '[]' WHERE host_id = ?1 AND lease_id = 'lease-persist'",
            [HOST_ID],
        )?;
        Ok(())
    })
    .unwrap();
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": conflict_lease,
            "ownedPaths": ["completely/other/**"],
            "requiredCapabilities": ["macos"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "file_scope_conflict");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_work_evidence_budget_release_and_auto_sweep() {
    let (root, server) = spawn_isolated_server("r1-ev-sweep").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    seed_session(&state, SESSION_ID, PROJECT_ID);

    let start = now_ms();
    let mut restarted_cluster = RemoteWorkTestCluster::setup(db, HOST_ID, PROJECT_ID, start);
    let r_qa_sess = restarted_cluster.qa_session.clone();
    let r_worker_sess = restarted_cluster.worker_session.clone();
    let r_qa_id = restarted_cluster.qa_node_id.clone();
    let r_worker_id = restarted_cluster.worker_node_id.clone();
    let r_owner_id = restarted_cluster.owner_device_id.clone();
    let r_hub = std::mem::replace(
        &mut restarted_cluster.hub,
        af_desk_server::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(HOST_ID, 1)
            .unwrap(),
    );
    *state.encrypted_remote_hub.lock().unwrap() = r_hub;

    let mut r_qa_caps = SignedWorkerCapabilities {
        worker_node_id: r_qa_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![WorkerCapabilityTag::IosSimulator],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    restarted_cluster.sign_qa_caps(&mut r_qa_caps);
    let (status, _) = remote_http(
        &state,
        &r_qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&r_qa_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut r_worker_caps = SignedWorkerCapabilities {
        worker_node_id: r_worker_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacWorker,
        capabilities: vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
        allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    restarted_cluster.sign_worker_caps(&mut r_worker_caps);
    let (status, _) = remote_http(
        &state,
        &r_worker_sess,
        Method::POST,
        "/api/workers/register",
        Some(&serde_json::to_value(&r_worker_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let ev_now = now_ms();
    let mut ev_plan = make_plan(&r_owner_id, ev_now, "plan-ev-budget");
    restarted_cluster.sign_plan(&mut ev_plan);
    let mut ev_lease1 = make_lease(LeaseSpec {
        lease_id: "lease-ev-1",
        target_node_id: &r_qa_id,
        request_id: "req-ev-1",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-ev-budget",
        slice_id: "slice-ev-1",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: ev_now.saturating_sub(200),
        expires_at_ms: ev_now.saturating_add(60_000),
    });
    restarted_cluster.sign_lease(&mut ev_lease1);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": ev_plan,
            "lease": ev_lease1,
            "ownedPaths": ["src/ev1/**"],
            "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let resv1 = EvidenceUploadReservation {
        upload_id: "up-big-1".to_owned(),
        lease_id: "lease-ev-1".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: r_qa_sess.connection_id().to_owned(),
        node_id: r_qa_id.clone(),
        artifact_rel_path: "ev/big1.bin".to_owned(),
        file_bytes: 100,
        job_used_bytes: 0,
        total_used_bytes: 0,
        available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 1024,
    };
    let ch1 = ChunkedEvidenceHeader {
        upload_id: "up-big-1".to_owned(),
        lease_id: "lease-ev-1".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: r_qa_sess.connection_id().to_owned(),
        node_id: r_qa_id.clone(),
        artifact_rel_path: "ev/big1.bin".to_owned(),
        total_file_bytes: 100,
        chunk_index: 0,
        total_chunks: 1,
        chunk_bytes: 100,
        chunk_sha256: EVIDENCE_SHA.to_owned(),
        file_sha256: EVIDENCE_SHA.to_owned(),
    };
    let (status, _) = remote_http(
        &state,
        &r_qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-ev-1/evidence",
        Some(&json!({ "reservation": resv1, "chunkHeader": ch1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let near_limit = HYBRID_EVIDENCE_MAX_TOTAL_BYTES - 50;
    db.with_conn(|conn| {
        conn.execute(
            &format!(
                "UPDATE remote_work_lease_evidence SET file_bytes = {near_limit} WHERE host_id = ?1 AND lease_id = 'lease-ev-1'"
            ),
            [HOST_ID],
        )?;
        Ok(())
    })
    .unwrap();

    let (status, _) = remote_http(
        &state,
        &r_qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-ev-1/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = remote_http(
        &state,
        &r_qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-ev-1/complete",
        Some(&json!({
            "responseId": "resp-ev-1-done",
            "passed": true,
            "resultSha256": EVIDENCE_SHA,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, qa_status) =
        remote_http(&state, &r_qa_sess, Method::GET, "/api/qa-node/status", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(qa_status["assignedLeaseCount"], 0);

    let mut ev_lease2 = make_lease(LeaseSpec {
        lease_id: "lease-ev-2",
        target_node_id: &r_qa_id,
        request_id: "req-ev-2",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-ev-budget",
        slice_id: "slice-ev-2",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: ev_now.saturating_sub(100),
        expires_at_ms: ev_now.saturating_add(60_000),
    });
    restarted_cluster.sign_lease(&mut ev_lease2);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": ev_lease2,
            "ownedPaths": ["src/ev2/**"],
            "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let resv2 = EvidenceUploadReservation {
        upload_id: "up-after-release".to_owned(),
        lease_id: "lease-ev-2".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: r_qa_sess.connection_id().to_owned(),
        node_id: r_qa_id.clone(),
        artifact_rel_path: "ev/next.bin".to_owned(),
        file_bytes: 100,
        job_used_bytes: 0,
        total_used_bytes: 0,
        available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 1024,
    };
    let ch2 = ChunkedEvidenceHeader {
        upload_id: "up-after-release".to_owned(),
        lease_id: "lease-ev-2".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        auth_session_id: r_qa_sess.connection_id().to_owned(),
        node_id: r_qa_id.clone(),
        artifact_rel_path: "ev/next.bin".to_owned(),
        total_file_bytes: 100,
        chunk_index: 0,
        total_chunks: 1,
        chunk_bytes: 100,
        chunk_sha256: RESULT_SHA_2.to_owned(),
        file_sha256: RESULT_SHA_2.to_owned(),
    };
    let (status, _) = remote_http(
        &state,
        &r_qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-ev-2/evidence",
        Some(&json!({ "reservation": resv2, "chunkHeader": ch2 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, ev_list_body) =
        owner_http(port, "GET", "/api/remote-work/leases/lease-ev-1", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ev_list_body["lease"]["evidence"].as_array().unwrap().len(),
        1
    );

    let sw_now = now_ms();
    let mut running_worker_lease = make_lease(LeaseSpec {
        lease_id: "lease-worker-keep-running",
        target_node_id: &r_worker_id,
        request_id: "req-worker-keep",
        platform: "macos",
        attempt: 1,
        plan_id: "plan-ev-budget",
        slice_id: "slice-worker-keep",
        executor: FixedMacExecutor::MacosGpuiBuild,
        issued_at_ms: sw_now.saturating_sub(100),
        expires_at_ms: sw_now.saturating_add(60_000),
    });
    restarted_cluster.sign_lease(&mut running_worker_lease);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": running_worker_lease,
            "ownedPaths": ["src/worker-keep/**"],
            "requiredCapabilities": ["macos"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = remote_http(
        &state,
        &r_worker_sess,
        Method::POST,
        "/api/workers/jobs/lease-worker-keep-running/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut short_lease = make_lease(LeaseSpec {
        lease_id: "lease-auto-sweep",
        target_node_id: &r_qa_id,
        request_id: "req-auto-sweep",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-ev-budget",
        slice_id: "slice-auto-sweep",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: sw_now.saturating_sub(50),
        expires_at_ms: sw_now.saturating_add(160),
    });
    restarted_cluster.sign_lease(&mut short_lease);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": short_lease,
            "ownedPaths": ["src/auto-sweep/**"],
            "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    tokio::time::sleep(Duration::from_millis(240)).await;

    let mut replacement_lease = make_lease(LeaseSpec {
        lease_id: "lease-auto-sweep-reissue",
        target_node_id: &r_qa_id,
        request_id: "req-auto-sweep",
        platform: "ios",
        attempt: 2,
        plan_id: "plan-ev-budget",
        slice_id: "slice-auto-sweep",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: now_ms().saturating_sub(50),
        expires_at_ms: now_ms().saturating_add(60_000),
    });
    restarted_cluster.sign_lease(&mut replacement_lease);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": replacement_lease,
            "ownedPaths": ["src/auto-sweep/**"],
            "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, worker_job) = remote_http(
        &state,
        &r_worker_sess,
        Method::GET,
        "/api/workers/jobs/lease-worker-keep-running",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(worker_job["lease"]["state"], "running");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_work_r2_idempotent_reissue_cross_lane_403_and_atomic_evidence() {
    let (root, server) = spawn_isolated_server("r2-fixes").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    seed_session(&state, SESSION_ID, PROJECT_ID);

    let start = now_ms();
    let mut cluster = RemoteWorkTestCluster::setup(db, HOST_ID, PROJECT_ID, start);
    let qa_sess = cluster.qa_session.clone();
    let cloud_sess = cluster.cloud_session.clone();
    let qa_node_id = cluster.qa_node_id.clone();
    let cloud_node_id = cluster.cloud_node_id.clone();
    let owner_device_id = cluster.owner_device_id.clone();

    let enabled_hub = std::mem::replace(
        &mut cluster.hub,
        af_desk_server::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(HOST_ID, 1)
            .unwrap(),
    );
    *state.encrypted_remote_hub.lock().unwrap() = enabled_hub;

    let mut qa_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![WorkerCapabilityTag::IosSimulator],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut qa_caps);
    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&qa_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut cloud_caps = SignedCloudCapabilities {
        worker_node_id: cloud_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::CloudSandbox,
        capabilities: vec![WorkerCapabilityTag::WebE2e],
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_cloud_caps(&mut cloud_caps);
    let (status, _) = remote_http(
        &state,
        &cloud_sess,
        Method::POST,
        "/api/cloud-web/capabilities",
        Some(&serde_json::to_value(&cloud_caps).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut mac_plan = make_plan(&owner_device_id, start, "plan-r2-mac");
    cluster.sign_plan(&mut mac_plan);
    let mut mac_lease = make_lease(LeaseSpec {
        lease_id: "lease-r2-idem-mac",
        target_node_id: &qa_node_id,
        request_id: "req-r2-idem-mac",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-r2-mac",
        slice_id: "slice-r2-idem-mac",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(500),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut mac_lease);
    let mac_req = json!({
        "projectId": PROJECT_ID,
        "sessionId": SESSION_ID,
        "plan": mac_plan,
        "lease": mac_lease,
        "ownedPaths": ["src/r2-idem/**"],
        "requiredCapabilities": ["ios_simulator"],
    });
    let (status, body1) = owner_http(port, "POST", "/api/remote-work/leases", Some(&mac_req)).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body2) = owner_http(port, "POST", "/api/remote-work/leases", Some(&mac_req)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body1["lease"]["leaseId"], body2["lease"]["leaseId"]);

    let mut cloud_plan = OwnerApprovedCloudPlan {
        plan_id: "plan-r2-cloud".to_owned(),
        project_id: PROJECT_ID.to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        estop_epoch: 0,
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        allowed_commit_sha: COMMIT_SHA.to_owned(),
        owner_device_id: owner_device_id.clone(),
        owner_key_epoch: 1,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_cloud_plan(&mut cloud_plan);
    let mut cloud_lease = CloudWebTaskLease {
        lease_id: "lease-r2-idem-cloud".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        coordinator_key_epoch: 1,
        target_node_id: cloud_node_id.clone(),
        request_id: "req-r2-idem-cloud".to_owned(),
        platform: "web".to_owned(),
        attempt: 1,
        plan_id: "plan-r2-cloud".to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        slice_id: "slice-r2-idem-cloud".to_owned(),
        executor: FixedCloudExecutor::CloudWebE2e,
        commit_sha: COMMIT_SHA.to_owned(),
        bundle_sha256: BUNDLE_SHA.to_owned(),
        bundle_max_bytes: 4096,
        issued_at_ms: start.saturating_sub(500),
        expires_at_ms: start.saturating_add(60_000),
        pm_host_signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_cloud_lease(&mut cloud_lease);
    let cloud_req = json!({
        "projectId": PROJECT_ID,
        "sessionId": SESSION_ID,
        "plan": cloud_plan,
        "lease": cloud_lease,
        "ownedPaths": ["app/r2-idem/**"],
        "requiredCapabilities": ["web_e2e"],
    });
    let (status, cbody1) = owner_http(
        port,
        "POST",
        "/api/remote-work/cloud-leases",
        Some(&cloud_req),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, cbody2) = owner_http(
        port,
        "POST",
        "/api/remote-work/cloud-leases",
        Some(&cloud_req),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(cbody1["lease"]["leaseId"], cbody2["lease"]["leaseId"]);

    let mut cross_cloud_lease = cloud_lease.clone();
    cross_cloud_lease.lease_id = "lease-cross-mac-plan".to_owned();
    cross_cloud_lease.plan_id = "plan-r2-mac".to_owned();
    cross_cloud_lease.request_id = "req-cross-mac-plan".to_owned();
    cross_cloud_lease.slice_id = "slice-cross-mac-plan".to_owned();
    cluster.sign_cloud_lease(&mut cross_cloud_lease);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/cloud-leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": cross_cloud_lease,
            "ownedPaths": ["app/cross/**"],
            "requiredCapabilities": ["web_e2e"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "dual_signature_rejected");

    let mut cross_mac_lease = mac_lease.clone();
    cross_mac_lease.lease_id = "lease-cross-cloud-plan".to_owned();
    cross_mac_lease.plan_id = "plan-r2-cloud".to_owned();
    cross_mac_lease.request_id = "req-cross-cloud-plan".to_owned();
    cross_mac_lease.slice_id = "slice-cross-cloud-plan".to_owned();
    cluster.sign_lease(&mut cross_mac_lease);
    let (status, body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "lease": cross_mac_lease,
            "ownedPaths": ["src/cross/**"],
            "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "dual_signature_rejected");

    let make_ev_payload = |upload_id: &str, rel_path: &str, file_bytes: u64, sha: &str| {
        let resv = EvidenceUploadReservation {
            upload_id: upload_id.to_owned(),
            lease_id: "lease-r2-idem-mac".to_owned(),
            coordinator_host_id: HOST_ID.to_owned(),
            auth_session_id: qa_sess.connection_id().to_owned(),
            node_id: qa_node_id.clone(),
            artifact_rel_path: rel_path.to_owned(),
            file_bytes,
            job_used_bytes: 0,
            total_used_bytes: 0,
            available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 1024,
        };
        let ch = ChunkedEvidenceHeader {
            upload_id: upload_id.to_owned(),
            lease_id: "lease-r2-idem-mac".to_owned(),
            coordinator_host_id: HOST_ID.to_owned(),
            auth_session_id: qa_sess.connection_id().to_owned(),
            node_id: qa_node_id.clone(),
            artifact_rel_path: rel_path.to_owned(),
            total_file_bytes: file_bytes,
            chunk_index: 0,
            total_chunks: 1,
            chunk_bytes: file_bytes as u32,
            chunk_sha256: sha.to_owned(),
            file_sha256: sha.to_owned(),
        };
        json!({ "reservation": resv, "chunkHeader": ch })
    };

    let (status, ev1) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-r2-idem-mac/evidence",
        Some(&make_ev_payload("u-dup-1", "shot.png", 100, EVIDENCE_SHA)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, ev2) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-r2-idem-mac/evidence",
        Some(&make_ev_payload("u-dup-2", "shot.png", 100, EVIDENCE_SHA)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ev1["evidence"]["uploadId"], ev2["evidence"]["uploadId"]);

    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-r2-idem-mac/evidence",
        Some(&make_ev_payload("u-dup-3", "shot.png", 100, RESULT_SHA_2)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let seed_limit = af_protocol::hybrid_worker::HYBRID_EVIDENCE_MAX_JOB_BYTES - 150;
    db.with_conn(|conn| {
        conn.execute(
            &format!(
                "UPDATE remote_work_lease_evidence SET file_bytes = {seed_limit}
                 WHERE host_id = ?1 AND lease_id = 'lease-r2-idem-mac' AND upload_id = 'u-dup-1'"
            ),
            [HOST_ID],
        )?;
        Ok(())
    })
    .unwrap();
    let p_a = make_ev_payload("u-race-a", "race-a.bin", 100, EVIDENCE_SHA);
    let p_b = make_ev_payload("u-race-b", "race-b.bin", 100, RESULT_SHA_2);
    let (res_a, res_b) = tokio::join!(
        remote_http(
            &state,
            &qa_sess,
            Method::POST,
            "/api/qa-node/leases/lease-r2-idem-mac/evidence",
            Some(&p_a),
        ),
        remote_http(
            &state,
            &qa_sess,
            Method::POST,
            "/api/qa-node/leases/lease-r2-idem-mac/evidence",
            Some(&p_b),
        ),
    );
    let mut statuses = [res_a.0, res_b.0];
    statuses.sort_by_key(|s| s.as_u16());
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::INSUFFICIENT_STORAGE],
        "responses: a={:?}, b={:?}",
        res_a,
        res_b
    );

    let (status, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-r2-idem-mac/ack",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/lease-r2-idem-mac/stop",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, stopped_ev) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/leases/lease-r2-idem-mac/evidence",
        Some(&make_ev_payload(
            "u-after-stop",
            "stop.bin",
            64,
            EVIDENCE_SHA,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(stopped_ev["error"]["code"], "stop_requested");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn remote_work_parallel_mac_qa_cloud_isolation_reconnect_stop_and_expiry() {
    use af_desk_server::encrypted_remote_ingress::{
        EncryptedRemoteConfig, EncryptedRemoteSessionHub, HostPin, IdentityKeypair, NoiseInitiator,
        REMOTE_SCOPE_CLOUD_WEB_CHECK, REMOTE_SCOPE_DESKTOP_ATTACH, REMOTE_SCOPE_QA_NODE,
        RemoteDeviceApprovalRegistry, RemoteNoiseStaticKeypair, RemoteRekeyPolicy,
        RemoteResumptionTicketIssuer, RemoteResumptionTicketKey, remote_auth_signing_transcript,
    };
    use af_protocol::hybrid_worker::{
        cloud_capabilities_signing_transcript, cloud_web_task_lease_signing_transcript,
        owner_approved_cloud_plan_signing_transcript, owner_approved_plan_signing_transcript,
        worker_capabilities_signing_transcript, worker_task_lease_signing_transcript,
    };
    use af_protocol::{
        ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_CHALLENGE_LEN, REMOTE_PROTOCOL_VERSION,
        REMOTE_SESSION_ID_LEN, RedactedArray, RemoteAuthPayload,
    };

    let (root, server) = spawn_isolated_server("parallel-lifecycle").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    seed_session(&state, SESSION_ID, PROJECT_ID);

    let start = now_ms();
    let host_noise = RemoteNoiseStaticKeypair::generate().unwrap();
    let host_identity = IdentityKeypair::generate().unwrap();
    let owner_noise = RemoteNoiseStaticKeypair::generate().unwrap();
    let owner_identity = IdentityKeypair::generate().unwrap();
    let qa_ios_noise = RemoteNoiseStaticKeypair::generate().unwrap();
    let qa_ios_identity = IdentityKeypair::generate().unwrap();
    let qa_and_noise = RemoteNoiseStaticKeypair::generate().unwrap();
    let qa_and_identity = IdentityKeypair::generate().unwrap();
    let cloud_noise = RemoteNoiseStaticKeypair::generate().unwrap();
    let cloud_identity = IdentityKeypair::generate().unwrap();

    db.ensure_remote_host_identity(
        HOST_ID,
        1,
        Some(host_identity.public_key().as_bytes()),
        Some(host_noise.public_key()),
        start,
    )
    .unwrap();

    let make_dev =
        |id: &str, scope: &str, id_key: &IdentityKeypair, noise: &RemoteNoiseStaticKeypair| {
            ApprovedDeviceRecord {
                device_id: id.to_owned(),
                device_key_epoch: 1,
                device_identity_pubkey: RedactedArray(*id_key.public_key().as_bytes()),
                device_noise_pubkey: RedactedArray(*noise.public_key()),
                key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
                permission_scope: scope.to_owned(),
                can_approve_enrollments: false,
                project_scope_restricted: true,
                allowed_project_ids: vec![PROJECT_ID.to_owned()],
                approved_by: "qr:4291".to_owned(),
                approved_at_ms: start.saturating_sub(1_000),
                expires_at_ms: None,
                revoked_at_ms: None,
            }
        };
    for (id, scope, id_key, noise) in [
        (
            "dev-owner-par",
            REMOTE_SCOPE_DESKTOP_ATTACH,
            &owner_identity,
            &owner_noise,
        ),
        (
            "dev-qa-ios-par",
            REMOTE_SCOPE_QA_NODE,
            &qa_ios_identity,
            &qa_ios_noise,
        ),
        (
            "dev-qa-and-par",
            REMOTE_SCOPE_QA_NODE,
            &qa_and_identity,
            &qa_and_noise,
        ),
        (
            "dev-cloud-par",
            REMOTE_SCOPE_CLOUD_WEB_CHECK,
            &cloud_identity,
            &cloud_noise,
        ),
    ] {
        db.upsert_approved_remote_device(HOST_ID, &make_dev(id, scope, id_key, noise), start)
            .unwrap();
    }

    let registry = RemoteDeviceApprovalRegistry::new(HOST_ID.to_owned(), 1).unwrap();
    let issuer = RemoteResumptionTicketIssuer::new(
        HOST_ID.to_owned(),
        RemoteResumptionTicketKey::generate().unwrap(),
        af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap();
    let mut hub = EncryptedRemoteSessionHub::new(
        EncryptedRemoteConfig::opt_in_enabled(HOST_ID, 1),
        registry,
        issuer,
    );
    hub.hydrate_from_durable_store(db, start).unwrap();

    let connect = |hub: &mut EncryptedRemoteSessionHub,
                   dev_id: &str,
                   id_key: &IdentityKeypair,
                   noise: &RemoteNoiseStaticKeypair,
                   sid_byte: u8,
                   conn_id: &str,
                   generation: u64,
                   ts: u64| {
        let pin = HostPin::new(
            HOST_ID.to_owned(),
            1,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut init = NoiseInitiator::new(noise, pin).unwrap();
        let msg1 = init.write_msg1().unwrap();
        let sid = [sid_byte; REMOTE_SESSION_ID_LEN];
        let pending = hub
            .begin_handshake(
                HostMode::Normal,
                &host_noise,
                &msg1,
                sid,
                conn_id.to_owned(),
                ts / 1_000,
                RemoteRekeyPolicy::default(),
            )
            .unwrap();
        let (_ct, hash) = init
            .read_msg2(
                &pending.msg2,
                sid,
                1,
                ts / 1_000,
                RemoteRekeyPolicy::default(),
            )
            .unwrap();
        let challenge = [sid_byte.wrapping_add(1); REMOTE_CHALLENGE_LEN];
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: HOST_ID.to_owned(),
            host_key_epoch: 1,
            device_id: dev_id.to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hash),
            connection_id: conn_id.to_owned(),
            session_generation: generation,
            challenge: RedactedArray(challenge),
            expires_at_ms: ts.saturating_add(60_000),
            signature: RedactedBytes(Vec::new()),
        };
        let tx = remote_auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(id_key.sign(&tx).unwrap().to_vec());
        hub.finish_auth_handshake(HostMode::Normal, pending, &auth, &challenge, ts)
            .unwrap()
            .1
    };

    let qa_ios_sess = connect(
        &mut hub,
        "dev-qa-ios-par",
        &qa_ios_identity,
        &qa_ios_noise,
        0x51,
        "conn-qa-ios-1",
        1,
        start,
    );
    let qa_and_sess = connect(
        &mut hub,
        "dev-qa-and-par",
        &qa_and_identity,
        &qa_and_noise,
        0x52,
        "conn-qa-and-1",
        1,
        start,
    );
    let cloud_sess = connect(
        &mut hub,
        "dev-cloud-par",
        &cloud_identity,
        &cloud_noise,
        0x53,
        "conn-cloud-1",
        1,
        start,
    );
    *state.encrypted_remote_hub.lock().unwrap() = hub;

    let mut qa_ios_caps = SignedWorkerCapabilities {
        worker_node_id: "dev-qa-ios-par".to_owned(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![
            WorkerCapabilityTag::Macos,
            WorkerCapabilityTag::IosSimulator,
        ],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    qa_ios_caps.signature = RedactedBytes(
        qa_ios_identity
            .sign(&worker_capabilities_signing_transcript(&qa_ios_caps).unwrap())
            .unwrap()
            .to_vec(),
    );
    assert_eq!(
        remote_http(
            &state,
            &qa_ios_sess,
            Method::POST,
            "/api/qa-node/capabilities",
            Some(&serde_json::to_value(&qa_ios_caps).unwrap())
        )
        .await
        .0,
        StatusCode::OK
    );

    let mut qa_and_caps = SignedWorkerCapabilities {
        worker_node_id: "dev-qa-and-par".to_owned(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![
            WorkerCapabilityTag::Macos,
            WorkerCapabilityTag::AndroidEmulator,
        ],
        allowed_executors: vec![FixedMacExecutor::AndroidEmulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    qa_and_caps.signature = RedactedBytes(
        qa_and_identity
            .sign(&worker_capabilities_signing_transcript(&qa_and_caps).unwrap())
            .unwrap()
            .to_vec(),
    );
    assert_eq!(
        remote_http(
            &state,
            &qa_and_sess,
            Method::POST,
            "/api/qa-node/capabilities",
            Some(&serde_json::to_value(&qa_and_caps).unwrap())
        )
        .await
        .0,
        StatusCode::OK
    );

    let mut cloud_caps = SignedCloudCapabilities {
        worker_node_id: "dev-cloud-par".to_owned(),
        host_key_epoch: 1,
        role: WorkerNodeRole::CloudSandbox,
        capabilities: vec![WorkerCapabilityTag::WebE2e],
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cloud_caps.signature = RedactedBytes(
        cloud_identity
            .sign(&cloud_capabilities_signing_transcript(&cloud_caps).unwrap())
            .unwrap()
            .to_vec(),
    );
    assert_eq!(
        remote_http(
            &state,
            &cloud_sess,
            Method::POST,
            "/api/cloud-web/capabilities",
            Some(&serde_json::to_value(&cloud_caps).unwrap())
        )
        .await
        .0,
        StatusCode::OK
    );

    let mut cloud_self_plan = OwnerApprovedCloudPlan {
        plan_id: "plan-cloud-self-approve".to_owned(),
        project_id: PROJECT_ID.to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        estop_epoch: 0,
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        allowed_commit_sha: COMMIT_SHA.to_owned(),
        owner_device_id: "dev-cloud-par".to_owned(),
        owner_key_epoch: 1,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cloud_self_plan.signature = RedactedBytes(
        cloud_identity
            .sign(&owner_approved_cloud_plan_signing_transcript(&cloud_self_plan).unwrap())
            .unwrap()
            .to_vec(),
    );
    let (status, cloud_self_body) = owner_http(
        port,
        "POST",
        "/api/remote-work/cloud-plans",
        Some(&serde_json::to_value(&cloud_self_plan).unwrap()),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "cloud_self_body={cloud_self_body}"
    );
    assert_eq!(cloud_self_body["error"]["code"], "owner_scope_not_allowed");

    let mut mac_plan = make_plan("dev-owner-par", start, "plan-par-mac");
    mac_plan.allowed_executors = vec![
        FixedMacExecutor::IosSimulatorQa,
        FixedMacExecutor::AndroidEmulatorQa,
    ];
    mac_plan.signature = RedactedBytes(
        owner_identity
            .sign(&owner_approved_plan_signing_transcript(&mac_plan).unwrap())
            .unwrap()
            .to_vec(),
    );

    let mut lease_ios = make_lease(LeaseSpec {
        lease_id: "lease-par-ios",
        target_node_id: "dev-qa-ios-par",
        request_id: "req-par-shared",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-par-mac",
        slice_id: "slice-par-ios",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(500),
        expires_at_ms: start.saturating_add(60_000),
    });
    lease_ios.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&worker_task_lease_signing_transcript(&lease_ios).unwrap())
            .unwrap()
            .to_vec(),
    );
    let mut lease_and = make_lease(LeaseSpec {
        lease_id: "lease-par-and",
        target_node_id: "dev-qa-and-par",
        request_id: "req-par-shared",
        platform: "android",
        attempt: 1,
        plan_id: "plan-par-mac",
        slice_id: "slice-par-and",
        executor: FixedMacExecutor::AndroidEmulatorQa,
        issued_at_ms: start.saturating_sub(500),
        expires_at_ms: start.saturating_add(60_000),
    });
    lease_and.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&worker_task_lease_signing_transcript(&lease_and).unwrap())
            .unwrap()
            .to_vec(),
    );

    assert_eq!(
        owner_http(port, "POST", "/api/remote-work/leases", Some(&json!({
            "projectId": PROJECT_ID, "sessionId": SESSION_ID, "plan": mac_plan, "lease": lease_ios,
            "ownedPaths": ["mobile/ios/**"], "requiredCapabilities": ["ios_simulator"],
        }))).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        owner_http(
            port,
            "POST",
            "/api/remote-work/leases",
            Some(&json!({
                "projectId": PROJECT_ID, "sessionId": SESSION_ID, "lease": lease_and,
                "ownedPaths": ["mobile/android/**"], "requiredCapabilities": ["android_emulator"],
            }))
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        remote_http(
            &state,
            &qa_ios_sess,
            Method::POST,
            "/api/qa-node/leases/lease-par-ios/ack",
            Some(&json!({}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        remote_http(
            &state,
            &qa_and_sess,
            Method::POST,
            "/api/qa-node/leases/lease-par-and/ack",
            Some(&json!({}))
        )
        .await
        .0,
        StatusCode::OK
    );

    let mut cloud_plan = OwnerApprovedCloudPlan {
        plan_id: "plan-par-cloud".to_owned(),
        project_id: PROJECT_ID.to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        estop_epoch: 0,
        allowed_executors: vec![FixedCloudExecutor::CloudWebE2e],
        allowed_commit_sha: COMMIT_SHA.to_owned(),
        owner_device_id: "dev-owner-par".to_owned(),
        owner_key_epoch: 1,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cloud_plan.signature = RedactedBytes(
        owner_identity
            .sign(&owner_approved_cloud_plan_signing_transcript(&cloud_plan).unwrap())
            .unwrap()
            .to_vec(),
    );
    let cloud_now = now_ms();
    let mut lease_cloud = CloudWebTaskLease {
        lease_id: "lease-par-cloud".to_owned(),
        coordinator_host_id: HOST_ID.to_owned(),
        coordinator_key_epoch: 1,
        target_node_id: "dev-cloud-par".to_owned(),
        request_id: "req-par-cloud".to_owned(),
        platform: "web".to_owned(),
        attempt: 1,
        plan_id: "plan-par-cloud".to_owned(),
        plan_sha: PLAN_SHA.to_owned(),
        slice_id: "slice-par-cloud".to_owned(),
        executor: FixedCloudExecutor::CloudWebE2e,
        commit_sha: COMMIT_SHA.to_owned(),
        bundle_sha256: BUNDLE_SHA.to_owned(),
        bundle_max_bytes: 4096,
        issued_at_ms: cloud_now.saturating_sub(100),
        expires_at_ms: cloud_now.saturating_add(60_000),
        pm_host_signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    lease_cloud.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&cloud_web_task_lease_signing_transcript(&lease_cloud).unwrap())
            .unwrap()
            .to_vec(),
    );
    assert_eq!(
        owner_http(port, "POST", "/api/remote-work/cloud-leases", Some(&json!({
            "projectId": PROJECT_ID, "sessionId": SESSION_ID, "plan": cloud_plan, "lease": lease_cloud,
            "ownedPaths": ["app/e2e/par/**"], "requiredCapabilities": ["web_e2e"],
        }))).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        remote_http(
            &state,
            &cloud_sess,
            Method::POST,
            "/api/cloud-web/jobs/lease-par-cloud/ack",
            Some(&json!({}))
        )
        .await
        .0,
        StatusCode::OK
    );

    let q_now = now_ms();
    let mut lease_queued_stop = make_lease(LeaseSpec {
        lease_id: "lease-par-queued-stop",
        target_node_id: "dev-qa-ios-par",
        request_id: "req-par-queued-stop",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-par-mac",
        slice_id: "slice-par-queued-stop",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: q_now.saturating_sub(100),
        expires_at_ms: q_now.saturating_add(60_000),
    });
    lease_queued_stop.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&worker_task_lease_signing_transcript(&lease_queued_stop).unwrap())
            .unwrap()
            .to_vec(),
    );
    assert_eq!(
        owner_http(
            port,
            "POST",
            "/api/remote-work/leases",
            Some(&json!({
                "projectId": PROJECT_ID, "sessionId": SESSION_ID, "lease": lease_queued_stop,
                "ownedPaths": ["mobile/ios-queued/**"], "requiredCapabilities": ["ios_simulator"],
            }))
        )
        .await
        .0,
        StatusCode::CREATED
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE remote_work_leases
             SET expires_at_ms = issued_at_ms + 1
             WHERE host_id = ?1 AND lease_id = 'lease-par-queued-stop'",
            [HOST_ID],
        )?;
        Ok(())
    })
    .unwrap();
    let (status, sweep) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/sweep",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sweep["requeued"], 1);
    let (status, stopped_q) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/lease-par-queued-stop/stop",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stopped_q["lease"]["state"], "cancelled");
    assert_eq!(stopped_q["lease"]["stopRequested"], true);

    let mut reissue_after_q_stop = make_lease(LeaseSpec {
        lease_id: "lease-par-queued-reissue",
        target_node_id: "dev-qa-ios-par",
        request_id: "req-par-queued-stop",
        platform: "ios",
        attempt: 2,
        plan_id: "plan-par-mac",
        slice_id: "slice-par-queued-stop",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: now_ms().saturating_sub(50),
        expires_at_ms: now_ms().saturating_add(60_000),
    });
    reissue_after_q_stop.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&worker_task_lease_signing_transcript(&reissue_after_q_stop).unwrap())
            .unwrap()
            .to_vec(),
    );
    let (status, reissue_err) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID, "sessionId": SESSION_ID, "lease": reissue_after_q_stop,
            "ownedPaths": ["mobile/ios-queued/**"], "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reissue_err["error"]["code"], "lease_slice_stopped");

    let sup_now = now_ms();
    let mut lease_sup_1 = make_lease(LeaseSpec {
        lease_id: "lease-par-sup-1",
        target_node_id: "dev-qa-ios-par",
        request_id: "req-par-sup",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-par-mac",
        slice_id: "slice-par-sup",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: sup_now.saturating_sub(100),
        expires_at_ms: sup_now.saturating_add(60_000),
    });
    lease_sup_1.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&worker_task_lease_signing_transcript(&lease_sup_1).unwrap())
            .unwrap()
            .to_vec(),
    );
    assert_eq!(
        owner_http(
            port,
            "POST",
            "/api/remote-work/leases",
            Some(&json!({
                "projectId": PROJECT_ID, "sessionId": SESSION_ID, "lease": lease_sup_1,
                "ownedPaths": ["mobile/ios-sup/**"], "requiredCapabilities": ["ios_simulator"],
            }))
        )
        .await
        .0,
        StatusCode::CREATED
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE remote_work_leases
             SET expires_at_ms = issued_at_ms + 1
             WHERE host_id = ?1 AND lease_id = 'lease-par-sup-1'",
            [HOST_ID],
        )?;
        Ok(())
    })
    .unwrap();
    let (status, sweep_sup) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/sweep",
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sweep_sup["requeued"], 1);

    let mut lease_sup_2 = make_lease(LeaseSpec {
        lease_id: "lease-par-sup-2",
        target_node_id: "dev-qa-ios-par",
        request_id: "req-par-sup",
        platform: "ios",
        attempt: 2,
        plan_id: "plan-par-mac",
        slice_id: "slice-par-sup",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: now_ms().saturating_sub(50),
        expires_at_ms: now_ms().saturating_add(60_000),
    });
    lease_sup_2.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&worker_task_lease_signing_transcript(&lease_sup_2).unwrap())
            .unwrap()
            .to_vec(),
    );
    assert_eq!(
        owner_http(
            port,
            "POST",
            "/api/remote-work/leases",
            Some(&json!({
                "projectId": PROJECT_ID, "sessionId": SESSION_ID, "lease": lease_sup_2,
                "ownedPaths": ["mobile/ios-sup/**"], "requiredCapabilities": ["ios_simulator"],
            }))
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        remote_http(
            &state,
            &qa_ios_sess,
            Method::POST,
            "/api/qa-node/leases/lease-par-sup-2/ack",
            Some(&json!({})),
        )
        .await
        .0,
        StatusCode::OK
    );
    let (stale_stop_st, stale_stop_body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/lease-par-sup-1/stop",
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        stale_stop_st,
        StatusCode::CONFLICT,
        "stale_stop_body={stale_stop_body}"
    );
    assert_eq!(stale_stop_body["error"]["code"], "stale_lease");
    let (_, sup_1_after) =
        owner_http(port, "GET", "/api/remote-work/leases/lease-par-sup-1", None).await;
    assert_eq!(sup_1_after["lease"]["state"], "queued");
    assert_eq!(sup_1_after["lease"]["stopRequested"], false);
    let (_, sup_2_after) =
        owner_http(port, "GET", "/api/remote-work/leases/lease-par-sup-2", None).await;
    assert_eq!(sup_2_after["lease"]["state"], "running");
    assert_eq!(
        remote_http(
            &state,
            &qa_ios_sess,
            Method::POST,
            "/api/qa-node/leases/lease-par-sup-2/fail",
            Some(&json!({
                "responseId": "resp-par-sup-2-fail",
                "passed": false,
                "resultSha256": RESULT_SHA_2,
            })),
        )
        .await
        .0,
        StatusCode::OK
    );
    let mut lease_sup_3 = make_lease(LeaseSpec {
        lease_id: "lease-par-sup-3",
        target_node_id: "dev-qa-ios-par",
        request_id: "req-par-sup",
        platform: "ios",
        attempt: 3,
        plan_id: "plan-par-mac",
        slice_id: "slice-par-sup",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: now_ms().saturating_sub(50),
        expires_at_ms: now_ms().saturating_add(60_000),
    });
    lease_sup_3.pm_host_signature = RedactedBytes(
        host_identity
            .sign(&worker_task_lease_signing_transcript(&lease_sup_3).unwrap())
            .unwrap()
            .to_vec(),
    );
    let (retry_st, retry_body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID, "sessionId": SESSION_ID, "lease": lease_sup_3,
            "ownedPaths": ["mobile/ios-sup/**"], "requiredCapabilities": ["ios_simulator"],
        })),
    )
    .await;
    assert_eq!(retry_st, StatusCode::CREATED, "retry_body={retry_body}");

    let qa_and_sess_2 = {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        let lost = hub
            .disconnect_transport(qa_and_sess.connection_id())
            .unwrap();
        assert!(!lost.device_revoked);
        assert!(!lost.server_work_aborted);
        connect(
            &mut hub,
            "dev-qa-and-par",
            &qa_and_identity,
            &qa_and_noise,
            0x62,
            "conn-qa-and-2",
            2,
            now_ms(),
        )
    };
    let (old_st, _) = remote_http(
        &state,
        &qa_and_sess,
        Method::GET,
        "/api/qa-node/leases/lease-par-and",
        None,
    )
    .await;
    assert_eq!(old_st, StatusCode::UNAUTHORIZED);

    let make_and_ev = |conn_id: &str| {
        let resv = EvidenceUploadReservation {
            upload_id: "up-par-and".to_owned(),
            lease_id: "lease-par-and".to_owned(),
            coordinator_host_id: HOST_ID.to_owned(),
            auth_session_id: conn_id.to_owned(),
            node_id: "dev-qa-and-par".to_owned(),
            artifact_rel_path: "android/screen.png".to_owned(),
            file_bytes: 128,
            job_used_bytes: 0,
            total_used_bytes: 0,
            available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 1024,
        };
        let ch = ChunkedEvidenceHeader {
            upload_id: "up-par-and".to_owned(),
            lease_id: "lease-par-and".to_owned(),
            coordinator_host_id: HOST_ID.to_owned(),
            auth_session_id: conn_id.to_owned(),
            node_id: "dev-qa-and-par".to_owned(),
            artifact_rel_path: "android/screen.png".to_owned(),
            total_file_bytes: 128,
            chunk_index: 0,
            total_chunks: 1,
            chunk_bytes: 128,
            chunk_sha256: EVIDENCE_SHA.to_owned(),
            file_sha256: EVIDENCE_SHA.to_owned(),
        };
        json!({ "reservation": resv, "chunkHeader": ch })
    };
    let (stale_ev_st, stale_ev_body) = remote_http(
        &state,
        &qa_and_sess_2,
        Method::POST,
        "/api/qa-node/leases/lease-par-and/evidence",
        Some(&make_and_ev("conn-qa-and-1")),
    )
    .await;
    assert_eq!(stale_ev_st, StatusCode::FORBIDDEN);
    assert_eq!(stale_ev_body["error"]["code"], "evidence_binding_mismatch");

    assert_eq!(
        remote_http(
            &state,
            &qa_and_sess_2,
            Method::POST,
            "/api/qa-node/leases/lease-par-and/evidence",
            Some(&make_and_ev("conn-qa-and-2")),
        )
        .await
        .0,
        StatusCode::OK
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE remote_work_leases
             SET expires_at_ms = issued_at_ms + 1
             WHERE host_id = ?1 AND lease_id = 'lease-par-cloud'",
            [HOST_ID],
        )?;
        Ok(())
    })
    .unwrap();
    let cloud_ev = {
        let resv = EvidenceUploadReservation {
            upload_id: "up-par-cloud-exp".to_owned(),
            lease_id: "lease-par-cloud".to_owned(),
            coordinator_host_id: HOST_ID.to_owned(),
            auth_session_id: cloud_sess.connection_id().to_owned(),
            node_id: "dev-cloud-par".to_owned(),
            artifact_rel_path: "web/trace.zip".to_owned(),
            file_bytes: 64,
            job_used_bytes: 0,
            total_used_bytes: 0,
            available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 1024,
        };
        let ch = ChunkedEvidenceHeader {
            upload_id: "up-par-cloud-exp".to_owned(),
            lease_id: "lease-par-cloud".to_owned(),
            coordinator_host_id: HOST_ID.to_owned(),
            auth_session_id: cloud_sess.connection_id().to_owned(),
            node_id: "dev-cloud-par".to_owned(),
            artifact_rel_path: "web/trace.zip".to_owned(),
            total_file_bytes: 64,
            chunk_index: 0,
            total_chunks: 1,
            chunk_bytes: 64,
            chunk_sha256: RESULT_SHA_2.to_owned(),
            file_sha256: RESULT_SHA_2.to_owned(),
        };
        json!({ "reservation": resv, "chunkHeader": ch })
    };
    let (exp_ev_st, exp_ev_body) = remote_http(
        &state,
        &cloud_sess,
        Method::POST,
        "/api/cloud-web/jobs/lease-par-cloud/evidence",
        Some(&cloud_ev),
    )
    .await;
    assert_eq!(exp_ev_st, StatusCode::CONFLICT);
    assert_eq!(exp_ev_body["error"]["code"], "lease_expired");
    assert_eq!(
        owner_http(port, "GET", "/api/remote-work/leases/lease-par-cloud", None)
            .await
            .1["lease"]["state"],
        "unknown"
    );

    let (ios_st, ios_res) = remote_http(
        &state,
        &qa_ios_sess,
        Method::POST,
        "/api/qa-node/leases/lease-par-ios/complete",
        Some(
            &json!({ "responseId": "resp-par-ios", "passed": true, "resultSha256": EVIDENCE_SHA }),
        ),
    )
    .await;
    assert_eq!(ios_st, StatusCode::OK);
    assert_eq!(ios_res["isAfRunDone"], false);
    let (and_st, and_res) = remote_http(
        &state,
        &qa_and_sess_2,
        Method::POST,
        "/api/qa-node/leases/lease-par-and/complete",
        Some(
            &json!({ "responseId": "resp-par-and", "passed": true, "resultSha256": EVIDENCE_SHA }),
        ),
    )
    .await;
    assert_eq!(and_st, StatusCode::OK);
    assert_eq!(and_res["isAfRunDone"], false);
    assert_eq!(count_events(&state, "run.done"), 0);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_5336_s2_a1_caller_identity_non_json_fail_closed_and_read_only_status() {
    let (root, server) = spawn_isolated_server("s2-a1-e2e").await;
    let state = server.state();
    let port = state.auth.port;
    let db = state.db.as_ref().expect("db");
    let start = now_ms();

    seed_session(&state, SESSION_ID, PROJECT_ID);

    let (mobile_hub, mobile_sessions) =
        af_desk_server::encrypted_remote_ingress::handshake_hub_and_sessions_for_test(
            &[
                (
                    "phone-s2-a1",
                    af_desk_server::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_STANDARD,
                    vec![PROJECT_ID.to_owned()],
                ),
                (
                    "phone-empty-s2-a1",
                    af_desk_server::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_STANDARD,
                    vec![],
                ),
            ],
            start,
        );
    let mobile_sess = mobile_sessions[0].1.clone();
    let mobile_host_id = mobile_hub.config().host_id.clone();
    db.ensure_remote_host_identity(&mobile_host_id, 1, None, None, start)
        .unwrap();
    let mut phone_id_pk = [0x11u8; 65];
    phone_id_pk[0] = 0x04;
    db.upsert_approved_remote_device(
        &mobile_host_id,
        &af_protocol::ApprovedDeviceRecord {
            device_id: "phone-s2-a1".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: af_protocol::RedactedArray(phone_id_pk),
            device_noise_pubkey: af_protocol::RedactedArray([0x22u8; 32]),
            key_protection_level: af_protocol::KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope:
                af_desk_server::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_STANDARD.to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: true,
            allowed_project_ids: vec![PROJECT_ID.to_owned()],
            approved_by: "qr:s2-a1".to_owned(),
            approved_at_ms: start.saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        },
        start,
    )
    .unwrap();
    *state.encrypted_remote_hub.lock().unwrap() = mobile_hub;

    assert!(
        state
            .batch2_state
            .live_standard_mobile_device_ids()
            .contains("phone-s2-a1")
    );
    assert!(
        state
            .batch2_state
            .live_mobile_device_ids()
            .contains("phone-s2-a1")
    );
    let resolved_mobile = state
        .batch2_state
        .verified_mobile_session_by_id("phone-s2-a1")
        .expect("encrypted remote phone should be visible to push/queue rosters");
    assert_eq!(resolved_mobile.allowed_project_ids, vec![PROJECT_ID]);
    assert!(resolved_mobile.project_scope_restricted);

    let resolved_empty = state
        .batch2_state
        .verified_mobile_session_by_id("phone-empty-s2-a1")
        .expect("restricted-empty remote phone should resolve");
    assert!(resolved_empty.project_scope().is_restricted());
    assert_eq!(
        resolved_empty.project_scope(),
        af_desk_server::approved_recall::RecallProjectScope::Projects(Vec::new())
    );

    let (auth_st, auth_body) =
        remote_http(&state, &mobile_sess, Method::GET, "/api/auth/status", None).await;
    assert_eq!(auth_st, StatusCode::OK, "auth status body: {auth_body}");
    assert_eq!(auth_body["mode"], "encrypted-remote");
    assert_eq!(auth_body["deviceId"], "phone-s2-a1");
    assert_eq!(auth_body["scope"], "mobile:standard");

    let (push_st, push_body) = remote_http(
        &state,
        &mobile_sess,
        Method::POST,
        "/api/mobile/push-token",
        Some(&json!({ "platform": "apns", "token": "apns-token-s2-a1" })),
    )
    .await;
    assert_eq!(push_st, StatusCode::OK, "push token body: {push_body}");
    assert_eq!(push_body["registered"], true);
    assert_eq!(push_body["platform"], "apns");
    assert!(
        db.list_mobile_push_tokens()
            .unwrap()
            .iter()
            .any(|tok| tok.device_id == "phone-s2-a1")
    );

    let thread_id = "thread-s2-a1".to_owned();
    let now_iso = "2027-01-03T00:00:00.000Z";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
            af_desk_db::rusqlite::params![SESSION_ID, &thread_id, now_iso],
        )?;
        conn.execute(
            "UPDATE sessions SET root_thread_id = ?1 WHERE id = ?2",
            af_desk_db::rusqlite::params![&thread_id, SESSION_ID],
        )?;
        conn.execute(
            "INSERT INTO turns (id, session_id, thread_id, status, started_at)
             VALUES ('turn-busy-s2-a1', ?1, ?2, 'running', ?3)",
            af_desk_db::rusqlite::params![SESSION_ID, &thread_id, now_iso],
        )?;
        Ok(())
    })
    .unwrap();

    let (q1_st, q1_body) = remote_http(
        &state,
        &mobile_sess,
        Method::POST,
        &format!("/api/sessions/{SESSION_ID}/messages"),
        Some(&json!({ "text": "queued-from-remote-1", "whenBusy": "queue" })),
    )
    .await;
    assert_eq!(q1_st, StatusCode::OK, "queue 1 body: {q1_body}");
    let q1_turn_id = q1_body["turnId"]
        .as_str()
        .expect("queued turnId")
        .to_owned();
    let (q1_sender, q1_held): (Option<String>, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT sender_device_id, held_state FROM turns WHERE id = ?1",
                [&q1_turn_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(q1_sender.as_deref(), Some("phone-s2-a1"));
    assert_eq!(q1_held, None);

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE turns SET status = 'completed', completed_at = ?1 WHERE id = 'turn-busy-s2-a1'",
            [now_iso],
        )?;
        conn.execute(
            "INSERT INTO turns (id, session_id, thread_id, kind, status, sender_device_id, started_at)
             VALUES ('turn-q-ready-s2-a1', ?1, ?2, 'messages', 'queued', 'phone-s2-a1', ?3)",
            af_desk_db::rusqlite::params![SESSION_ID, &thread_id, now_iso],
        )?;
        conn.execute(
            "INSERT INTO turns (id, session_id, thread_id, kind, status, sender_device_id, started_at)
             VALUES ('turn-q-downgrade-s2-a1', ?1, ?2, 'messages', 'queued', 'phone-s2-a1', ?3)",
            af_desk_db::rusqlite::params![SESSION_ID, &thread_id, now_iso],
        )?;
        Ok(())
    })
    .unwrap();
    let live_standard = state.batch2_state.live_standard_mobile_device_ids();
    let (start_outcome, _) = db
        .start_queued_session_turn_checked(
            (SESSION_ID, &thread_id, "turn-q-ready-s2-a1"),
            false,
            &live_standard,
            false,
            None,
        )
        .expect("start queued turn");
    assert_eq!(
        start_outcome,
        af_desk_db::held_queue::PreStartTurnOutcome::Ready,
        "active encrypted remote mobile queued turn must start instead of being held"
    );
    let q2_turn_id = "turn-q-downgrade-s2-a1".to_owned();

    let mut bad_headers = HeaderMap::new();
    bad_headers.insert("content-type", "text/plain".parse().unwrap());
    let bad_ct_resp = dispatch_encrypted_remote_http_request(
        Arc::clone(&state),
        mobile_sess.clone(),
        Method::POST,
        "/api/sessions".parse().unwrap(),
        bad_headers,
        Bytes::from_static(br#"{"projectId":"proj-4291"}"#),
    )
    .await
    .expect("dispatch");
    assert_eq!(bad_ct_resp.status(), StatusCode::BAD_REQUEST);

    let mut dup_headers = HeaderMap::new();
    dup_headers.append("content-type", "application/json".parse().unwrap());
    dup_headers.append("content-type", "text/plain".parse().unwrap());
    let dup_ct_resp = dispatch_encrypted_remote_http_request(
        Arc::clone(&state),
        mobile_sess.clone(),
        Method::POST,
        "/api/sessions".parse().unwrap(),
        dup_headers,
        Bytes::from_static(br#"{"projectId":"proj-4291"}"#),
    )
    .await
    .expect("dispatch");
    assert_eq!(dup_ct_resp.status(), StatusCode::BAD_REQUEST);

    let mut json_headers = HeaderMap::new();
    json_headers.insert("content-type", "application/json".parse().unwrap());
    let bad_json_resp = dispatch_encrypted_remote_http_request(
        Arc::clone(&state),
        mobile_sess.clone(),
        Method::POST,
        "/api/sessions".parse().unwrap(),
        json_headers,
        Bytes::from_static(b"not-valid-json"),
    )
    .await
    .expect("dispatch");
    assert_eq!(bad_json_resp.status(), StatusCode::BAD_REQUEST);

    {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        hub.update_device_permissions_durable(
            db,
            af_desk_db::remote_trust::UpdateRemoteDevicePermissionsInput {
                host_id: &mobile_host_id,
                device_id: "phone-s2-a1",
                permission_scope: "mobile:readonly",
                allowed_project_ids: &[PROJECT_ID.to_owned()],
                project_scope_restricted: true,
                can_approve_enrollments: false,
                actor: "owner-local",
                now_ms: now_ms(),
            },
        )
        .expect("downgrade remote phone to readonly");
    }
    let (downgrade_held_state, downgrade_held_reason): (Option<String>, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT held_state, held_reason FROM turns WHERE id = ?1",
                [&q2_turn_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(downgrade_held_state.as_deref(), Some("held"));
    assert_eq!(
        downgrade_held_reason.as_deref(),
        Some("phone_access_changed")
    );
    let device_state_after_downgrade: Option<String> = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT state FROM mobile_device_state WHERE device_id = 'phone-s2-a1'",
                    [],
                    |row| row.get(0),
                )
                .ok())
        })
        .unwrap();
    assert_ne!(
        device_state_after_downgrade.as_deref(),
        Some("revoked"),
        "temporary permission downgrade must not permanently mark mobile_device_state revoked"
    );

    {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        hub.update_device_permissions_durable(
            db,
            af_desk_db::remote_trust::UpdateRemoteDevicePermissionsInput {
                host_id: &mobile_host_id,
                device_id: "phone-s2-a1",
                permission_scope:
                    af_desk_server::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_STANDARD,
                allowed_project_ids: &[PROJECT_ID.to_owned()],
                project_scope_restricted: true,
                can_approve_enrollments: false,
                actor: "owner-local",
                now_ms: now_ms(),
            },
        )
        .expect("restore remote phone to standard");
    }
    assert!(
        state
            .batch2_state
            .live_standard_mobile_device_ids()
            .contains("phone-s2-a1")
    );
    let sender_dev = af_desk_db::held_queue::VerifiedSenderDevice {
        device_id: "phone-s2-a1".to_owned(),
        device_name: Some("phone-s2-a1".to_owned()),
    };
    let (queued_msg, _) = db
        .enqueue_session_message_with_sender(
            SESSION_ID,
            &json!({ "text": "after-restore-queue" }),
            Some("mobile:standard"),
            &[],
            Some(&sender_dev),
            None,
        )
        .expect("restored remote phone must still be allowed to enqueue messages");

    let (revoke_all_st, _) = owner_http(port, "DELETE", "/api/network/devices", None).await;
    assert_eq!(revoke_all_st, StatusCode::OK);
    let device_state_after_cds_revoke_all: Option<String> = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT state FROM mobile_device_state WHERE device_id = 'phone-s2-a1'",
                    [],
                    |row| row.get(0),
                )
                .ok())
        })
        .unwrap();
    assert_ne!(
        device_state_after_cds_revoke_all.as_deref(),
        Some("revoked"),
        "CDS DELETE /api/network/devices must not poison encrypted remote device state"
    );
    let msg_held_after_cds_revoke_all: Option<String> = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT held_state FROM queued_messages WHERE id = ?1",
                [&queued_msg.id],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(msg_held_after_cds_revoke_all, None);

    {
        let mut hub = state.encrypted_remote_hub.lock().unwrap();
        hub.revoke_device_durable(db, "phone-s2-a1", "owner-local", now_ms())
            .expect("revoke remote phone");
    }
    assert!(
        !state
            .batch2_state
            .live_standard_mobile_device_ids()
            .contains("phone-s2-a1")
    );
    assert!(
        !state
            .batch2_state
            .live_mobile_device_ids()
            .contains("phone-s2-a1")
    );
    assert!(
        !db.list_mobile_push_tokens()
            .unwrap()
            .iter()
            .any(|tok| tok.device_id == "phone-s2-a1")
    );
    let (held_state, held_reason): (Option<String>, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT held_state, held_reason FROM queued_messages WHERE id = ?1",
                [&queued_msg.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(held_state.as_deref(), Some("held"));
    assert_eq!(held_reason.as_deref(), Some("phone_access_changed"));

    let mut cluster = RemoteWorkTestCluster::setup(db, HOST_ID, PROJECT_ID, start);
    let qa_sess = cluster.qa_session.clone();
    let qa_node_id = cluster.qa_node_id.clone();
    let owner_device_id = cluster.owner_device_id.clone();
    let enabled_hub = std::mem::replace(
        &mut cluster.hub,
        af_desk_server::encrypted_remote_ingress::EncryptedRemoteSessionHub::disabled(HOST_ID, 1)
            .unwrap(),
    );
    *state.encrypted_remote_hub.lock().unwrap() = enabled_hub;

    let mut plan = make_plan(&owner_device_id, start, "plan-s2-a1");
    cluster.sign_plan(&mut plan);
    let (plan_st, _) = owner_http(
        port,
        "POST",
        "/api/remote-work/plans",
        Some(&serde_json::to_value(&plan).unwrap()),
    )
    .await;
    assert_eq!(plan_st, StatusCode::CREATED);

    let mut qa_caps = SignedWorkerCapabilities {
        worker_node_id: qa_node_id.clone(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![
            WorkerCapabilityTag::Macos,
            WorkerCapabilityTag::IosSimulator,
        ],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(120_000),
        signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
    };
    cluster.sign_qa_caps(&mut qa_caps);
    let (cap_st, _) = remote_http(
        &state,
        &qa_sess,
        Method::POST,
        "/api/qa-node/capabilities",
        Some(&serde_json::to_value(&qa_caps).unwrap()),
    )
    .await;
    assert_eq!(cap_st, StatusCode::OK);

    let mut lease = make_lease(LeaseSpec {
        lease_id: "lease-s2-a1-expired",
        target_node_id: &qa_node_id,
        request_id: "req-s2-a1",
        platform: "ios",
        attempt: 1,
        plan_id: "plan-s2-a1",
        slice_id: "slice-a1",
        executor: FixedMacExecutor::IosSimulatorQa,
        issued_at_ms: start.saturating_sub(1_000),
        expires_at_ms: start.saturating_add(60_000),
    });
    cluster.sign_lease(&mut lease);
    let (lease_st, lease_body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases",
        Some(&json!({
            "projectId": PROJECT_ID,
            "sessionId": SESSION_ID,
            "plan": plan,
            "lease": lease,
            "ownedPaths": ["mobile/ios/**"],
            "requiredCapabilities": ["macos", "ios_simulator"],
        })),
    )
    .await;
    assert_eq!(lease_st, StatusCode::CREATED, "lease body: {lease_body}");

    db.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE remote_work_leases SET issued_at_ms = 1, expires_at_ms = 2 WHERE host_id = ?1 AND lease_id = 'lease-s2-a1-expired'",
            [HOST_ID],
        )?)
    })
    .unwrap();

    let (status_code, status_body) = owner_http(port, "GET", "/api/remote-work/status", None).await;
    assert_eq!(status_code, StatusCode::OK, "status body: {status_body}");
    assert_eq!(status_body["leaseCounts"]["total"], 1);
    assert_eq!(status_body["leaseCounts"]["active"], 1);
    assert_eq!(status_body["leaseCounts"]["queued"], 0);
    assert_eq!(
        db.get_remote_work_lease(HOST_ID, "lease-s2-a1-expired")
            .unwrap()
            .unwrap()
            .state,
        "leased",
        "GET /api/remote-work/status must stay read-only and not mutate expired leases"
    );

    let (sweep_st, sweep_body) = owner_http(
        port,
        "POST",
        "/api/remote-work/leases/sweep",
        Some(&json!({})),
    )
    .await;
    assert_eq!(sweep_st, StatusCode::OK, "sweep body: {sweep_body}");
    assert_eq!(sweep_body["requeued"], 1);

    let (status_after_st, status_after_body) =
        owner_http(port, "GET", "/api/remote-work/status", None).await;
    assert_eq!(status_after_st, StatusCode::OK);
    assert_eq!(status_after_body["leaseCounts"]["total"], 1);
    assert_eq!(status_after_body["leaseCounts"]["active"], 0);
    assert_eq!(status_after_body["leaseCounts"]["queued"], 1);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn encode_hex_e2e(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn decode_hex_e2e(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[tokio::test]
async fn issue_5347_s2_a3_real_server_and_real_relay_streaming_ws_sse_resume_and_mode_watch() {
    use std::collections::{BTreeSet, HashMap};

    use af_desk_server::encrypted_remote_ingress::{
        HostPin, HostRelaySigningKey, IdentityKeypair, NoiseInitiator,
        REMOTE_SCOPE_MOBILE_READONLY, RemoteIdentityPublicKey, RemoteNoiseStaticKeypair,
        RemoteRekeyPolicy, RemoteRelayConnectionState, RemoteResumeOkExpectation,
        remote_auth_signing_transcript, remote_resume_signing_transcript,
    };
    use af_desk_server::remote_relay_egress::{
        RELAY_HOST_WS_PATH, RemoteRelayAuthMode, RemoteRelayEgressConfig, SEOUL_REGION,
    };
    use af_protocol::{
        ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_CHALLENGE_LEN,
        REMOTE_INNER_CHUNK_MAX_BYTES, REMOTE_PROTOCOL_NAME, REMOTE_PROTOCOL_VERSION,
        REMOTE_SESSION_ID_LEN, RedactedArray, RemoteAuthPayload, RemoteFrameKind,
        RemoteResumePayload, RemoteRole,
    };
    use af_remote_relay::{
        ClientTicket, RelayConfig, RelayServer, SecretBytes, client_ticket_message,
    };
    use futures_util::{SinkExt, StreamExt};
    use http::header::HeaderValue;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let (root, server) = spawn_isolated_server("s2-a3-real-relay").await;
    let state = server.state();
    let db = state.db.as_ref().expect("server db");
    let start_ms = now_ms();

    let created_bot = db
        .create_bot(&json!({
            "name": "Bot S2A3 Real E2E",
            "role": "ops",
            "providerKind": "claude",
        }))
        .expect("create bot");
    let bot_id = created_bot["botId"].as_str().expect("botId").to_owned();
    let big_name = "s".repeat(5 * 1024 * 1024 + 128 * 1024);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET display_name = ?1 WHERE bot_id = ?2",
            [big_name.as_str(), bot_id.as_str()],
        )?;
        Ok(())
    })
    .expect("seed >5MiB bot payload");

    let signing_key = HostRelaySigningKey::ed25519_seed([0x53u8; 32]);
    let pubkey = signing_key.ed25519_public_key_bytes().unwrap();
    let ticket_secret = [0x61u8; 32];
    let mut allowlist = HashMap::new();
    allowlist.insert(HOST_ID.to_owned(), pubkey);
    let mut relay_cfg =
        RelayConfig::with_ed25519_allowlist("127.0.0.1:0".parse().unwrap(), allowlist);
    relay_cfg.client_ticket_secret = Some(SecretBytes::new(ticket_secret.to_vec()));
    let relay = RelayServer::start(relay_cfg)
        .await
        .expect("start real relay");
    let relay_addr = relay.local_addr();

    let host_noise = Arc::new(RemoteNoiseStaticKeypair::generate().unwrap());
    let host_identity = IdentityKeypair::generate().unwrap();
    let device_noise = RemoteNoiseStaticKeypair::generate().unwrap();
    let device_identity = IdentityKeypair::generate().unwrap();

    db.ensure_remote_host_identity(
        HOST_ID,
        1,
        Some(host_identity.public_key().as_bytes()),
        Some(host_noise.public_key()),
        start_ms,
    )
    .expect("host identity");
    let device_record = ApprovedDeviceRecord {
        device_id: "dev-s2a3-e2e".to_owned(),
        device_key_epoch: 1,
        device_identity_pubkey: RedactedArray(*device_identity.public_key().as_bytes()),
        device_noise_pubkey: RedactedArray(*device_noise.public_key()),
        key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
        permission_scope: REMOTE_SCOPE_MOBILE_READONLY.to_owned(),
        can_approve_enrollments: false,
        project_scope_restricted: false,
        allowed_project_ids: Vec::new(),
        approved_by: "qr:s2a3-e2e".to_owned(),
        approved_at_ms: start_ms.saturating_sub(1_000),
        expires_at_ms: None,
        revoked_at_ms: None,
    };
    db.upsert_approved_remote_device(HOST_ID, &device_record, start_ms)
        .expect("upsert approved device");

    let key_file = root.join("relay.key");
    let noise_file = root.join("noise.key");
    fs::write(&key_file, "dummy").unwrap();
    fs::write(&noise_file, "dummy").unwrap();
    let mut allowed_hosts = BTreeSet::new();
    allowed_hosts.insert(relay_addr.to_string());
    let egress_cfg = RemoteRelayEgressConfig {
        enabled: true,
        url: format!("ws://{relay_addr}{RELAY_HOST_WS_PATH}"),
        allowed_hosts,
        host_id: HOST_ID.to_owned(),
        auth_mode: RemoteRelayAuthMode::Ed25519,
        key_file,
        noise_key_file: noise_file,
        host_key_epoch: 1,
        kr_only: true,
        region: Some(SEOUL_REGION.to_owned()),
        reconnect_initial: Duration::from_millis(50),
        reconnect_max: Duration::from_millis(200),
        max_routes: 16,
    };
    let rekey_policy = RemoteRekeyPolicy {
        max_messages: 12,
        max_bytes: 2 * 1024 * 1024,
        max_age_secs: 3600,
    };
    state.remote_relay_egress.configure_for_test_with_options(
        egress_cfg,
        signing_key,
        Arc::clone(&host_noise),
        None,
        Duration::from_secs(15),
        rekey_policy,
    );
    state.remote_relay_egress.start(&state);

    let conn_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < conn_deadline {
        if state.remote_relay_egress.status().state == RemoteRelayConnectionState::Connected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        state.remote_relay_egress.status().state,
        RemoteRelayConnectionState::Connected
    );

    let connect_client_ws = |jti: &str, conn_id: &str| {
        let jti = jti.to_owned();
        let conn_id = conn_id.to_owned();
        async move {
            let mut req = format!("ws://{relay_addr}/v1/relay/client")
                .into_client_request()
                .unwrap();
            req.headers_mut().insert(
                http::header::SEC_WEBSOCKET_PROTOCOL,
                HeaderValue::from_static(REMOTE_PROTOCOL_NAME),
            );
            let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
            let _ = ws.next().await.unwrap().unwrap();
            let exp = (now_ms() / 1_000) + 30;
            let tmsg = client_ticket_message(HOST_ID, "slot-s2a3", &jti, exp);
            let mac = encode_hex_e2e(
                &HostRelaySigningKey::hmac(ticket_secret.to_vec())
                    .unwrap()
                    .sign_host_proof(&tmsg)
                    .unwrap(),
            );
            let hello = json!({
                "hostId": HOST_ID,
                "sessionSlot": "slot-s2a3",
                "clientConnId": conn_id,
                "ticket": ClientTicket {
                    host_id: HOST_ID.to_owned(),
                    session_slot: "slot-s2a3".to_owned(),
                    jti,
                    expires_at_unix_secs: exp,
                    mac,
                },
            });
            ws.send(Message::Text(hello.to_string().into()))
                .await
                .unwrap();
            let auth_ok_raw = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let auth_ok: Value = serde_json::from_str(&auth_ok_raw).unwrap();
            assert_eq!(auth_ok["status"], "ok");
            ws
        }
    };

    let host_pin = HostPin::new(
        HOST_ID.to_owned(),
        1,
        RemoteIdentityPublicKey::from_bytes(host_identity.public_key().as_bytes()).unwrap(),
        *host_noise.public_key(),
    )
    .unwrap();

    let mut ws1 = connect_client_ws("jti-s2a3-1", "c1").await;
    let mut init1 = NoiseInitiator::new(&device_noise, host_pin.clone()).unwrap();
    ws1.send(Message::Binary(init1.write_msg1().unwrap().into()))
        .await
        .unwrap();
    let reply1_raw = ws1.next().await.unwrap().unwrap().into_data();
    let reply1: Value = serde_json::from_slice(&reply1_raw).unwrap();
    let sid1: [u8; REMOTE_SESSION_ID_LEN] =
        decode_hex_e2e(reply1["sessionIdHex"].as_str().unwrap())
            .try_into()
            .unwrap();
    let chal1: [u8; REMOTE_CHALLENGE_LEN] =
        decode_hex_e2e(reply1["challengeHex"].as_str().unwrap())
            .try_into()
            .unwrap();
    let now_s = now_ms() / 1_000;
    let (mut unauth1, hs_hash1) = init1
        .read_msg2(
            &decode_hex_e2e(reply1["msg2Hex"].as_str().unwrap()),
            sid1,
            1,
            now_s,
            rekey_policy,
        )
        .unwrap();
    let mut auth = RemoteAuthPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: HOST_ID.to_owned(),
        host_key_epoch: 1,
        device_id: "dev-s2a3-e2e".to_owned(),
        device_key_epoch: 1,
        noise_handshake_hash: RedactedArray(hs_hash1),
        connection_id: reply1["connectionId"].as_str().unwrap().to_owned(),
        session_generation: reply1["nextSessionGeneration"].as_u64().unwrap(),
        challenge: RedactedArray(chal1),
        expires_at_ms: now_ms() + 30_000,
        signature: RedactedBytes(Vec::new()),
    };
    let auth_tx = remote_auth_signing_transcript(&auth).unwrap();
    auth.signature = RedactedBytes(device_identity.sign(&auth_tx).unwrap().to_vec());
    let enc_auth = unauth1
        .encrypt_control_frame(RemoteFrameKind::Auth, &auth.encode().unwrap(), now_s)
        .unwrap();
    ws1.send(Message::Binary(enc_auth.into())).await.unwrap();
    let ok1_ct = ws1.next().await.unwrap().unwrap().into_data();
    let (mut client1, verified_auth_ok) = unauth1
        .complete_initiator_auth_ok(&ok1_ct, HOST_ID, 1, "dev-s2a3-e2e", 1)
        .unwrap();
    let ticket1 = verified_auth_ok
        .payload()
        .resumption_ticket
        .clone()
        .expect("AuthOk ticket");

    let mut client_frames_sent = 0u64;
    let mut server_frames_received = 0u64;

    for sid in 1u32..=5 {
        let (rk1, open_ct) = client1
            .encrypt_frame_auto_rekey(
                RemoteFrameKind::HttpOpen,
                0,
                sid,
                br#"{"method":"GET","target":"/api/health","headers":[]}"#,
                now_ms() / 1_000,
            )
            .unwrap();
        if let Some(rk) = rk1 {
            ws1.send(Message::Binary(rk.into())).await.unwrap();
        }
        ws1.send(Message::Binary(open_ct.into())).await.unwrap();
        client_frames_sent += 1;
        let (rk2, end_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::End, 0, sid, &[], now_ms() / 1_000)
            .unwrap();
        if let Some(rk) = rk2 {
            ws1.send(Message::Binary(rk.into())).await.unwrap();
        }
        ws1.send(Message::Binary(end_ct.into())).await.unwrap();
        client_frames_sent += 1;
        let mut saw_resp = false;
        let mut saw_end = false;
        while !(saw_resp && saw_end) {
            let ct = tokio::time::timeout(Duration::from_secs(3), ws1.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .into_data();
            let frame = client1.decrypt_frame(&ct).unwrap();
            if frame.header.kind != RemoteFrameKind::Rekey {
                server_frames_received += 1;
            }
            match frame.header.kind {
                RemoteFrameKind::HttpResponse if frame.header.stream_id == sid => saw_resp = true,
                RemoteFrameKind::End if frame.header.stream_id == sid => saw_end = true,
                RemoteFrameKind::Error if frame.header.stream_id == sid => {
                    panic!(
                        "unexpected GET+End error: {}",
                        String::from_utf8_lossy(&frame.payload)
                    );
                }
                _ => {}
            }
        }
    }

    let big_open = serde_json::to_vec(&json!({
        "method": "GET",
        "target": format!("/api/bots/{bot_id}"),
        "headers": [],
    }))
    .unwrap();
    let (rk_b1, b_open_ct) = client1
        .encrypt_frame_auto_rekey(
            RemoteFrameKind::HttpOpen,
            0,
            20,
            &big_open,
            now_ms() / 1_000,
        )
        .unwrap();
    if let Some(rk) = rk_b1 {
        ws1.send(Message::Binary(rk.into())).await.unwrap();
    }
    ws1.send(Message::Binary(b_open_ct.into())).await.unwrap();
    client_frames_sent += 1;
    let (rk_b2, b_end_ct) = client1
        .encrypt_frame_auto_rekey(RemoteFrameKind::End, 0, 20, &[], now_ms() / 1_000)
        .unwrap();
    if let Some(rk) = rk_b2 {
        ws1.send(Message::Binary(rk.into())).await.unwrap();
    }
    ws1.send(Message::Binary(b_end_ct.into())).await.unwrap();
    client_frames_sent += 1;
    let mut big_total = 0usize;
    let mut saw_host_rekey = false;
    loop {
        let ct = tokio::time::timeout(Duration::from_secs(10), ws1.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let frame = client1.decrypt_frame(&ct).unwrap();
        if frame.header.kind != RemoteFrameKind::Rekey {
            server_frames_received += 1;
        }
        match frame.header.kind {
            RemoteFrameKind::Rekey => saw_host_rekey = true,
            RemoteFrameKind::HttpDataResponse if frame.header.stream_id == 20 => {
                big_total += frame.payload.len();
            }
            RemoteFrameKind::End if frame.header.stream_id == 20 => break,
            RemoteFrameKind::Error if frame.header.stream_id == 20 => {
                panic!(
                    "unexpected >5MiB error: {}",
                    String::from_utf8_lossy(&frame.payload)
                );
            }
            _ => {}
        }
    }
    assert!(big_total > 5 * 1024 * 1024);
    assert!(saw_host_rekey);

    let (rk_ws, ws_open_ct) = client1
        .encrypt_frame_auto_rekey(
            RemoteFrameKind::WsOpen,
            0,
            30,
            br#"{"target":"/ws","headers":[],"fromSeq":0}"#,
            now_ms() / 1_000,
        )
        .unwrap();
    if let Some(rk) = rk_ws {
        ws1.send(Message::Binary(rk.into())).await.unwrap();
    }
    ws1.send(Message::Binary(ws_open_ct.into())).await.unwrap();
    client_frames_sent += 1;
    loop {
        let ct = tokio::time::timeout(Duration::from_secs(3), ws1.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let frame = client1.decrypt_frame(&ct).unwrap();
        if frame.header.kind != RemoteFrameKind::Rekey {
            server_frames_received += 1;
        }
        if frame.header.kind == RemoteFrameKind::WsAccept && frame.header.stream_id == 30 {
            break;
        }
    }
    let multi_utf8 = format!(r#"{{"type":"ping","text":"{}"}}"#, "가".repeat(6000));
    let mut off = 0usize;
    let mb = multi_utf8.as_bytes();
    while off < mb.len() {
        let end = (off + REMOTE_INNER_CHUNK_MAX_BYTES).min(mb.len());
        let flags = u16::from(end < mb.len());
        let (rk, ct) = client1
            .encrypt_frame_auto_rekey(
                RemoteFrameKind::WsText,
                flags,
                30,
                &mb[off..end],
                now_ms() / 1_000,
            )
            .unwrap();
        if let Some(r) = rk {
            ws1.send(Message::Binary(r.into())).await.unwrap();
        }
        ws1.send(Message::Binary(ct.into())).await.unwrap();
        client_frames_sent += 1;
        off = end;
    }
    let (rk_ws_sync, ws_sync_ct) = client1
        .encrypt_frame_auto_rekey(RemoteFrameKind::Ping, 0, 0, b"ws-ok", now_ms() / 1_000)
        .unwrap();
    if let Some(r) = rk_ws_sync {
        ws1.send(Message::Binary(r.into())).await.unwrap();
    }
    ws1.send(Message::Binary(ws_sync_ct.into())).await.unwrap();
    client_frames_sent += 1;
    loop {
        let ct = tokio::time::timeout(Duration::from_secs(3), ws1.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let frame = client1.decrypt_frame(&ct).unwrap();
        if frame.header.kind != RemoteFrameKind::Rekey {
            server_frames_received += 1;
        }
        match frame.header.kind {
            RemoteFrameKind::Error if frame.header.stream_id == 30 => {
                panic!(
                    "fragmented UTF-8 WsText must not error: {}",
                    String::from_utf8_lossy(&frame.payload)
                );
            }
            RemoteFrameKind::Pong if frame.payload == b"ws-ok" => break,
            _ => {}
        }
    }
    let (rk_wc, wc_ct) = client1
        .encrypt_frame_auto_rekey(RemoteFrameKind::WsClose, 0, 30, &[], now_ms() / 1_000)
        .unwrap();
    if let Some(r) = rk_wc {
        ws1.send(Message::Binary(r.into())).await.unwrap();
    }
    ws1.send(Message::Binary(wc_ct.into())).await.unwrap();
    client_frames_sent += 1;

    let sse_open = serde_json::to_vec(&json!({
        "target": format!("/api/bots/{bot_id}/computer/stream?once=1"),
        "headers": [],
        "lastEventId": "g:0",
    }))
    .unwrap();
    let (rk_s1, s_open_ct) = client1
        .encrypt_frame_auto_rekey(RemoteFrameKind::SseOpen, 0, 40, &sse_open, now_ms() / 1_000)
        .unwrap();
    if let Some(r) = rk_s1 {
        ws1.send(Message::Binary(r.into())).await.unwrap();
    }
    ws1.send(Message::Binary(s_open_ct.into())).await.unwrap();
    client_frames_sent += 1;
    let (rk_s2, s_end_ct) = client1
        .encrypt_frame_auto_rekey(RemoteFrameKind::End, 0, 40, &[], now_ms() / 1_000)
        .unwrap();
    if let Some(r) = rk_s2 {
        ws1.send(Message::Binary(r.into())).await.unwrap();
    }
    ws1.send(Message::Binary(s_end_ct.into())).await.unwrap();
    client_frames_sent += 1;
    let mut saw_sse_data = false;
    loop {
        let ct = tokio::time::timeout(Duration::from_secs(3), ws1.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let frame = client1.decrypt_frame(&ct).unwrap();
        if frame.header.kind != RemoteFrameKind::Rekey {
            server_frames_received += 1;
        }
        match frame.header.kind {
            RemoteFrameKind::SseData if frame.header.stream_id == 40 => saw_sse_data = true,
            RemoteFrameKind::End if frame.header.stream_id == 40 => break,
            RemoteFrameKind::Error
                if frame.header.stream_id == 30 || frame.header.stream_id == 40 =>
            {
                panic!(
                    "unexpected stream error: {}",
                    String::from_utf8_lossy(&frame.payload)
                );
            }
            _ => {}
        }
    }
    assert!(saw_sse_data);

    let (rk_fin, fin_ct) = client1
        .encrypt_frame_auto_rekey(
            RemoteFrameKind::Ping,
            0,
            0,
            b"cursor-sync",
            now_ms() / 1_000,
        )
        .unwrap();
    if let Some(r) = rk_fin {
        ws1.send(Message::Binary(r.into())).await.unwrap();
    }
    ws1.send(Message::Binary(fin_ct.into())).await.unwrap();
    client_frames_sent += 1;
    loop {
        let ct = tokio::time::timeout(Duration::from_secs(3), ws1.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let frame = client1.decrypt_frame(&ct).unwrap();
        if frame.header.kind != RemoteFrameKind::Rekey {
            server_frames_received += 1;
        }
        if frame.header.kind == RemoteFrameKind::Pong && frame.payload == b"cursor-sync" {
            break;
        }
    }

    let cursor = state
        .encrypted_remote_hub
        .lock()
        .unwrap()
        .device_cursor("dev-s2a3-e2e");
    assert_eq!(client_frames_sent, cursor.client_seq);
    assert_eq!(server_frames_received, cursor.server_seq);
    let mut ws2 = connect_client_ws("jti-s2a3-2", "c2").await;
    let mut init2 = NoiseInitiator::new(&device_noise, host_pin.clone()).unwrap();
    ws2.send(Message::Binary(init2.write_msg1().unwrap().into()))
        .await
        .unwrap();
    let reply2_raw = ws2.next().await.unwrap().unwrap().into_data();
    let reply2: Value = serde_json::from_slice(&reply2_raw).unwrap();
    let sid2: [u8; REMOTE_SESSION_ID_LEN] =
        decode_hex_e2e(reply2["sessionIdHex"].as_str().unwrap())
            .try_into()
            .unwrap();
    let (mut unauth2, hs_hash2) = init2
        .read_msg2(
            &decode_hex_e2e(reply2["msg2Hex"].as_str().unwrap()),
            sid2,
            1,
            now_ms() / 1_000,
            rekey_policy,
        )
        .unwrap();
    let mut resume_payload = RemoteResumePayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: HOST_ID.to_owned(),
        host_key_epoch: 1,
        device_id: "dev-s2a3-e2e".to_owned(),
        device_key_epoch: 1,
        permission_epoch: 1,
        role: RemoteRole::MobileReadonly,
        ticket: ticket1.clone(),
        last_client_seq: cursor.client_seq,
        last_server_seq: cursor.server_seq,
        noise_handshake_hash: RedactedArray(hs_hash2),
        signature: RedactedBytes(Vec::new()),
    };
    let r_tx = remote_resume_signing_transcript(&resume_payload).unwrap();
    resume_payload.signature = RedactedBytes(device_identity.sign(&r_tx).unwrap().to_vec());
    let enc_resume = unauth2
        .encrypt_control_frame(
            RemoteFrameKind::Resume,
            &resume_payload.encode().unwrap(),
            now_ms() / 1_000,
        )
        .unwrap();
    ws2.send(Message::Binary(enc_resume.into())).await.unwrap();
    let ok2_ct = tokio::time::timeout(Duration::from_secs(3), ws2.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_data();
    let (_client2, verified_resume_ok) = unauth2
        .complete_initiator_resume_ok(
            &ok2_ct,
            &RemoteResumeOkExpectation {
                host_id: HOST_ID,
                host_key_epoch: 1,
                device_id: "dev-s2a3-e2e",
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileReadonly,
            },
        )
        .unwrap();
    assert!(!verified_resume_ok.payload().resync_required);
    assert_eq!(
        verified_resume_ok.payload().acked_client_seq,
        cursor.client_seq
    );
    assert_eq!(verified_resume_ok.payload().server_seq, cursor.server_seq);
    assert_ne!(
        verified_resume_ok.payload().next_ticket.ticket_id,
        ticket1.ticket_id
    );

    let mut ws3 = connect_client_ws("jti-s2a3-3", "c3").await;
    let mut init3 = NoiseInitiator::new(&device_noise, host_pin).unwrap();
    ws3.send(Message::Binary(init3.write_msg1().unwrap().into()))
        .await
        .unwrap();
    let reply3_raw = ws3.next().await.unwrap().unwrap().into_data();
    let reply3: Value = serde_json::from_slice(&reply3_raw).unwrap();
    let sid3: [u8; REMOTE_SESSION_ID_LEN] =
        decode_hex_e2e(reply3["sessionIdHex"].as_str().unwrap())
            .try_into()
            .unwrap();
    let (mut unauth3, hs_hash3) = init3
        .read_msg2(
            &decode_hex_e2e(reply3["msg2Hex"].as_str().unwrap()),
            sid3,
            1,
            now_ms() / 1_000,
            rekey_policy,
        )
        .unwrap();
    let mut replay_payload = RemoteResumePayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: HOST_ID.to_owned(),
        host_key_epoch: 1,
        device_id: "dev-s2a3-e2e".to_owned(),
        device_key_epoch: 1,
        permission_epoch: 1,
        role: RemoteRole::MobileReadonly,
        ticket: ticket1,
        last_client_seq: cursor.client_seq,
        last_server_seq: cursor.server_seq,
        noise_handshake_hash: RedactedArray(hs_hash3),
        signature: RedactedBytes(Vec::new()),
    };
    let r3_tx = remote_resume_signing_transcript(&replay_payload).unwrap();
    replay_payload.signature = RedactedBytes(device_identity.sign(&r3_tx).unwrap().to_vec());
    let enc_replay = unauth3
        .encrypt_control_frame(
            RemoteFrameKind::Resume,
            &replay_payload.encode().unwrap(),
            now_ms() / 1_000,
        )
        .unwrap();
    ws3.send(Message::Binary(enc_replay.into())).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(300), ws3.next())
            .await
            .is_err()
    );

    state.host_state.mark_resumed(HostMode::Quarantine);
    let q_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < q_deadline {
        if state.remote_relay_egress.status().state == RemoteRelayConnectionState::BlockedHostMode {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        state.remote_relay_egress.status().state,
        RemoteRelayConnectionState::BlockedHostMode
    );

    let _ = ws1.close(None).await;
    let _ = ws2.close(None).await;
    let _ = ws3.close(None).await;
    state.remote_relay_egress.shutdown().await;
    relay.shutdown().await;
    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
