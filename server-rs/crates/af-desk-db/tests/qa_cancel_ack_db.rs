use af_desk_db::qa_nodes_leases::now_mono_ms;
use af_desk_db::{CreateQaRequestOutcome, DbError, DeskDb};
use serde_json::{Value, json};

const NODE: &str = "node-cancel-1";
const DEVICE: &str = "cancel-android";

fn no_evidence_root() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "af-qa-cancel-no-evidence-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

fn open_mem() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open_in_memory")
}

fn open_file(label: &str) -> (DeskDb, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "af-desk-db-{label}-{}-{}.db",
        std::process::id(),
        now_mono_ms()
    ));
    let db = DeskDb::open(&path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open file db");
    (db, path)
}

fn lease_row(path: &std::path::Path, lease_id: &str) -> (String, Option<String>) {
    let conn = rusqlite::Connection::open(path).expect("open lease reader");
    conn.query_row(
        "SELECT state, released_at FROM qa_job_leases WHERE lease_id = ?1",
        [lease_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .expect("lease row")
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
    assert!(acked["verdict"].is_null());
    assert!(acked["result"].is_null());
}

#[test]
fn cancel_requested_running_attempt_keeps_request_when_lease_expires() {
    let db = open_mem();
    register_node(&db);
    start_running(&db, "req-cancel-expire");
    let requested = db
        .cancel_qa_attempt("req-cancel-expire", "android", 1)
        .expect("user cancel");
    db.sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
        .expect("expire running lease");
    let after = db
        .get_qa_request("req-cancel-expire")
        .expect("get after expiry");
    assert_eq!(after["attempts"][0]["state"], "unknown");
    assert_eq!(
        after["attempts"][0]["cancelRequestedAt"],
        requested["cancelRequestedAt"]
    );
}

#[test]
fn result_reported_before_cancel_ack_wins_and_later_ack_is_rejected() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-cancel-race");
    db.cancel_qa_attempt("req-cancel-race", "android", 1)
        .expect("user cancel");
    let reported = db
        .report_qa_attempt_with_evidence_files(
            Some("req-cancel-race"),
            Some("android"),
            Some(1),
            &json!({
                "leaseId": lease_id,
                "nodeId": NODE,
                "verdict": "BLOCKED",
                "code": "device_unavailable",
                "reasonCode": "device_unavailable"
            }),
            &no_evidence_root(),
        )
        .expect("report before ack");
    assert_eq!(reported["state"], "reported");
    assert!(
        db.cancel_ack_qa_job_lease(
            Some("req-cancel-race"),
            Some("android"),
            Some(1),
            &lease_body(&lease_id),
        )
        .is_err()
    );
    let after = db.get_qa_request("req-cancel-race").expect("get after ack");
    assert_eq!(after["attempts"][0]["state"], "reported");
    assert_eq!(after["attempts"][0]["verdict"], "BLOCKED");
}

#[test]
fn returning_node_report_on_cancel_requested_unknown_attempt_is_stale_and_stays_unknown() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-cancel-restart");
    db.sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
        .expect("expire running lease");
    db.cancel_qa_attempt("req-cancel-restart", "android", 1)
        .expect("user cancel");

    let recovery = json!({
        "leaseId": lease_id,
        "nodeId": NODE,
        "verdict": "BLOCKED",
        "code": "interrupted",
        "reasonCode": "interrupted",
        "failedStep": "recovered_interrupted_attempt"
    });
    let report = |body: &Value| {
        db.report_qa_attempt_with_evidence_files(
            Some("req-cancel-restart"),
            Some("android"),
            Some(1),
            body,
            &no_evidence_root(),
        )
    };
    let mut foreign = recovery.clone();
    foreign["leaseId"] = json!("lease-not-held");
    assert!(report(&foreign).is_err());
    assert_eq!(
        db.get_qa_request("req-cancel-restart").expect("get")["attempts"][0]["state"],
        "unknown"
    );
    assert!(matches!(
        report(&recovery),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    let pending = db
        .get_qa_request("req-cancel-restart")
        .expect("get pending");
    assert_eq!(pending["attempts"][0]["state"], "unknown");
    assert_eq!(pending["attempts"][0]["verdict"], "unknown");
    assert_eq!(pending["attempts"][0]["result"]["resultSha256"], "");
    assert!(pending["attempts"][0]["cancelRequestedAt"].is_string());
    let probe = |body: &Value| {
        db.qa_stale_lease_cancel_requested(
            Some("req-cancel-restart"),
            Some("android"),
            Some(1),
            body,
        )
        .expect("stale lease cancel probe")
    };
    assert!(probe(&recovery));
    assert!(!probe(&foreign));
    let mut other_node = recovery.clone();
    other_node["nodeId"] = json!("node-other");
    assert!(!probe(&other_node));

    let acked = db
        .cancel_ack_qa_job_lease(
            Some("req-cancel-restart"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease_id, "nodeId": NODE }),
        )
        .expect("cancel-ack after rejected report");
    assert_eq!(acked["state"], "cancelled");
    assert!(acked["verdict"].is_null());
}

#[test]
fn user_cancel_keeps_immediate_paths_for_queued_and_leased_and_rejects_reported() {
    let (db, path) = open_file("cancel-immediate");
    register_node(&db);
    let mut claimed_lease = None;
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
            claimed_lease = claimed["job"]["leaseId"].as_str().map(str::to_string);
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
    let leased_lease = claimed_lease.expect("leased attempt lease");
    let (lease_state, released_at) = lease_row(&path, &leased_lease);
    assert_eq!(lease_state, "released");
    assert!(released_at.is_some());
    assert!(
        db.start_qa_job_lease(
            Some("req-cancel-leased"),
            Some("android"),
            Some(1),
            &json!({
                "leaseId": leased_lease,
                "nodeId": NODE,
                "deviceId": DEVICE,
                "leaseTtlMs": 5000
            }),
        )
        .is_err()
    );

    let lease_id = start_running(&db, "req-cancel-reported");
    db.report_qa_attempt_with_evidence_files(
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
        &no_evidence_root(),
    )
    .expect("blocked report");
    assert!(matches!(
        db.cancel_qa_attempt("req-cancel-reported", "android", 1),
        Err(DbError::Conflict {
            code: "attempt_already_reported",
            ..
        })
    ));
    db.close().expect("close file db");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn report_whose_lease_expires_at_commit_is_stale_and_keeps_pending_cancel() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-cancel-commit");
    db.cancel_qa_attempt("req-cancel-commit", "android", 1)
        .expect("user cancel");
    let late = af_desk_db::test_support::report_qa_attempt_with_evidence_at(
        &db,
        Some("req-cancel-commit"),
        Some("android"),
        Some(1),
        &json!({
            "leaseId": lease_id,
            "nodeId": NODE,
            "verdict": "BLOCKED",
            "code": "device_unavailable",
            "reasonCode": "device_unavailable"
        }),
        now_mono_ms() + 100_000,
    );
    assert!(matches!(
        late,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    let after = db.get_qa_request("req-cancel-commit").expect("get after");
    assert_eq!(after["attempts"][0]["state"], "unknown");
    assert!(after["attempts"][0]["cancelRequestedAt"].is_string());
    assert_eq!(after["attempts"][0]["verdict"], "unknown");
    assert_eq!(after["attempts"][0]["result"]["resultSha256"], "");
    assert!(
        db.qa_stale_lease_cancel_requested(
            Some("req-cancel-commit"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease_id, "nodeId": NODE }),
        )
        .expect("stale lease cancel probe")
    );

    let acked = db
        .cancel_ack_qa_job_lease(
            Some("req-cancel-commit"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease_id, "nodeId": NODE }),
        )
        .expect("cancel-ack after rejected report");
    assert_eq!(acked["state"], "cancelled");
    assert!(acked["verdict"].is_null());
}

#[test]
fn late_report_without_cancel_request_is_stale_without_cancel_flag_and_stays_unknown() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-late-no-cancel");
    let body = json!({
        "leaseId": lease_id,
        "nodeId": NODE,
        "verdict": "BLOCKED",
        "code": "device_unavailable",
        "reasonCode": "device_unavailable"
    });
    let late = af_desk_db::test_support::report_qa_attempt_with_evidence_at(
        &db,
        Some("req-late-no-cancel"),
        Some("android"),
        Some(1),
        &body,
        now_mono_ms() + 100_000,
    );
    assert!(matches!(
        late,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    assert!(
        !db.qa_stale_lease_cancel_requested(
            Some("req-late-no-cancel"),
            Some("android"),
            Some(1),
            &body,
        )
        .expect("stale lease cancel probe")
    );
    let after = db.get_qa_request("req-late-no-cancel").expect("get after");
    assert_eq!(after["attempts"][0]["state"], "unknown");
    assert!(after["attempts"][0]["cancelRequestedAt"].is_null());
}

#[test]
fn stale_lease_cancel_probe_is_false_while_running_lease_is_live() {
    let db = open_mem();
    register_node(&db);
    let lease_id = start_running(&db, "req-live-cancel");
    db.cancel_qa_attempt("req-live-cancel", "android", 1)
        .expect("user cancel");
    assert!(
        !db.qa_stale_lease_cancel_requested(
            Some("req-live-cancel"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease_id, "nodeId": NODE }),
        )
        .expect("stale lease cancel probe")
    );
    assert_eq!(
        db.get_qa_request("req-live-cancel").expect("get")["attempts"][0]["state"],
        "running"
    );
}

#[test]
fn foreign_lease_or_node_stale_report_and_heartbeat_get_no_cancel_flag() {
    let db = open_mem();
    register_node(&db);
    let rid = "req-cancel-mismatch";
    let lease_id = start_running(&db, rid);
    db.cancel_qa_attempt(rid, "android", 1)
        .expect("user cancel");
    db.sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
        .expect("expire running lease");

    let owned = json!({
        "leaseId": lease_id,
        "nodeId": NODE,
        "verdict": "BLOCKED",
        "code": "device_unavailable",
        "reasonCode": "device_unavailable"
    });
    let mut foreign_lease = owned.clone();
    foreign_lease["leaseId"] = json!("lease-not-held");
    let mut other_node = owned.clone();
    other_node["nodeId"] = json!("node-other");

    let assert_pending = |label: &str| {
        let attempt = &db.get_qa_request(rid).expect("get")["attempts"][0];
        assert_eq!(attempt["state"], "unknown", "{label}");
        assert_eq!(attempt["verdict"], "unknown", "{label}");
        assert!(attempt["cancelRequestedAt"].is_string(), "{label}");
    };
    let probe = |rid_opt: Option<&str>, body: &Value| {
        db.qa_stale_lease_cancel_requested(
            rid_opt,
            rid_opt.map(|_| "android"),
            rid_opt.map(|_| 1),
            body,
        )
        .expect("stale lease cancel probe")
    };

    for (label, body, want) in [
        ("foreign lease", &foreign_lease, "stale_lease"),
        ("other node", &other_node, "lease_owner_mismatch"),
    ] {
        let report = db.report_qa_attempt_with_evidence_files(
            Some(rid),
            Some("android"),
            Some(1),
            body,
            &no_evidence_root(),
        );
        let heartbeat = db.heartbeat_qa_job_lease(Some(rid), Some("android"), Some(1), body);
        for (verb, res) in [("report", report), ("heartbeat", heartbeat)] {
            let code = match res {
                Err(DbError::Conflict { code, .. } | DbError::Forbidden { code, .. }) => code,
                other => panic!("{label} {verb}: {other:?}"),
            };
            assert_eq!(code, want, "{label} {verb}");
        }
        assert!(!probe(Some(rid), body), "{label} jobs probe");
        assert!(!probe(None, body), "{label} flat probe");
        assert_pending(label);
        assert!(
            db.cancel_ack_qa_job_lease(Some(rid), Some("android"), Some(1), body)
                .is_err(),
            "{label} cancel-ack"
        );
        assert_pending(label);
    }

    assert!(probe(Some(rid), &owned));
    assert!(probe(None, &owned));
    let acked = db
        .cancel_ack_qa_job_lease(Some(rid), Some("android"), Some(1), &owned)
        .expect("cancel-ack by lease owner");
    assert_eq!(acked["state"], "cancelled");
    assert!(acked["verdict"].is_null());
}

fn recovery_body(lease_id: &str) -> Value {
    json!({
        "leaseId": lease_id,
        "nodeId": NODE,
        "verdict": "BLOCKED",
        "code": "interrupted",
        "reasonCode": "interrupted",
        "failedStep": "recovered_interrupted_attempt"
    })
}

fn report_at_commit(
    db: &DeskDb,
    request_id: &str,
    body: &Value,
    commit_mono_ms: i64,
) -> Result<Value, DbError> {
    af_desk_db::test_support::report_qa_attempt_with_evidence_at(
        db,
        Some(request_id),
        Some("android"),
        Some(1),
        body,
        commit_mono_ms,
    )
}

fn job_lease_state(db: &DeskDb, lease_id: &str) -> String {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT state FROM qa_job_leases WHERE lease_id = ?1",
            [lease_id],
            |r| r.get(0),
        )
        .map_err(DbError::from)
    })
    .expect("job lease state")
}

fn qa_result_statuses(db: &DeskDb, request_id: &str) -> Vec<String> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT json_extract(payload, '$.status') FROM events
             WHERE type = 'qa.result' AND json_extract(payload, '$.requestId') = ?1
             ORDER BY seq",
        )?;
        let rows = stmt
            .query_map([request_id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("qa.result events")
}

fn attempt_of(db: &DeskDb, request_id: &str) -> Value {
    db.get_qa_request(request_id).expect("get request")["attempts"][0].clone()
}

#[test]
fn recovery_on_running_attempt_expired_at_commit_is_demoted_and_reported_atomically() {
    let db = open_mem();
    register_node(&db);
    let rid = "req-boundary-recovery";
    let lease_id = start_running(&db, rid);
    let body = recovery_body(&lease_id);

    let recovered = report_at_commit(&db, rid, &body, now_mono_ms() + 100_000)
        .expect("recovery at the expiry boundary is accepted");
    assert_eq!(recovered["state"], "reported");
    assert_eq!(recovered["verdict"], "BLOCKED");
    assert_eq!(recovered["code"], "interrupted");
    assert_eq!(recovered["reasonCode"], "interrupted");

    let attempt = attempt_of(&db, rid);
    assert_eq!(attempt["state"], "reported");
    assert_eq!(attempt["verdict"], "BLOCKED");
    assert!(attempt["cancelRequestedAt"].is_null());
    assert_eq!(job_lease_state(&db, &lease_id), "completed");
    assert_eq!(qa_result_statuses(&db, rid), vec!["unknown", "BLOCKED"]);

    let replay = db
        .report_qa_attempt_with_evidence_files(
            Some(rid),
            Some("android"),
            Some(1),
            &body,
            &no_evidence_root(),
        )
        .expect("recovery replay");
    assert_eq!(replay, recovered);
    assert!(matches!(
        db.cancel_ack_qa_job_lease(Some(rid), Some("android"), Some(1), &lease_body(&lease_id)),
        Err(DbError::Conflict { .. })
    ));
}

fn lease_deadline(db: &DeskDb, request_id: &str) -> i64 {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT lease_expires_mono_ms FROM qa_attempts WHERE request_id = ?1",
            [request_id],
            |r| r.get(0),
        )
        .map_err(DbError::from)
    })
    .expect("deadline")
}

#[test]
fn recovery_at_the_exact_lease_deadline_takes_the_atomic_expiry_path() {
    let db = open_mem();
    register_node(&db);
    let rid = "req-boundary-exact";
    let lease_id = start_running(&db, rid);
    let deadline = lease_deadline(&db, rid);

    let recovered = report_at_commit(&db, rid, &recovery_body(&lease_id), deadline)
        .expect("recovery at the exact deadline");
    assert_eq!(recovered["state"], "reported");
    assert_eq!(qa_result_statuses(&db, rid), vec!["unknown", "BLOCKED"]);

    let live_rid = "req-boundary-before-deadline";
    let live_lease_id = start_running(&db, live_rid);
    let live_deadline = lease_deadline(&db, live_rid);
    let live = report_at_commit(
        &db,
        live_rid,
        &recovery_body(&live_lease_id),
        live_deadline - 1,
    )
    .expect("recovery one tick before the deadline");
    assert_eq!(live["state"], "reported");
    assert_eq!(live["verdict"], "BLOCKED");
    assert_eq!(qa_result_statuses(&db, live_rid), vec!["BLOCKED"]);
}

#[test]
fn recovery_whose_lease_expires_between_commit_and_update_is_demoted_and_reported_atomically() {
    let db = open_mem();
    register_node(&db);
    let rid = "req-boundary-pre-update";
    let lease_id = start_running(&db, rid);
    let deadline = lease_deadline(&db, rid);

    let recovered = af_desk_db::test_support::report_qa_attempt_with_evidence_files_at(
        &db,
        Some(rid),
        Some("android"),
        Some(1),
        &recovery_body(&lease_id),
        &no_evidence_root(),
        (deadline - 1, deadline),
    )
    .expect("recovery expiring before the update is accepted");
    assert_eq!(recovered["state"], "reported");
    assert_eq!(recovered["verdict"], "BLOCKED");
    assert_eq!(recovered["code"], "interrupted");
    assert_eq!(recovered["reasonCode"], "interrupted");

    let attempt = attempt_of(&db, rid);
    assert_eq!(attempt["state"], "reported");
    assert_eq!(attempt["verdict"], "BLOCKED");
    assert_eq!(job_lease_state(&db, &lease_id), "completed");
    assert_eq!(qa_result_statuses(&db, rid), vec!["unknown", "BLOCKED"]);
}

#[test]
fn recovery_on_running_attempt_with_live_lease_keeps_the_active_lease_path() {
    let db = open_mem();
    register_node(&db);
    let rid = "req-boundary-live";
    let lease_id = start_running(&db, rid);

    let reported = db
        .report_qa_attempt_with_evidence_files(
            Some(rid),
            Some("android"),
            Some(1),
            &recovery_body(&lease_id),
            &no_evidence_root(),
        )
        .expect("recovery on a live lease");
    assert_eq!(reported["state"], "reported");
    assert_eq!(reported["verdict"], "BLOCKED");
    assert_eq!(reported["reasonCode"], "interrupted");
    assert_eq!(job_lease_state(&db, &lease_id), "completed");
    assert_eq!(qa_result_statuses(&db, rid), vec!["BLOCKED"]);
}

#[test]
fn foreign_lease_or_node_recovery_at_the_expiry_boundary_is_rejected_without_demotion() {
    let db = open_mem();
    register_node(&db);
    let rid = "req-boundary-foreign";
    let lease_id = start_running(&db, rid);
    let commit = now_mono_ms() + 100_000;

    let mut foreign_lease = recovery_body(&lease_id);
    foreign_lease["leaseId"] = json!("lease-not-held");
    let mut other_node = recovery_body(&lease_id);
    other_node["nodeId"] = json!("node-other");
    for (label, body, want) in [
        ("foreign lease", &foreign_lease, "stale_lease"),
        ("other node", &other_node, "lease_owner_mismatch"),
    ] {
        let code = match report_at_commit(&db, rid, body, commit) {
            Err(DbError::Conflict { code, .. } | DbError::Forbidden { code, .. }) => code,
            other => panic!("{label}: {other:?}"),
        };
        assert_eq!(code, want, "{label}");
        let attempt = attempt_of(&db, rid);
        assert_eq!(attempt["state"], "running", "{label}");
        assert!(attempt["verdict"].is_null(), "{label}");
        assert_eq!(job_lease_state(&db, &lease_id), "active", "{label}");
        assert!(qa_result_statuses(&db, rid).is_empty(), "{label}");
    }

    let mut no_node = recovery_body(&lease_id);
    no_node
        .as_object_mut()
        .expect("recovery body object")
        .remove("nodeId");
    assert!(matches!(
        report_at_commit(&db, rid, &no_node, commit),
        Err(DbError::Forbidden {
            code: "lease_owner_mismatch",
            ..
        })
    ));
    let attempt = attempt_of(&db, rid);
    assert_eq!(attempt["state"], "running");
    assert!(attempt["verdict"].is_null());
    assert_eq!(job_lease_state(&db, &lease_id), "active");
    assert!(qa_result_statuses(&db, rid).is_empty());
}

#[test]
fn non_recovery_reports_on_running_attempt_expired_at_commit_stay_stale() {
    let db = open_mem();
    register_node(&db);
    let sha = "a".repeat(64);
    let mut cases: Vec<(&str, Value)> = Vec::new();
    let mut fail = recovery_body("");
    fail["verdict"] = json!("FAIL");
    cases.push(("req-boundary-fail", fail));
    let mut blocked_other = recovery_body("");
    blocked_other["code"] = json!("device_unavailable");
    blocked_other["reasonCode"] = json!("device_unavailable");
    cases.push(("req-boundary-blocked", blocked_other));
    let mut with_evidence = recovery_body("");
    with_evidence["artifactSha256"] = json!(sha);
    cases.push(("req-boundary-evidence", with_evidence));
    cases.push((
        "req-boundary-pass",
        json!({
            "verdict": "PASS",
            "builtCommitSha": "abcdef1234",
            "checkoutSha": "abcdef1234",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-boundary-pass-android-1",
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": DEVICE }]
        }),
    ));

    for (rid, mut body) in cases {
        let lease_id = start_running(&db, rid);
        body["leaseId"] = json!(lease_id);
        body["nodeId"] = json!(NODE);
        assert!(
            matches!(
                report_at_commit(&db, rid, &body, now_mono_ms() + 100_000),
                Err(DbError::Conflict {
                    code: "stale_lease",
                    ..
                })
            ),
            "{rid}"
        );
        let attempt = attempt_of(&db, rid);
        assert_eq!(attempt["state"], "unknown", "{rid}");
        assert_eq!(attempt["verdict"], "unknown", "{rid}");
        assert_eq!(attempt["result"]["resultSha256"], "", "{rid}");
        assert_eq!(job_lease_state(&db, &lease_id), "expired", "{rid}");
        assert!(
            !db.qa_stale_lease_cancel_requested(Some(rid), Some("android"), Some(1), &body)
                .expect("stale lease cancel probe"),
            "{rid}"
        );
    }
}

#[test]
fn cancel_requested_recovery_at_the_expiry_boundary_is_stale_with_cancel_flag_then_acked() {
    let db = open_mem();
    register_node(&db);
    let rid = "req-boundary-cancel";
    let lease_id = start_running(&db, rid);
    db.cancel_qa_attempt(rid, "android", 1)
        .expect("user cancel");
    let body = recovery_body(&lease_id);

    assert!(matches!(
        report_at_commit(&db, rid, &body, now_mono_ms() + 100_000),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    let attempt = attempt_of(&db, rid);
    assert_eq!(attempt["state"], "unknown");
    assert_eq!(attempt["verdict"], "unknown");
    assert!(attempt["cancelRequestedAt"].is_string());
    assert!(
        db.qa_stale_lease_cancel_requested(Some(rid), Some("android"), Some(1), &body)
            .expect("stale lease cancel probe")
    );

    let acked = db
        .cancel_ack_qa_job_lease(Some(rid), Some("android"), Some(1), &lease_body(&lease_id))
        .expect("cancel-ack after stale recovery");
    assert_eq!(acked["state"], "cancelled");
    assert!(acked["verdict"].is_null());
}
