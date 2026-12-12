use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::qa_nodes_leases::{CANONICAL_QA_REASON_CODES, now_mono_ms};
use af_desk_db::{CreateQaRequestOutcome, DbError, DeskDb};
use serde_json::json;

static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_db_path(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "af-desk-db-{label}-{}-{seq}-{nanos}.db",
        std::process::id()
    ))
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn open_mem() -> DeskDb {
    DeskDb::open_in_memory(Some(&migrations_dir())).expect("open_in_memory")
}

#[test]
fn idempotent_migrations_upgrade_existing_db_and_reopen_cleanly() {
    let path = temp_db_path("migrate-idempotent");
    let db1 = DeskDb::open(&path, Some(&migrations_dir())).expect("first open");
    let room = db1
        .create_or_upsert_p4_room(&json!({
            "roomId": "r-mig",
            "name": "Standup",
            "mode": "standup",
            "members": ["b1"]
        }))
        .expect("create room");
    assert_eq!(room["roomId"], "r-mig");
    let done = db1
        .advance_p4_room("r-mig", &json!({}))
        .expect("complete standup");
    assert_eq!(done["state"], "COMPLETED");
    db1.close().expect("close first");

    let db2 = DeskDb::open(&path, Some(&migrations_dir())).expect("second open");
    let fetched = db2.get_p4_room("r-mig").expect("read after reopen");
    assert_eq!(fetched["state"], "COMPLETED");
    db2.close().expect("close second");
    let _ = fs::remove_file(&path);
}

#[test]
fn qa_lease_claim_heartbeat_expiry_and_late_report_follow_model() {
    let db = open_mem();
    let reg = db
        .register_qa_node(&json!({
            "nodeId": "node-mac-1",
            "sessionId": "sess-mac-1",
            "label": "Mac QA Node",
            "platforms": ["android", "ios"]
        }))
        .expect("register node");
    assert_eq!(reg["online"], true);

    let nodes = db.list_qa_nodes().expect("list nodes");
    assert_eq!(nodes["anyOnline"], true);
    assert_eq!(nodes["nodes"].as_array().expect("arr").len(), 1);

    let draft_res = db
        .create_or_group_qa_request(&json!({
            "requestId": "req-lease-1",
            "projectId": "proj-1",
            "afRun": "run-lease-1",
            "commitSha": "abcdef1234",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"]
        }))
        .expect("create draft");
    let CreateQaRequestOutcome::Created(draft) = draft_res else {
        panic!("expected Created");
    };
    assert_eq!(draft["nodeOnline"], true);

    let pre_approve_claim = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-1" }))
        .expect("claim before approve");
    assert!(pre_approve_claim["job"].is_null());

    let approved = db
        .approve_qa_request("req-lease-1", "owner", None)
        .expect("approve");
    assert_eq!(approved["state"], "approved");

    let claimed = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-1", "leaseTtlMs": 5000 }))
        .expect("claim");
    let lease_id = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    assert_eq!(claimed["job"]["requestId"], "req-lease-1");
    let required = json!(["smoke.launch", "smoke.sync"]);
    assert_eq!(claimed["job"]["requiredTestIds"], required);

    let re_claimed = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-1", "leaseTtlMs": 5000 }))
        .expect("idempotent reclaim");
    assert_eq!(re_claimed["job"]["leaseId"], lease_id);
    assert_eq!(re_claimed["job"]["requiredTestIds"], required);

    let other_reg = db
        .register_qa_node(&json!({
            "nodeId": "node-mac-2",
            "sessionId": "sess-mac-2",
            "label": "Second Node",
            "platforms": ["android"],
            "simulators": [{"platform": "android", "udidOrAvd": "registered-device"}]
        }))
        .expect("register second node");
    assert_eq!(other_reg["online"], true);
    let second_claim = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-2" }))
        .expect("second node claim");
    assert!(second_claim["job"].is_null());

    let future_mono = now_mono_ms() + 100_000;
    let (exp_pre, exp_run) = db
        .sweep_expired_qa_leases_at(future_mono)
        .expect("pre-start sweep");
    assert_eq!(exp_pre, 1);
    assert_eq!(exp_run, 0);

    let reclaimed_after_pre_expiry = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-2", "leaseTtlMs": 5000 }))
        .expect("reclaim after pre-start expiry");
    let lease2 = reclaimed_after_pre_expiry["job"]["leaseId"]
        .as_str()
        .expect("lease2")
        .to_string();
    assert_ne!(lease2, lease_id);
    assert!(matches!(
        db.start_qa_job_lease(
            Some("req-lease-1"),
            Some("android"),
            Some(1),
            &json!({"leaseId": lease_id, "nodeId": "node-mac-1"}),
        ),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let start_foreign = || {
        db.start_qa_job_lease(
            Some("req-lease-1"),
            Some("android"),
            Some(1),
            &json!({
                "leaseId": lease2, "nodeId": "node-mac-2", "deviceId": "foreign-device"
            }),
        )
    };
    assert!(matches!(
        start_foreign(),
        Err(DbError::Conflict {
            code: "report_target_mismatch",
            ..
        })
    ));
    let started = db
        .start_qa_job_lease(
            Some("req-lease-1"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease2, "nodeId": "node-mac-2", "leaseTtlMs": 5000 }),
        )
        .expect("start");
    assert_eq!(started["state"], "running");

    db.heartbeat_qa_node(&json!({
        "nodeId": "node-mac-2",
        "simulators": [{"platform": "android", "udidOrAvd": "foreign-device"}]
    }))
    .expect("change inventory after start");
    assert!(matches!(
        start_foreign(),
        Err(DbError::Conflict {
            code: "report_target_mismatch",
            ..
        })
    ));

    let hb = db
        .heartbeat_qa_job_lease(
            Some("req-lease-1"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease2, "nodeId": "node-mac-2", "leaseTtlMs": 5000 }),
        )
        .expect("heartbeat");
    assert_eq!(hb["ok"], true);
    assert_eq!(hb["cancelRequested"], false);

    let (exp_pre2, exp_run2) = db
        .sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
        .expect("running sweep");
    assert_eq!(exp_pre2, 0);
    assert_eq!(exp_run2, 1);

    let after_running_expiry = db.get_qa_request("req-lease-1").expect("get after expiry");
    assert_eq!(after_running_expiry["attempts"][0]["state"], "unknown");
    assert_eq!(after_running_expiry["attempts"][0]["verdict"], "unknown");
    assert_eq!(
        after_running_expiry["attempts"][0]["reasonCode"],
        "interrupted"
    );

    let third_claim = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-1" }))
        .expect("never requeue unknown running lease");
    assert!(third_claim["job"].is_null());

    let valid_sha = "a".repeat(64);
    let mut evidence = json!({
        "leaseId": lease2,
        "nodeId": "node-mac-2",
        "deviceId": "foreign-device",
        "verdict": "PASS",
        "builtCommitSha": "abcdef1234",
        "checkoutSha": "abcdef1234",
        "artifactSha256": valid_sha,
        "installedSha256": valid_sha,
        "appQaRunId": "dq-req-lease-1-android-1",
        "requiredTestIds": ["smoke.sync", "smoke.launch"],
        "tests": [
            {"id": "smoke.launch", "status": "PASS", "deviceId": "registered-device"},
            {"id": "smoke.sync", "status": "PASS"}
        ]
    });
    let report = |body: &serde_json::Value| {
        db.report_qa_attempt_with_evidence(Some("req-lease-1"), Some("android"), Some(1), body)
    };
    assert!(matches!(
        report(&evidence),
        Err(DbError::Conflict {
            code: "report_target_mismatch",
            ..
        })
    ));
    evidence["deviceId"] = json!("registered-device");
    let mut mixed = evidence.clone();
    mixed["tests"][1]["deviceId"] = json!("foreign-device");
    assert!(matches!(
        report(&mixed),
        Err(DbError::Conflict {
            code: "report_target_mismatch",
            ..
        })
    ));
    let unchanged = db.get_qa_request("req-lease-1").expect("after rejection");
    assert_eq!(unchanged["attempts"], after_running_expiry["attempts"]);
    let late_report = report(&evidence).expect("late report");
    assert_eq!(late_report["state"], "reported");
    assert_eq!(late_report["verdict"], "PASS");
    assert_eq!(late_report["bindingChain"]["matched"], true);

    let conflict = db.report_qa_attempt_with_evidence(
        Some("req-lease-1"),
        Some("android"),
        Some(1),
        &json!({
            "leaseId": lease2,
            "nodeId": "node-mac-2",
            "verdict": "FAIL",
            "builtCommitSha": "abcdef1234",
            "artifactSha256": valid_sha,
            "installedSha256": valid_sha,
            "requiredTestIds": required,
            "tests": [{ "id": "smoke.launch", "status": "FAIL" }]
        }),
    );
    assert!(matches!(
        conflict,
        Err(DbError::Conflict {
            code: "result_conflict",
            ..
        })
    ));
}

#[test]
fn qa_report_cannot_replace_the_approved_suite_or_mask_a_failed_test() {
    let db = open_mem();
    db.register_qa_node(&json!({
        "nodeId": "catalog-node",
        "platforms": ["ios"],
        "simulators": [{"platform": "ios", "udidOrAvd": "catalog-ios"}]
    }))
    .expect("register");
    for (index, (version, required, tests, verdict)) in [
        (
            "1",
            json!(["smoke.launch"]),
            json!([{"id": "smoke.launch", "status": "PASS"}]),
            "BLOCKED",
        ),
        (
            "1",
            json!(["smoke.launch", "smoke.launch"]),
            json!([{"id": "smoke.launch", "status": "PASS"}]),
            "BLOCKED",
        ),
        (
            "1",
            json!(["smoke.launch", "other"]),
            json!([{"id": "smoke.launch", "status": "PASS"}, {"id": "other", "status": "PASS"}]),
            "BLOCKED",
        ),
        (
            "unregistered",
            json!(["smoke.launch", "smoke.sync"]),
            json!([
                {"id": "smoke.launch", "status": "PASS"},
                {"id": "smoke.sync", "status": "PASS"}
            ]),
            "BLOCKED",
        ),
        (
            "1",
            json!(["smoke.launch", "smoke.sync"]),
            json!([
                {"id": "smoke.launch", "status": "FAIL"},
                {"id": "smoke.launch", "status": "PASS"},
                {"id": "smoke.sync", "status": "PASS"}
            ]),
            "FAIL",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let rid = format!("catalog-{index}");
        db.create_qa_request(&json!({
            "requestId": rid, "projectId": "catalog", "afRun": rid,
            "commitSha": "1234abcd", "requiredPlatforms": ["ios"],
            "suiteId": "af-mobile-smoke", "suiteVersion": version,
            "requiredTestIds": required
        }))
        .expect("create");
        db.approve_qa_request(&rid, "owner", None).expect("approve");
        let claim = db
            .claim_qa_job(&json!({"nodeId": "catalog-node"}))
            .expect("claim");
        let job = &claim["job"];
        assert_eq!(job["requestId"], rid);
        if version == "1" {
            assert_eq!(job["requiredTestIds"], json!(["smoke.launch", "smoke.sync"]));
        } else {
            assert_eq!(job["requiredTestIds"], json!([]));
        }
        let mut body = json!({
            "nodeId": "catalog-node", "leaseId": job["leaseId"], "deviceId": "catalog-ios"
        });
        db.start_qa_job_lease(Some(&rid), Some("ios"), Some(1), &body)
            .expect("start");
        let hash = "a".repeat(64);
        body["verdict"] = json!("PASS");
        body["builtCommitSha"] = json!("1234abcd");
        body["checkoutSha"] = json!("1234abcd");
        body["artifactSha256"] = json!(hash);
        body["installedSha256"] = json!(hash);
        body["appQaRunId"] = json!(format!("dq-{rid}-ios-1"));
        body["requiredTestIds"] = required;
        body["tests"] = tests;
        let report = db
            .report_qa_attempt_with_evidence(Some(&rid), Some("ios"), Some(1), &body)
            .expect("report");
        assert_eq!(report["verdict"], verdict, "{report}");
        if verdict == "BLOCKED" {
            assert_eq!(report["bindingChain"]["matched"], false);
            assert_eq!(report["reasonCode"], "required_missing");
        }
    }
}

#[test]
fn six_link_binding_chain_fails_closed_on_mismatches_and_validates_reason_codes() {
    let db = open_mem();
    db.register_qa_node(&json!({
        "nodeId": "node-bind-1",
        "sessionId": "sess-bind-1",
        "platforms": ["android", "ios"],
        "simulators": [{"platform": "android", "udidOrAvd": "bind-android"}],
        "projectIds": ["proj-bind"]
    }))
    .expect("register node");
    db.create_qa_request(&json!({
        "requestId": "req-bind",
        "projectId": "proj-bind",
        "afRun": "run-bind",
        "commitSha": "1234abcd",
        "requiredPlatforms": ["android", "ios"]
    }))
    .expect("create");
    db.approve_qa_request("req-bind", "owner", None)
        .expect("approve");

    let claim_and_start = |platform: &str| -> (i64, String) {
        let claimed = db
            .claim_qa_job(&json!({
                "nodeId": "node-bind-1",
                "platforms": [platform],
                "leaseTtlMs": 30_000
            }))
            .expect("claim");
        let job = &claimed["job"];
        let att = job["attempt"].as_i64().expect("attempt");
        let lid = job["leaseId"].as_str().expect("leaseId").to_string();
        db.start_qa_job_lease(
            Some("req-bind"),
            Some(platform),
            Some(att),
            &json!({ "leaseId": lid, "nodeId": "node-bind-1" }),
        )
        .expect("start");
        (att, lid)
    };

    let sha_a = "1".repeat(64);
    let sha_b = "2".repeat(64);

    let (att1, lid1) = claim_and_start("android");
    assert_eq!(att1, 1);
    let commit_mismatch = db
        .report_qa_attempt_with_evidence(
            Some("req-bind"),
            Some("android"),
            Some(1),
            &json!({
                "leaseId": lid1,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "deadbeef",
                "deviceId": "bind-android",
                "checkoutSha": "1234abcd",
                "artifactSha256": sha_a,
                "installedSha256": sha_a,
                "appQaRunId": "dq-req-bind-android-1",
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
        )
        .expect("commit mismatch");
    assert_eq!(commit_mismatch["verdict"], "BLOCKED");
    assert_eq!(commit_mismatch["reasonCode"], "binding_mismatch");
    assert_eq!(commit_mismatch["bindingChain"]["matched"], false);

    let r2 = db.rerun_qa_job("req-bind", "android").expect("rerun 2");
    assert_eq!(r2["attempt"], 2);
    let (att2, lid2) = claim_and_start("android");
    assert_eq!(att2, 2);
    let hash_mismatch = db
        .report_qa_attempt_with_evidence(
            Some("req-bind"),
            Some("android"),
            Some(2),
            &json!({
                "leaseId": lid2,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "1234abcd",
                "checkoutSha": "1234abcd",
                "deviceId": "bind-android",
                "artifactSha256": sha_a,
                "installedSha256": sha_b,
                "appQaRunId": "dq-req-bind-android-2",
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
        )
        .expect("hash mismatch");
    assert_eq!(hash_mismatch["verdict"], "BLOCKED");
    assert_eq!(hash_mismatch["reasonCode"], "binding_mismatch");
    assert_eq!(hash_mismatch["bindingChain"]["matched"], false);

    let r3 = db.rerun_qa_job("req-bind", "android").expect("rerun 3");
    assert_eq!(r3["attempt"], 3);
    let (att3, lid3) = claim_and_start("android");
    assert_eq!(att3, 3);
    let run_id_mismatch = db
        .report_qa_attempt_with_evidence(
            Some("req-bind"),
            Some("android"),
            Some(3),
            &json!({
                "leaseId": lid3,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "1234abcd",
                "checkoutSha": "1234abcd",
                "artifactSha256": sha_a,
                "installedSha256": sha_a,
                "deviceId": "bind-android",
                "appQaRunId": "custom-wrong-run",
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
        )
        .expect("runId mismatch");
    assert_eq!(run_id_mismatch["verdict"], "BLOCKED");
    assert_eq!(run_id_mismatch["reasonCode"], "binding_mismatch");
    assert_eq!(run_id_mismatch["bindingChain"]["matched"], false);

    let r4 = db.rerun_qa_job("req-bind", "android").expect("rerun 4");
    assert_eq!(r4["attempt"], 4);
    let (att4, lid4) = claim_and_start("android");
    assert_eq!(att4, 4);
    let empty_req_tests = db
        .report_qa_attempt_with_evidence(
            Some("req-bind"),
            Some("android"),
            Some(4),
            &json!({
                "leaseId": lid4,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "1234abcd",
                "checkoutSha": "1234abcd",
                "deviceId": "bind-android",
                "artifactSha256": sha_a,
                "installedSha256": sha_a,
                "appQaRunId": "dq-req-bind-android-4",
                "requiredTestIds": [],
                "tests": []
            }),
        )
        .expect("empty required tests");
    assert_eq!(empty_req_tests["verdict"], "BLOCKED");
    assert_eq!(empty_req_tests["reasonCode"], "required_missing");
    assert_eq!(empty_req_tests["bindingChain"]["matched"], false);

    let r5 = db.rerun_qa_job("req-bind", "android").expect("rerun 5");
    assert_eq!(r5["attempt"], 5);
    let (att5, lid5) = claim_and_start("android");
    assert_eq!(att5, 5);
    let missing_run_id = db
        .report_qa_attempt_with_evidence(
            Some("req-bind"),
            Some("android"),
            Some(5),
            &json!({
                "leaseId": lid5,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "1234abcd",
                "checkoutSha": "1234abcd",
                "deviceId": "bind-android",
                "artifactSha256": sha_a,
                "installedSha256": sha_a,
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
        )
        .expect("missing appQaRunId");
    assert_eq!(missing_run_id["verdict"], "BLOCKED");
    assert_eq!(missing_run_id["reasonCode"], "binding_mismatch");
    assert_eq!(missing_run_id["bindingChain"]["matched"], false);

    for (missing, reason) in [
        ("deviceId", "binding_mismatch"),
        ("checkoutSha", "binding_mismatch"),
        ("builtCommitSha", "binding_mismatch"),
        ("artifactSha256", "binding_mismatch"),
        ("installedSha256", "binding_mismatch"),
        ("requiredTestIds", "required_missing"),
        ("tests", "required_missing"),
    ] {
        db.rerun_qa_job("req-bind", "android").expect("rerun");
        let (att, lid) = claim_and_start("android");
        let mut evidence = json!({
            "leaseId": lid,
            "nodeId": "node-bind-1",
            "verdict": "PASS",
            "deviceId": "bind-android",
            "builtCommitSha": "1234abcd",
            "checkoutSha": "1234abcd",
            "artifactSha256": sha_a,
            "installedSha256": sha_a,
            "appQaRunId": format!("dq-req-bind-android-{att}"),
            "requiredTestIds": ["smoke.launch"],
            "tests": [{"id": "smoke.launch", "status": "PASS"}]
        });
        evidence.as_object_mut().unwrap().remove(missing);
        let blocked = db
            .report_qa_attempt_with_evidence(Some("req-bind"), Some("android"), Some(att), &evidence)
            .expect("incomplete evidence");
        assert_eq!(blocked["verdict"], "BLOCKED", "{missing}");
        assert_eq!(blocked["reasonCode"], reason);
        assert_eq!(blocked["bindingChain"]["matched"], false);
    }

    let bad_digest = db.report_qa_attempt_with_evidence(
        Some("req-bind"),
        Some("ios"),
        Some(1),
        &json!({
            "verdict": "PASS",
            "resultSha256": "not-valid-hex",
        }),
    );
    assert!(matches!(
        bad_digest,
        Err(DbError::InvalidInput {
            code: "invalid_result_sha256",
            ..
        })
    ));

    let (ios_att1, ios_lid1) = claim_and_start("ios");
    assert_eq!(ios_att1, 1);
    let mut first_reason = true;
    for reason in CANONICAL_QA_REASON_CODES {
        let (att, lid) = if first_reason {
            first_reason = false;
            (ios_att1, ios_lid1.clone())
        } else {
            let rerun = db.rerun_qa_job("req-bind", "ios").expect("rerun ios");
            let expected_att = rerun["attempt"].as_i64().expect("att");
            let (claimed_att, claimed_lid) = claim_and_start("ios");
            assert_eq!(claimed_att, expected_att);
            (claimed_att, claimed_lid)
        };
        let rep = db
            .report_qa_attempt_with_evidence(
                Some("req-bind"),
                Some("ios"),
                Some(att),
                &json!({
                    "leaseId": lid,
                    "nodeId": "node-bind-1",
                    "verdict": "BLOCKED",
                    "reasonCode": reason,
                }),
            )
            .expect("canonical reason");
        assert_eq!(rep["reasonCode"], reason);
    }

    let bad_reason = db.report_qa_attempt_with_evidence(
        Some("req-bind"),
        Some("ios"),
        Some(1),
        &json!({
            "verdict": "BLOCKED",
            "reasonCode": "not_a_canonical_reason",
        }),
    );
    assert!(matches!(
        bad_reason,
        Err(DbError::InvalidInput {
            code: "invalid_reason_code",
            ..
        })
    ));
}

#[test]
fn qa_grouping_mismatch_discard_and_bounded_rooms_work_end_to_end() {
    let db = open_mem();

    let room = db
        .create_or_upsert_p4_room(&json!({
            "roomId": "room-pipe",
            "name": "Ship #142",
            "mode": "pipeline",
            "members": ["bot-chief", "bot-coder", "bot-qa"]
        }))
        .expect("create pipeline room");
    assert_eq!(room["maxHops"], 6);
    assert_eq!(room["turnSeq"], 0);
    assert_eq!(room["inRoomHandoff"], false);

    let first = db
        .create_or_group_qa_request(&json!({
            "requestId": "req-group-1",
            "projectId": "proj-g",
            "afRun": "run-g-1",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["ios", "android"],
            "botId": "bot-chief",
            "botNote": "Both platforms",
            "roomId": "room-pipe"
        }))
        .expect("first create");
    let CreateQaRequestOutcome::Created(first_req) = first else {
        panic!("expected Created");
    };
    assert_eq!(first_req["participants"], json!(["bot-chief"]));

    let grouped = db
        .create_or_group_qa_request(&json!({
            "projectId": "proj-g",
            "afRun": "run-g-1",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "botId": "bot-coder",
            "roomId": "room-pipe"
        }))
        .expect("grouped");
    let CreateQaRequestOutcome::Grouped(grouped_req) = grouped else {
        panic!("expected Grouped");
    };
    assert_eq!(grouped_req["requestId"], "req-group-1");
    assert_eq!(
        grouped_req["participants"],
        json!(["bot-chief", "bot-coder"])
    );

    let mismatch = db
        .create_or_group_qa_request(&json!({
            "projectId": "proj-g",
            "afRun": "run-g-1",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"],
            "botId": "bot-qa"
        }))
        .expect("mismatch outcome");
    assert!(matches!(
        mismatch,
        CreateQaRequestOutcome::SpecMismatch { .. }
    ));

    let room_after_qa = db.get_p4_room("room-pipe").expect("get room");
    assert_eq!(room_after_qa["hops"], 0);
    assert_eq!(room_after_qa["turnSeq"], 0);
    assert_eq!(room_after_qa["qaCount"], 1);

    let discarded = db.discard_qa_request("req-group-1").expect("discard draft");
    assert_eq!(discarded["state"], "closed");
    assert!(discarded["discardedAt"].as_str().is_some());

    let discard_again = db.discard_qa_request("req-group-1");
    assert!(matches!(
        discard_again,
        Err(DbError::Conflict {
            code: "qa_request_not_draft",
            ..
        })
    ));

    let stale_cas = db.advance_p4_room("room-pipe", &json!({ "turnSeq": 99 }));
    assert!(matches!(
        stale_cas,
        Err(DbError::Conflict {
            code: "turn_seq_conflict",
            ..
        })
    ));

    let step1 = db
        .advance_p4_room("room-pipe", &json!({ "turnSeq": 0, "brief": "step 1" }))
        .expect("advance 1");
    assert_eq!(step1["hops"], 1);
    assert_eq!(step1["turnSeq"], 1);
    assert_eq!(step1["turnOwner"], "bot-coder");
    assert_eq!(step1["inRoomHandoff"], true);

    let step2 = db
        .advance_p4_room(
            "room-pipe",
            &json!({ "turnSeq": 1, "toBotId": "bot-qa", "brief": "step 2" }),
        )
        .expect("advance 2");
    assert_eq!(step2["hops"], 2);
    assert_eq!(step2["turnOwner"], "bot-qa");

    let loop_edge = db
        .advance_p4_room(
            "room-pipe",
            &json!({ "turnSeq": 2, "toBotId": "bot-coder", "brief": "step 3" }),
        )
        .expect("advance 3");
    assert_eq!(loop_edge["hops"], 3);
    let halted = db
        .advance_p4_room(
            "room-pipe",
            &json!({ "turnSeq": 3, "toBotId": "bot-qa", "brief": "dup edge" }),
        )
        .expect("duplicate edge halts");
    assert_eq!(halted["state"], "HALTED_LOOP");

    let standup = db
        .create_or_upsert_p4_room(&json!({
            "roomId": "room-standup",
            "name": "Weekly Review",
            "mode": "standup",
            "members": ["bot-a", "bot-b"]
        }))
        .expect("create standup");
    assert_eq!(standup["standupNextIndex"], 0);

    let s1 = db
        .advance_p4_room(
            "room-standup",
            &json!({ "turnSeq": 0, "content": "Status A" }),
        )
        .expect("standup 1");
    assert_eq!(s1["standupNextIndex"], 1);
    assert_eq!(s1["state"], "TURN_ACTIVE");
    assert_eq!(s1["turnOwner"], "bot-b");
    assert_eq!(s1["hops"], 0);
    assert_eq!(s1["inRoomHandoff"], false);

    let s2 = db
        .advance_p4_room(
            "room-standup",
            &json!({ "turnSeq": 1, "content": "Status B" }),
        )
        .expect("standup 2");
    assert_eq!(s2["standupNextIndex"], 2);
    assert_eq!(s2["state"], "COMPLETED");
    assert!(s2["turnOwner"].is_null());
    assert_eq!(s2["handoffs"].as_array().expect("handoffs").len(), 0);

    let archived = db
        .archive_p4_room("room-standup", &json!({ "turnSeq": 2 }))
        .expect("archive");
    assert_eq!(archived["state"], "ARCHIVED");
    assert!(archived["archivedAt"].is_number());
    let active_list = db.list_p4_rooms_filtered(None, false).expect("list active");
    assert!(!active_list.iter().any(|r| r["roomId"] == "room-standup"));
}

#[test]
fn rearm_clears_stale_last_seen_mono_ms_so_old_nodes_go_offline_after_restart() {
    let path = temp_db_path("node-rearm-offline");
    let db1 = DeskDb::open(&path, Some(&migrations_dir())).expect("open 1");
    let reg = db1
        .register_qa_node(&json!({
            "nodeId": "node-restart-1",
            "sessionId": "sess-restart-1",
            "label": "Restart Node",
            "platforms": ["android"]
        }))
        .expect("register");
    assert_eq!(reg["online"], true);

    db1.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_nodes SET last_seen_at = '2020-01-01T00:00:00Z', last_seen_mono_ms = ?1
             WHERE node_id = 'node-restart-1'",
            [i64::MAX / 2],
        )?;
        Ok(())
    })
    .expect("backdate");

    let before_reopen = db1.list_qa_nodes().expect("list before reopen");
    assert_eq!(before_reopen["nodes"][0]["online"], false);
    assert_eq!(before_reopen["anyOnline"], false);
    db1.close().expect("close 1");

    let db2 = DeskDb::open(&path, Some(&migrations_dir())).expect("open 2");
    let cleared: Option<i64> = db2
        .with_conn(|conn| {
            conn.query_row(
                "SELECT last_seen_mono_ms FROM qa_nodes WHERE node_id = 'node-restart-1'",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("query mono");
    assert_eq!(cleared, None);

    let after_reopen = db2.list_qa_nodes().expect("list after reopen");
    assert_eq!(after_reopen["nodes"][0]["online"], false);
    assert_eq!(after_reopen["anyOnline"], false);
    db2.close().expect("close 2");
    let _ = fs::remove_file(&path);
}

#[test]
fn omitted_lease_id_is_rejected_for_actively_leased_attempts_across_all_endpoints() {
    let db = open_mem();
    db.register_qa_node(&json!({
        "nodeId": "node-fence-1",
        "sessionId": "sess-fence-1",
        "platforms": ["android", "ios"]
    }))
    .expect("register");
    db.create_qa_request(&json!({
        "requestId": "req-fence",
        "projectId": "proj-fence",
        "afRun": "run-fence",
        "commitSha": "abc1234",
        "requiredPlatforms": ["android", "ios"]
    }))
    .expect("create");
    db.approve_qa_request("req-fence", "owner", None)
        .expect("approve");

    let claimed = db
        .claim_qa_job(&json!({ "nodeId": "node-fence-1", "platforms": ["android"] }))
        .expect("claim");
    let lease_id = claimed["job"]["leaseId"].as_str().expect("leaseId");
    assert!(!lease_id.is_empty());

    let start_no_lease = db.start_qa_job_lease(
        Some("req-fence"),
        Some("android"),
        Some(1),
        &json!({ "nodeId": "node-fence-1" }),
    );
    assert!(matches!(
        start_no_lease,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let hb_no_lease = db.heartbeat_qa_job_lease(
        Some("req-fence"),
        Some("android"),
        Some(1),
        &json!({ "nodeId": "node-fence-1" }),
    );
    assert!(matches!(
        hb_no_lease,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let rel_no_lease = db.release_qa_job_lease(
        Some("req-fence"),
        Some("android"),
        Some(1),
        &json!({ "nodeId": "node-fence-1" }),
    );
    assert!(matches!(
        rel_no_lease,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let cancel_no_lease = db.cancel_ack_qa_job_lease(
        Some("req-fence"),
        Some("android"),
        Some(1),
        &json!({ "nodeId": "node-fence-1" }),
    );
    assert!(matches!(
        cancel_no_lease,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let report_no_lease = db.report_qa_attempt_with_evidence(
        Some("req-fence"),
        Some("android"),
        Some(1),
        &json!({ "verdict": "PASS" }),
    );
    assert!(matches!(
        report_no_lease,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let unleased_ios_report = db.report_qa_attempt_with_evidence(
        Some("req-fence"),
        Some("ios"),
        Some(1),
        &json!({ "verdict": "PASS" }),
    );
    assert!(matches!(
        unleased_ios_report,
        Err(DbError::Conflict {
            code: "lease_required",
            ..
        })
    ));
}
