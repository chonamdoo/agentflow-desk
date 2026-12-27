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
        "af-desk-qa-node-room-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_json_with_token(
    port: u16,
    method: &str,
    path: &str,
    token: &str,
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
        .header("authorization", format!("Bearer {token}"));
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

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    send_json_with_token(port, method, path, TEST_TOKEN, body).await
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
        version: "0.7.10-qa-core".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-qa-core".to_string(),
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

#[tokio::test]
async fn qa_node_lease_expiry_and_six_link_binding_http_e2e() {
    let (root, port, state, task) = spawn_test_server("leases").await;
    let repo_path = root.join("repo");

    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_path.display().to_string(), "name": "QaLeaseProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, nodes_before) = send_json(port, "GET", "/api/qa/nodes", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(nodes_before["anyOnline"], false);

    let (st, reg) = send_json(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&json!({
            "nodeId": "mac-qa-1",
            "sessionId": "qa-sess-1",
            "label": "namdoo-mbp",
            "platforms": ["android", "ios"],
            "simulators": [
                { "platform": "android", "udidOrAvd": "mac-android-1" },
                { "platform": "ios", "udidOrAvd": "mac-ios-1" }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reg["online"], true);

    let (st, hb_node) = send_json(
        port,
        "POST",
        "/api/qa-node/heartbeat",
        Some(&json!({ "nodeId": "mac-qa-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hb_node["online"], true);

    let (st, nodes_after) = send_json(port, "GET", "/api/qa/nodes", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(nodes_after["anyOnline"], true);
    assert_eq!(nodes_after["nodes"][0]["label"], "namdoo-mbp");

    let (st, req) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "requestId": "req-http-1",
            "projectId": pid,
            "afRun": "run-http-1",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "botId": "bot-chief",
            "botNote": "Verify pairing flow"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(req["nodeOnline"], true);
    assert_eq!(req["participants"], json!(["bot-chief"]));
    assert_eq!(req["requestedByBotId"], "bot-chief");
    assert_eq!(req["botNote"], "Verify pairing flow");
    assert_eq!(req["isAfRunDone"], false);

    let (st, claim_draft) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&json!({ "nodeId": "mac-qa-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(claim_draft["job"].is_null());

    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa/requests/req-http-1/approve",
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, claimed) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&json!({ "nodeId": "mac-qa-1", "platforms": ["android"], "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let lease_id = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    assert_eq!(claimed["job"]["platform"], "android");

    let (st, started) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-http-1/android/1/started",
        Some(&json!({ "leaseId": lease_id, "nodeId": "mac-qa-1", "leaseTtlMs": 15 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(started["state"], "running");

    tokio::time::sleep(std::time::Duration::from_millis(35)).await;

    let (st, after_expiry) = send_json(port, "GET", "/api/qa/requests/req-http-1", None).await;
    assert_eq!(st, StatusCode::OK);
    let android_att = after_expiry["attempts"]
        .as_array()
        .expect("attempts")
        .iter()
        .find(|a| a["platform"] == "android")
        .expect("android attempt");
    assert_eq!(android_att["state"], "unknown");
    assert_eq!(android_att["verdict"], "unknown");

    let sha_a = "c".repeat(64);
    let (st, expired_rep) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-http-1/android/1/report",
        Some(&json!({
            "leaseId": lease_id,
            "nodeId": "mac-qa-1",
            "deviceId": "mac-android-1",
            "devices": [{ "id": "mac-android-1", "platform": "android" }],
            "verdict": "PASS",
            "builtCommitSha": "7c1e4d9",
            "checkoutSha": "7c1e4d9",
            "artifactSha256": sha_a,
            "installedSha256": sha_a,
            "appQaRunId": "dq-req-http-1-android-1",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "mac-android-1" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "mac-android-1" }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{expired_rep}");
    assert_eq!(expired_rep["error"]["code"], "stale_lease");

    let (st, ios_claim) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&json!({ "nodeId": "mac-qa-1", "platforms": ["ios"], "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ios_lease = ios_claim["job"]["leaseId"]
        .as_str()
        .expect("ios lease")
        .to_string();

    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-http-1/ios/1/started",
        Some(&json!({ "leaseId": ios_lease, "nodeId": "mac-qa-1", "deviceId": "mac-ios-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, ios_hb) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-http-1/ios/1/heartbeat",
        Some(&json!({ "leaseId": ios_lease, "nodeId": "mac-qa-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ios_hb["ok"], true);

    qa_evidence::upload_qa_evidence(port, TEST_TOKEN, "req-http-1", "ios", 1).await;
    let (st, ios_pass) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-http-1/ios/1/report",
        Some(&json!({
            "leaseId": ios_lease,
            "nodeId": "mac-qa-1",
            "deviceId": "mac-ios-1",
            "devices": [{ "id": "mac-ios-1", "platform": "ios" }],
            "verdict": "PASS",
            "builtCommitSha": "7c1e4d9",
            "checkoutSha": "7c1e4d9",
            "artifactSha256": sha_a,
            "installedSha256": sha_a,
            "appQaRunId": "dq-req-http-1-ios-1",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "mac-ios-1" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "mac-ios-1" }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ios_pass["verdict"], "PASS");
    assert!(ios_pass["reasonCode"].is_null());
    assert_eq!(ios_pass["bindingChain"]["matched"], true);

    task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_grouping_discard_and_bounded_rooms_http_e2e() {
    let (root, port, state, task) = spawn_test_server("rooms-dedup").await;
    let repo_path = root.join("repo");

    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_path.display().to_string(), "name": "RoomQaProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, pair_code) = send_json(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(&json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, exch) = send_json(
        port,
        "POST",
        "/api/auth/pair/exchange",
        Some(&json!({ "code": pair_code["code"], "deviceName": "ReadonlyPhone" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ro_token = exch["sessionToken"].as_str().expect("ro token").to_string();

    for n in 1..=8 {
        let id = format!("bot-{n}");
        let (st, bot) = send_json(
            port,
            "POST",
            "/api/bots",
            Some(&json!({
                "botId":id, "slug":id, "displayName":id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
    }

    let (st, pipe_room) = send_json(
        port,
        "POST",
        "/api/rooms",
        Some(&json!({
            "roomId": "room-ship-142",
            "name": "#ship-142",
            "mode": "pipeline",
            "members": ["bot-1", "bot-2", "bot-3", "bot-4", "bot-5", "bot-6", "bot-7", "bot-8"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(pipe_room["maxHops"], 6);
    assert_eq!(pipe_room["turnSeq"], 0);

    let (st, req1) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "requestId": "dq-7f31",
            "projectId": pid,
            "afRun": "run_91c4",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "botId": "bot-1",
            "roomId": "room-ship-142"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(req1["participants"], json!(["bot-1"]));

    let (st, grouped) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "projectId": pid,
            "afRun": "run_91c4",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["ios", "android"],
            "botId": "bot-2",
            "roomId": "room-ship-142"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(grouped["grouped"], true);
    assert_eq!(grouped["request"]["requestId"], "dq-7f31");
    assert_eq!(
        grouped["request"]["participants"],
        json!(["bot-1", "bot-2"])
    );

    let (st, mismatch) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "projectId": pid,
            "afRun": "run_91c4",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"],
            "botId": "bot-3"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(mismatch["error"]["code"], "qa_request_spec_mismatch");

    let (st, ro_discard) = send_json_with_token(
        port,
        "POST",
        "/api/qa/requests/dq-7f31/discard",
        &ro_token,
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(ro_discard["error"]["code"], "forbidden");

    let (st, discarded) = send_json(
        port,
        "POST",
        "/api/qa/requests/dq-7f31/discard",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(discarded["state"], "closed");
    assert!(discarded["discardedAt"].as_str().is_some());

    let (st, discard_non_draft) = send_json(
        port,
        "POST",
        "/api/qa/requests/dq-7f31/discard",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(discard_non_draft["error"]["code"], "qa_request_not_draft");

    let (st, room_after_qa) = send_json(port, "GET", "/api/rooms/room-ship-142", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(room_after_qa["hops"], 0);
    assert_eq!(room_after_qa["turnSeq"], 0);
    assert_eq!(room_after_qa["inRoomHandoff"], false);

    let (st, cas_err) = send_json(
        port,
        "POST",
        "/api/rooms/room-ship-142/advance",
        Some(&json!({ "turnSeq": 42 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(cas_err["error"]["code"], "turn_seq_conflict");

    for hop in 0..6 {
        let (st, adv) = send_json(
            port,
            "POST",
            "/api/rooms/room-ship-142/advance",
            Some(&json!({ "turnSeq": hop, "content": format!("hop {hop}") })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(adv["hops"], hop + 1);
        assert_eq!(adv["inRoomHandoff"], true);
    }

    let (st, halted) = send_json(
        port,
        "POST",
        "/api/rooms/room-ship-142/advance",
        Some(&json!({ "turnSeq": 6, "content": "hop 7 exceeds max" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(halted["state"], "HALTED_LOOP");
    assert_eq!(halted["hops"], 6);

    let (st, standup) = send_json(
        port,
        "POST",
        "/api/rooms",
        Some(&json!({
            "roomId": "room-weekly",
            "name": "주간 리뷰",
            "mode": "standup",
            "members": ["bot-1", "bot-2", "bot-3"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(standup["standupNextIndex"], 0);

    for idx in 0..3 {
        let (st, step) = send_json(
            port,
            "POST",
            "/api/rooms/room-weekly/advance",
            Some(&json!({ "turnSeq": idx, "content": format!("update {idx}") })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(step["hops"], 0);
        assert_eq!(step["inRoomHandoff"], false);
        assert_eq!(step["standupNextIndex"], idx + 1);
        if idx == 2 {
            assert_eq!(step["state"], "COMPLETED");
        } else {
            assert_eq!(step["state"], "TURN_ACTIVE");
        }
    }

    let (st, halt_room) = send_json(
        port,
        "POST",
        "/api/rooms",
        Some(&json!({ "roomId": "room-manual-halt", "name": "Manual", "mode": "pipeline", "members": ["bot-1"] })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(halt_room["turnSeq"], 0);

    let (st, halted_manual) = send_json(
        port,
        "POST",
        "/api/rooms/room-manual-halt/halt",
        Some(&json!({ "turnSeq": 0, "reason": "owner_stopped" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(halted_manual["state"], "HALTED_LOOP");

    let (st, archived) = send_json(
        port,
        "POST",
        "/api/rooms/room-weekly/archive",
        Some(&json!({ "turnSeq": 3 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(archived["state"], "ARCHIVED");

    let (st, rooms_list) = send_json(port, "GET", "/api/rooms", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        !rooms_list["rooms"]
            .as_array()
            .expect("rooms")
            .iter()
            .any(|r| r["roomId"] == "room-weekly")
    );

    task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_node_recovery_report_on_expired_running_lease_is_recorded_http_e2e() {
    let (root, port, state, task) = spawn_test_server("expiry-recovery").await;
    let repo_path = root.join("repo");

    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_path.display().to_string(), "name": "QaExpiryRecovery" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&json!({
            "nodeId": "mac-qa-rec",
            "sessionId": "qa-sess-rec",
            "label": "recovery-node",
            "platforms": ["android"],
            "simulators": [{ "platform": "android", "udidOrAvd": "rec-android-1" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "requestId": "req-http-rec",
            "projectId": pid,
            "afRun": "run-http-rec",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa/requests/req-http-rec/approve",
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, claimed) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&json!({ "nodeId": "mac-qa-rec", "platforms": ["android"], "leaseTtlMs": 5_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let lease_id = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    let (st, started) = send_json(
        port,
        "POST",
        "/api/qa-node/jobs/req-http-rec/android/1/started",
        Some(&json!({ "leaseId": lease_id, "nodeId": "mac-qa-rec", "leaseTtlMs": 40 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(started["state"], "running");

    tokio::time::sleep(std::time::Duration::from_millis(70)).await;

    let recovery = json!({
        "leaseId": lease_id,
        "nodeId": "mac-qa-rec",
        "verdict": "BLOCKED",
        "code": "interrupted",
        "reasonCode": "interrupted",
        "failedStep": "recovered_interrupted_attempt"
    });
    let mut foreign = recovery.clone();
    foreign["leaseId"] = json!("lease-not-held");
    let report_path = "/api/qa-node/jobs/req-http-rec/android/1/report";

    let (st, rejected) = send_json(port, "POST", report_path, Some(&foreign)).await;
    assert_eq!(st, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "stale_lease");
    assert!(rejected["error"]["cancelRequested"].is_null());

    let (st, recovered) = send_json(port, "POST", report_path, Some(&recovery)).await;
    assert_eq!(st, StatusCode::OK, "{recovered}");
    assert_eq!(recovered["state"], "reported");
    assert_eq!(recovered["verdict"], "BLOCKED");
    assert_eq!(recovered["reasonCode"], "interrupted");

    let (st, replay) = send_json(port, "POST", report_path, Some(&recovery)).await;
    assert_eq!(st, StatusCode::OK, "{replay}");
    assert_eq!(replay, recovered);

    let (st, after) = send_json(port, "GET", "/api/qa/requests/req-http-rec", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after["attempts"][0]["state"], "reported");
    assert_eq!(after["attempts"][0]["verdict"], "BLOCKED");

    task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}
