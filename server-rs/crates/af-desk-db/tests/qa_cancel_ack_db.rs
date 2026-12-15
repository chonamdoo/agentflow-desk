use af_desk_db::qa_nodes_leases::now_mono_ms;
use af_desk_db::{CreateQaRequestOutcome, DbError, DeskDb};
use serde_json::{Value, json};

const NODE: &str = "node-cancel-1";
const DEVICE: &str = "cancel-android";

fn open_mem() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open_in_memory")
}

fn register_node(db: &DeskDb) {
    db.register_qa_node(&json!({
        "nodeId": NODE,
        "sessionId": "sess-cancel-1",
        "label": "Cancel Node",
        "platforms": ["android"],
        "simulators": [{ "platform": "android", "udidOrAvd": DEVICE }]
    }))
    .expect("register node");
}

fn start_running(db: &DeskDb, request_id: &str) -> String {
    let created = db
        .create_or_group_qa_request(&json!({
            "requestId": request_id,
            "projectId": "proj-cancel",
            "afRun": format!("run-{request_id}"),
            "commitSha": "abcdef1234",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"]
        }))
        .expect("create request");
    assert!(matches!(created, CreateQaRequestOutcome::Created(_)));
    db.approve_qa_request(request_id, "owner", None)
        .expect("approve");
    let claimed = db
        .claim_qa_job(&json!({ "nodeId": NODE, "leaseTtlMs": 5000 }))
        .expect("claim");
    assert_eq!(claimed["job"]["requestId"], request_id);
    let lease_id = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    let started = db
        .start_qa_job_lease(
            Some(request_id),
            Some("android"),
            Some(1),
            &json!({
                "leaseId": lease_id,
                "nodeId": NODE,
                "deviceId": DEVICE,
                "leaseTtlMs": 5000
            }),
        )
        .expect("start");
    assert_eq!(started["state"], "running");
    lease_id
}

fn lease_body(lease_id: &str) -> Value {
    json!({ "leaseId": lease_id, "nodeId": NODE, "leaseTtlMs": 5000 })
}

#[test]
fn user_cancel_of_running_attempt_waits_for_node_cancel_ack() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-cancel-running");

    let requested = db
        .cancel_qa_attempt("req-cancel-running", "android", 1)
        .expect("user cancel");
    assert_eq!(requested["state"], "running");
    assert!(requested["cancelRequestedAt"].is_string());

    let again = db
        .cancel_qa_attempt("req-cancel-running", "android", 1)
        .expect("repeat user cancel");
    assert_eq!(again["state"], "running");
    assert_eq!(again["cancelRequestedAt"], requested["cancelRequestedAt"]);

    let hb = db
        .heartbeat_qa_job_lease(
            Some("req-cancel-running"),
            Some("android"),
            Some(1),
            &lease_body(&lease_id),
        )
        .expect("heartbeat after cancel request");
    assert_eq!(hb["state"], "running");
    assert_eq!(hb["cancelRequested"], true);

    let other_claim = db
        .claim_qa_job(&json!({ "nodeId": NODE }))
        .expect("claim while cancel pending");
    assert!(other_claim["job"].is_null());

    let acked = db
        .cancel_ack_qa_job_lease(
            Some("req-cancel-running"),
            Some("android"),
            Some(1),
            &lease_body(&lease_id),
        )
        .expect("node cancel-ack");
    assert_eq!(acked["state"], "cancelled");
    assert_eq!(acked["cancelRequestedAt"], requested["cancelRequestedAt"]);
}

#[test]
fn user_cancel_of_unknown_attempt_waits_for_node_cancel_ack() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-cancel-unknown");
    let (_, expired_running) = db
        .sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
        .expect("expire running lease");
    assert_eq!(expired_running, 1);

    let requested = db
        .cancel_qa_attempt("req-cancel-unknown", "android", 1)
        .expect("user cancel");
    assert_eq!(requested["state"], "unknown");
    assert!(requested["cancelRequestedAt"].is_string());

    let acked = db
        .cancel_ack_qa_job_lease(
            Some("req-cancel-unknown"),
            Some("android"),
            Some(1),
            &lease_body(&lease_id),
        )
        .expect("node cancel-ack");
    assert_eq!(acked["state"], "cancelled");
}

#[test]
fn restarted_node_interrupted_report_settles_cancel_requested_unknown_attempt() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-cancel-restart");
    db.sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
        .expect("expire running lease");
    db.cancel_qa_attempt("req-cancel-restart", "android", 1)
        .expect("user cancel");

    let recovered = db
        .report_qa_attempt_with_evidence(
            Some("req-cancel-restart"),
            Some("android"),
            Some(1),
            &json!({
                "leaseId": lease_id,
                "nodeId": NODE,
                "verdict": "BLOCKED",
                "code": "interrupted",
                "reasonCode": "interrupted",
                "failedStep": "recovered_interrupted_attempt"
            }),
        )
        .expect("interrupted report after restart");
    assert_eq!(recovered["state"], "reported");
    assert_eq!(recovered["verdict"], "BLOCKED");
    assert!(recovered["cancelRequestedAt"].is_string());
}

#[test]
fn user_cancel_keeps_immediate_paths_for_queued_and_leased_and_rejects_reported() {
    let db = open_mem();
    register_node(&db);
    for request_id in ["req-cancel-leased", "req-cancel-queued"] {
        db.create_or_group_qa_request(&json!({
            "requestId": request_id,
            "projectId": "proj-cancel",
            "afRun": format!("run-{request_id}"),
            "commitSha": "abcdef1234",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"]
        }))
        .expect("create request");
        db.approve_qa_request(request_id, "owner", None)
            .expect("approve");
        if request_id == "req-cancel-leased" {
            let claimed = db
                .claim_qa_job(&json!({ "nodeId": NODE, "leaseTtlMs": 5000 }))
                .expect("claim");
            assert_eq!(claimed["job"]["requestId"], "req-cancel-leased");
        }
    }

    let queued = db
        .cancel_qa_attempt("req-cancel-queued", "android", 1)
        .expect("cancel queued");
    assert_eq!(queued["state"], "cancelled");
    let leased = db
        .cancel_qa_attempt("req-cancel-leased", "android", 1)
        .expect("cancel leased");
    assert_eq!(leased["state"], "cancelled");

    let lease_id = start_running(&db, "req-cancel-reported");
    db.report_qa_attempt_with_evidence(
        Some("req-cancel-reported"),
        Some("android"),
        Some(1),
        &json!({
            "leaseId": lease_id,
            "nodeId": NODE,
            "verdict": "BLOCKED",
            "code": "device_unavailable",
            "reasonCode": "device_unavailable"
        }),
    )
    .expect("blocked report");
    assert!(matches!(
        db.cancel_qa_attempt("req-cancel-reported", "android", 1),
        Err(DbError::Conflict {
            code: "attempt_already_reported",
            ..
        })
    ));
}
