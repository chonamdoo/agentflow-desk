use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::qa_nodes_leases::{CANONICAL_QA_REASON_CODES, now_mono_ms};
use af_desk_db::{CreateQaRequestOutcome, DbError, DeskDb};
use serde_json::json;

fn no_evidence_root() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "af-qa-no-evidence-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

fn attach_evidence(db: &DeskDb, request_id: &str, platform: &str, attempt: i64) -> PathBuf {
    use sha2::{Digest, Sha256};
    let root = no_evidence_root();
    for (artifact_id, bytes) in [
        ("summary.json", br#"{"status":"done"}"#.as_slice()),
        ("report.html", b"<p>report</p>".as_slice()),
    ] {
        let rel = format!("{request_id}/{platform}/{attempt}/{artifact_id}");
        let file = root.join(&rel);
        fs::create_dir_all(file.parent().expect("parent")).expect("mkdir evidence");
        fs::write(&file, bytes).expect("write evidence");
        db.record_qa_artifact_idempotent(af_desk_db::write::QaArtifactInput {
            request_id,
            platform,
            attempt,
            artifact_id,
            rel_path: &rel,
            sha256: &format!("{:x}", Sha256::digest(bytes)),
            bytes: i64::try_from(bytes.len()).expect("len"),
        })
        .expect("record evidence file");
    }
    root
}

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
    af_desk_db::test_support::seed_room_bots(&db1, &["b1"]);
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
            "platforms": ["android", "ios"],
            "simulators": [
                { "platform": "android", "udidOrAvd": "mac1-android" },
                { "platform": "ios", "udidOrAvd": "mac1-ios" }
            ]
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

    let re_claimed = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-1", "leaseTtlMs": 5000 }))
        .expect("idempotent reclaim");
    assert_eq!(re_claimed["job"]["leaseId"], lease_id);

    let other_reg = db
        .register_qa_node(&json!({
            "nodeId": "node-mac-2",
            "sessionId": "sess-mac-2",
            "label": "Second Node",
            "platforms": ["android"],
            "simulators": [
                { "platform": "android", "udidOrAvd": "mac2-android" }
            ]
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

    let started = db
        .start_qa_job_lease(
            Some("req-lease-1"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease2, "nodeId": "node-mac-2", "leaseTtlMs": 5000 }),
        )
        .expect("start");
    assert_eq!(started["state"], "running");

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
    let late_report = db.report_qa_attempt_with_evidence_files(
        Some("req-lease-1"),
        Some("android"),
        Some(1),
        &json!({
            "leaseId": lease2,
            "nodeId": "node-mac-2",
            "deviceId": "mac2-android",
            "verdict": "PASS",
            "builtCommitSha": "abcdef1234",
            "checkoutSha": "abcdef1234",
            "artifactSha256": valid_sha,
            "installedSha256": valid_sha,
            "appQaRunId": "dq-req-lease-1-android-1",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "mac2-android" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "mac2-android" }
            ]
        }),
        &no_evidence_root(),
    );
    assert!(matches!(
        late_report,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let recovery = json!({
        "leaseId": lease2,
        "nodeId": "node-mac-2",
        "verdict": "BLOCKED",
        "code": "interrupted",
        "reasonCode": "interrupted",
        "failedStep": "recovered_interrupted_attempt"
    });
    let recover = |body: &serde_json::Value| {
        db.report_qa_attempt_with_evidence_files(
            Some("req-lease-1"),
            Some("android"),
            Some(1),
            body,
            &no_evidence_root(),
        )
    };
    for (key, value) in [
        ("leaseId", "different-lease"),
        ("nodeId", "node-mac-1"),
        ("afRun", "other-run"),
        ("deviceId", "other-device"),
        ("verdict", "PASS"),
    ] {
        let mut invalid = recovery.clone();
        invalid[key] = json!(value);
        assert!(recover(&invalid).is_err(), "{key}");
    }
    let recovered = recover(&recovery).expect("same lease interrupted after expiry");
    assert_eq!(recovered["state"], "reported");
    assert_eq!(recovered["verdict"], "BLOCKED");
    assert_eq!(recovered["reasonCode"], "interrupted");
    assert_eq!(recover(&recovery).expect("replay recovery"), recovered);

    let rerun_att = db.rerun_qa_job("req-lease-1", "android").expect("rerun 2");
    assert_eq!(rerun_att["attempt"], 2);
    let claimed_2 = db
        .claim_qa_job(&json!({ "nodeId": "node-mac-2", "leaseTtlMs": 5000 }))
        .expect("claim 2");
    let lease3 = claimed_2["job"]["leaseId"]
        .as_str()
        .expect("lease3")
        .to_string();
    db.start_qa_job_lease(
        Some("req-lease-1"),
        Some("android"),
        Some(2),
        &json!({
            "leaseId": lease3,
            "nodeId": "node-mac-2",
            "deviceId": "mac2-android",
            "leaseTtlMs": 5000
        }),
    )
    .expect("start 2");

    let report_body = json!({
        "leaseId": lease3,
        "nodeId": "node-mac-2",
        "deviceId": "mac2-android",
        "devices": [{ "id": "mac2-android", "platform": "android" }],
        "verdict": "PASS",
        "builtCommitSha": "abcdef1234",
        "checkoutSha": "abcdef1234",
        "artifactSha256": valid_sha,
        "installedSha256": valid_sha,
        "appQaRunId": "dq-req-lease-1-android-2",
        "requiredTestIds": ["smoke.launch", "smoke.sync"],
        "tests": [
            { "id": "smoke.launch", "status": "PASS", "deviceId": "mac2-android" },
            { "id": "smoke.sync", "status": "PASS", "deviceId": "mac2-android" }
        ]
    });
    let evidence = attach_evidence(&db, "req-lease-1", "android", 2);
    let submit = |body: &serde_json::Value| {
        db.report_qa_attempt_with_evidence_files(
            Some("req-lease-1"),
            Some("android"),
            Some(2),
            body,
            &evidence,
        )
    };
    let valid_report = submit(&report_body).expect("valid report");
    assert_eq!(valid_report["state"], "reported");
    assert_eq!(valid_report["verdict"], "PASS");
    assert_eq!(valid_report["bindingChain"]["matched"], true);

    db.heartbeat_qa_node(&json!({
        "nodeId": "node-mac-2",
        "simulators": [{ "platform": "android", "udidOrAvd": "replacement-android" }]
    }))
    .expect("rotate devices after result was committed");
    let replay = submit(&report_body).expect("same result after device rotation");
    assert_eq!(replay, valid_report);
    let mut wrong_owner = report_body.clone();
    wrong_owner["nodeId"] = json!("node-mac-1");
    assert!(matches!(
        submit(&wrong_owner),
        Err(DbError::Forbidden {
            code: "lease_owner_mismatch",
            ..
        })
    ));

    let conflict = db.report_qa_attempt_with_evidence_files(
        Some("req-lease-1"),
        Some("android"),
        Some(2),
        &json!({
            "leaseId": lease3,
            "nodeId": "node-mac-2",
            "deviceId": "mac2-android",
            "verdict": "FAIL",
            "builtCommitSha": "abcdef1234",
            "checkoutSha": "abcdef1234",
            "artifactSha256": valid_sha,
            "installedSha256": valid_sha,
            "appQaRunId": "dq-req-lease-1-android-2",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "FAIL", "deviceId": "mac2-android" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "mac2-android" }
            ]
        }),
        &no_evidence_root(),
    );
    assert!(matches!(
        conflict,
        Err(DbError::Conflict {
            code: "result_conflict",
            ..
        })
    ));
    let _ = fs::remove_dir_all(&evidence);
}

#[test]
fn six_link_binding_chain_fails_closed_on_mismatches_and_validates_reason_codes() {
    let db = open_mem();
    db.register_qa_node(&json!({
        "nodeId": "node-bind-1",
        "sessionId": "sess-bind-1",
        "platforms": ["android", "ios"],
        "projectIds": ["proj-bind"],
        "simulators": [
            { "platform": "android", "udidOrAvd": "bind-android" },
            { "platform": "ios", "udidOrAvd": "bind-ios" }
        ]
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
        .report_qa_attempt_with_evidence_files(
            Some("req-bind"),
            Some("android"),
            Some(1),
            &json!({
                "leaseId": lid1,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "deadbeef",
                "artifactSha256": sha_a,
                "installedSha256": sha_a,
                "appQaRunId": "dq-req-bind-android-1",
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
            &no_evidence_root(),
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
        .report_qa_attempt_with_evidence_files(
            Some("req-bind"),
            Some("android"),
            Some(2),
            &json!({
                "leaseId": lid2,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "1234abcd",
                "artifactSha256": sha_a,
                "installedSha256": sha_b,
                "appQaRunId": "dq-req-bind-android-2",
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
            &no_evidence_root(),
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
        .report_qa_attempt_with_evidence_files(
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
                "appQaRunId": "custom-wrong-run",
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
            &no_evidence_root(),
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
        .report_qa_attempt_with_evidence_files(
            Some("req-bind"),
            Some("android"),
            Some(4),
            &json!({
                "leaseId": lid4,
                "nodeId": "node-bind-1",
                "deviceId": "bind-android",
                "verdict": "PASS",
                "builtCommitSha": "1234abcd",
                "checkoutSha": "1234abcd",
                "artifactSha256": sha_a,
                "installedSha256": sha_a,
                "appQaRunId": "dq-req-bind-android-4",
                "requiredTestIds": [],
                "tests": []
            }),
            &no_evidence_root(),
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
        .report_qa_attempt_with_evidence_files(
            Some("req-bind"),
            Some("android"),
            Some(5),
            &json!({
                "leaseId": lid5,
                "nodeId": "node-bind-1",
                "verdict": "PASS",
                "builtCommitSha": "1234abcd",
                "artifactSha256": sha_a,
                "installedSha256": sha_a,
                "requiredTestIds": ["t1"],
                "tests": [{ "id": "t1", "status": "PASS" }]
            }),
            &no_evidence_root(),
        )
        .expect("missing appQaRunId");
    assert_eq!(missing_run_id["verdict"], "BLOCKED");
    assert_eq!(missing_run_id["reasonCode"], "binding_mismatch");
    assert_eq!(missing_run_id["bindingChain"]["matched"], false);

    let bad_digest = db.report_qa_attempt_with_evidence_files(
        Some("req-bind"),
        Some("ios"),
        Some(1),
        &json!({
            "verdict": "PASS",
            "resultSha256": "not-valid-hex",
        }),
        &no_evidence_root(),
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
            .report_qa_attempt_with_evidence_files(
                Some("req-bind"),
                Some("ios"),
                Some(att),
                &json!({
                    "leaseId": lid,
                    "nodeId": "node-bind-1",
                    "verdict": "BLOCKED",
                    "reasonCode": reason,
                }),
                &no_evidence_root(),
            )
            .expect("canonical reason");
        assert_eq!(rep["reasonCode"], reason);
    }

    let bad_reason = db.report_qa_attempt_with_evidence_files(
        Some("req-bind"),
        Some("ios"),
        Some(1),
        &json!({
            "verdict": "BLOCKED",
            "reasonCode": "not_a_canonical_reason",
        }),
        &no_evidence_root(),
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
    af_desk_db::test_support::seed_room_bots(
        &db,
        &["bot-chief", "bot-coder", "bot-qa", "bot-a", "bot-b"],
    );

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

    let report_no_lease = db.report_qa_attempt_with_evidence_files(
        Some("req-fence"),
        Some("android"),
        Some(1),
        &json!({ "verdict": "PASS" }),
        &no_evidence_root(),
    );
    assert!(matches!(
        report_no_lease,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let unleased_ios_report = db.report_qa_attempt_with_evidence_files(
        Some("req-fence"),
        Some("ios"),
        Some(1),
        &json!({ "verdict": "PASS" }),
        &no_evidence_root(),
    );
    assert!(matches!(
        unleased_ios_report,
        Err(DbError::Conflict {
            code: "lease_required",
            ..
        })
    ));
}

#[test]
fn commit_time_revalidation_rejects_foreign_device_null_platform_missing_device_and_expired_lease()
{
    let db = open_mem();
    let sha = "a".repeat(64);
    db.register_qa_node(&json!({
        "nodeId": "node-rd799",
        "sessionId": "sess-rd799",
        "platforms": ["android"],
        "projectIds": ["proj-rd799"],
        "simulators": [
            { "platform": "android", "udidOrAvd": "device-a", "name": "Device A" }
        ]
    }))
    .expect("register");
    db.create_qa_request(&json!({
        "requestId": "req-rd799",
        "projectId": "proj-rd799",
        "afRun": "run-rd799",
        "commitSha": "abcdef1234",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("create");
    db.approve_qa_request("req-rd799", "owner", None)
        .expect("approve");

    let claimed = db
        .claim_qa_job(&json!({
            "nodeId": "node-rd799",
            "platforms": ["android"],
            "leaseTtlMs": 30_000
        }))
        .expect("claim");
    let lease_1 = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    db.start_qa_job_lease(
        Some("req-rd799"),
        Some("android"),
        Some(1),
        &json!({ "leaseId": lease_1, "nodeId": "node-rd799", "deviceId": "device-a", "leaseTtlMs": 30_000 }),
    )
    .expect("start");

    let base_report = |extra: serde_json::Value| {
        let mut body = json!({
            "leaseId": lease_1,
            "nodeId": "node-rd799",
            "afRun": "run-rd799",
            "verdict": "PASS",
            "builtCommitSha": "abcdef1234",
            "checkoutSha": "abcdef1234",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-rd799-android-1",
            "deviceId": "device-a",
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "device-a" }]
        });
        if let (Some(dst), Some(src)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        body
    };

    let counterexamples = [
        (
            "foreign_top_device",
            base_report(json!({ "deviceId": "device-b" })),
        ),
        (
            "mixed_devices_foreign_null_platform",
            base_report(json!({
                "devices": [
                    { "id": "device-a", "platform": "android" },
                    { "id": "device-b", "platform": null }
                ]
            })),
        ),
        (
            "devices_same_id_null_platform",
            base_report(json!({
                "devices": [{ "id": "device-a", "platform": null }]
            })),
        ),
        (
            "devices_missing_id_entry",
            base_report(json!({
                "devices": [
                    { "id": "device-a", "platform": "android" },
                    { "platform": "android" }
                ]
            })),
        ),
        (
            "devices_missing_platform_with_foreign",
            base_report(json!({
                "devices": [{ "id": "device-b" }]
            })),
        ),
        (
            "devices_other_platform_mixed",
            base_report(json!({
                "devices": [
                    { "id": "device-a", "platform": "android" },
                    { "id": "device-b", "platform": "ios" }
                ]
            })),
        ),
        (
            "devices_null_entry",
            base_report(json!({
                "devices": [{ "id": "device-a", "platform": "android" }, null]
            })),
        ),
        ("devices_empty_array", base_report(json!({ "devices": [] }))),
        (
            "tests_foreign_device",
            base_report(json!({
                "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "device-b" }]
            })),
        ),
        (
            "tests_null_device",
            base_report(json!({
                "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": null }]
            })),
        ),
        ("wrong_af_run", base_report(json!({ "afRun": "run-other" }))),
    ];

    for (label, payload) in counterexamples {
        let res = db.report_qa_attempt_with_evidence_files(
            Some("req-rd799"),
            Some("android"),
            Some(1),
            &payload,
            &no_evidence_root(),
        );
        assert!(
            matches!(
                res,
                Err(DbError::Conflict {
                    code: "report_target_mismatch",
                    ..
                })
            ),
            "{label} must fail 409 report_target_mismatch, got {res:?}"
        );
    }

    let rd799_evidence = attach_evidence(&db, "req-rd799", "android", 1);
    let valid_pass = db
        .report_qa_attempt_with_evidence_files(
            Some("req-rd799"),
            Some("android"),
            Some(1),
            &base_report(json!({
                "devices": [{ "id": "device-a", "platform": "android" }]
            })),
            &rd799_evidence,
        )
        .expect("matching device-a control must pass");
    assert_eq!(valid_pass["state"], "reported");
    assert_eq!(valid_pass["verdict"], "PASS");
    assert_eq!(valid_pass["bindingChain"]["matched"], true);

    let rerun = db.rerun_qa_job("req-rd799", "android").expect("rerun 2");
    assert_eq!(rerun["attempt"], 2);
    let claimed_2 = db
        .claim_qa_job(&json!({
            "nodeId": "node-rd799",
            "platforms": ["android"],
            "leaseTtlMs": 30_000
        }))
        .expect("claim 2");
    let lease_2 = claimed_2["job"]["leaseId"]
        .as_str()
        .expect("lease2")
        .to_string();
    db.start_qa_job_lease(
        Some("req-rd799"),
        Some("android"),
        Some(2),
        &json!({ "leaseId": lease_2, "nodeId": "node-rd799", "deviceId": "device-a", "leaseTtlMs": 30_000 }),
    )
    .expect("start 2");

    let expired_rows = db
        .with_conn(|conn| {
            let attempts = conn.execute(
                "UPDATE qa_attempts SET lease_expires_mono_ms = 0 \
                 WHERE request_id = 'req-rd799' AND platform = 'android' AND attempt = 2",
                [],
            )?;
            let leases = conn.execute(
                "UPDATE qa_job_leases SET expires_mono_ms = 0 WHERE lease_id = ?1",
                [&lease_2],
            )?;
            Ok((attempts, leases))
        })
        .expect("expire lease 2");
    assert_eq!(expired_rows, (1, 1));
    let expired_res = db.report_qa_attempt_with_evidence_files(
        Some("req-rd799"),
        Some("android"),
        Some(2),
        &json!({
            "leaseId": lease_2,
            "nodeId": "node-rd799",
            "afRun": "run-rd799",
            "verdict": "PASS",
            "builtCommitSha": "abcdef1234",
            "checkoutSha": "abcdef1234",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-rd799-android-2",
            "deviceId": "device-a",
            "devices": [{ "id": "device-a", "platform": "android" }],
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "device-a" }]
        }),
        &no_evidence_root(),
    );
    assert!(
        matches!(
            expired_res,
            Err(DbError::Conflict {
                code: "stale_lease",
                ..
            })
        ),
        "expired lease report must fail 409 stale_lease, got {expired_res:?}"
    );
    let req_after = db.get_qa_request("req-rd799").expect("get after expiry");
    let att2 = req_after["attempts"]
        .as_array()
        .expect("attempts")
        .iter()
        .find(|a| a["attempt"] == 2)
        .expect("attempt 2");
    assert_eq!(att2["state"], "unknown");
    assert_eq!(att2["verdict"], "unknown");
    assert_eq!(att2["code"], "lease_expired");
    let _ = fs::remove_dir_all(&rd799_evidence);
}

#[test]
fn commit_time_revalidation_enforces_exact_expiry_boundary_node_revocation_device_drop_and_multi_device_pinning()
 {
    let db = open_mem();
    let sha = "e".repeat(64);
    db.register_qa_node(&json!({
        "nodeId": "node-multi",
        "sessionId": "sess-multi",
        "platforms": ["android"],
        "projectIds": ["proj-multi"],
        "simulators": [
            { "platform": "android", "udidOrAvd": "dev-1", "name": "Dev 1" },
            { "platform": "android", "udidOrAvd": "dev-2", "name": "Dev 2" }
        ]
    }))
    .expect("register multi");
    db.create_qa_request(&json!({
        "requestId": "req-multi",
        "projectId": "proj-multi",
        "afRun": "run-multi",
        "commitSha": "1234567890abcdef",
        "suiteId": "af-mobile-smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("create");
    db.approve_qa_request("req-multi", "owner", None)
        .expect("approve");

    let c1 = db
        .claim_qa_job(
            &json!({ "nodeId": "node-multi", "platforms": ["android"], "leaseTtlMs": 30_000 }),
        )
        .expect("claim 1");
    assert_eq!(
        c1["job"]["requiredTestIds"],
        json!(["smoke.launch", "smoke.sync"])
    );
    let l1 = c1["job"]["leaseId"].as_str().expect("l1").to_string();

    let missing_dev_start = db.start_qa_job_lease(
        Some("req-multi"),
        Some("android"),
        Some(1),
        &json!({ "leaseId": l1, "nodeId": "node-multi", "leaseTtlMs": 30_000 }),
    );
    assert!(matches!(
        missing_dev_start,
        Err(DbError::Conflict {
            code: "report_target_mismatch",
            ..
        })
    ));

    db.start_qa_job_lease(
        Some("req-multi"),
        Some("android"),
        Some(1),
        &json!({ "leaseId": l1, "nodeId": "node-multi", "deviceId": "dev-2", "leaseTtlMs": 30_000 }),
    )
    .expect("start on dev-2");

    let wrong_dev_report = db.report_qa_attempt_with_evidence_files(
        Some("req-multi"),
        Some("android"),
        Some(1),
        &json!({
            "leaseId": l1,
            "nodeId": "node-multi",
            "afRun": "run-multi",
            "verdict": "PASS",
            "deviceId": "dev-1",
            "builtCommitSha": "1234567890abcdef",
            "checkoutSha": "1234567890abcdef",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-multi-android-1",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "dev-1" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "dev-1" }
            ]
        }),
        &no_evidence_root(),
    );
    assert!(matches!(
        wrong_dev_report,
        Err(DbError::Conflict {
            code: "report_target_mismatch",
            ..
        })
    ));

    let deadline_mono: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT lease_expires_mono_ms FROM qa_attempts WHERE request_id = 'req-multi' AND platform = 'android' AND attempt = 1",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("deadline");

    let shrunk_catalog = af_desk_db::test_support::report_qa_attempt_with_evidence_at(
        &db,
        Some("req-multi"),
        Some("android"),
        Some(1),
        &json!({
            "leaseId": l1,
            "nodeId": "node-multi",
            "afRun": "run-multi",
            "verdict": "PASS",
            "deviceId": "dev-2",
            "devices": [{ "id": "dev-2", "platform": "android" }],
            "builtCommitSha": "1234567890abcdef",
            "checkoutSha": "1234567890abcdef",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-multi-android-1",
            "requiredTestIds": ["smoke.launch"],
            "tests": [{ "id": "smoke.launch", "status": "PASS", "deviceId": "dev-2" }]
        }),
        deadline_mono - 1,
    )
    .expect("shrunk catalog blocked");
    assert_eq!(shrunk_catalog["verdict"], "BLOCKED");
    assert_eq!(shrunk_catalog["code"], "suite_mismatch");

    db.rerun_qa_job("req-multi", "android").expect("rerun 2");
    let c2 = db
        .claim_qa_job(
            &json!({ "nodeId": "node-multi", "platforms": ["android"], "leaseTtlMs": 30_000 }),
        )
        .expect("claim 2");
    let l2 = c2["job"]["leaseId"].as_str().expect("l2").to_string();
    db.start_qa_job_lease(
        Some("req-multi"),
        Some("android"),
        Some(2),
        &json!({ "leaseId": l2, "nodeId": "node-multi", "deviceId": "dev-2", "leaseTtlMs": 30_000 }),
    )
    .expect("start 2");
    let deadline_2: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT lease_expires_mono_ms FROM qa_attempts WHERE request_id = 'req-multi' AND platform = 'android' AND attempt = 2",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("deadline 2");

    let exact_expiry = af_desk_db::test_support::report_qa_attempt_with_evidence_at(
        &db,
        Some("req-multi"),
        Some("android"),
        Some(2),
        &json!({
            "leaseId": l2,
            "nodeId": "node-multi",
            "afRun": "run-multi",
            "verdict": "PASS",
            "deviceId": "dev-2",
            "devices": [{ "id": "dev-2", "platform": "android" }],
            "builtCommitSha": "1234567890abcdef",
            "checkoutSha": "1234567890abcdef",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-multi-android-2",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "dev-2" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "dev-2" }
            ]
        }),
        deadline_2,
    );
    assert!(matches!(
        exact_expiry,
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    db.rerun_qa_job("req-multi", "android").expect("rerun 3");
    let c3 = db
        .claim_qa_job(
            &json!({ "nodeId": "node-multi", "platforms": ["android"], "leaseTtlMs": 30_000 }),
        )
        .expect("claim 3");
    let l3 = c3["job"]["leaseId"].as_str().expect("l3").to_string();
    db.start_qa_job_lease(
        Some("req-multi"),
        Some("android"),
        Some(3),
        &json!({ "leaseId": l3, "nodeId": "node-multi", "deviceId": "dev-2", "leaseTtlMs": 30_000 }),
    )
    .expect("start 3");
    db.heartbeat_qa_node(&json!({
        "nodeId": "node-multi",
        "simulators": [{ "platform": "android", "udidOrAvd": "dev-1", "name": "Dev 1" }]
    }))
    .expect("drop dev-2");
    let dropped_device_report = db.report_qa_attempt_with_evidence_files(
        Some("req-multi"),
        Some("android"),
        Some(3),
        &json!({
            "leaseId": l3,
            "nodeId": "node-multi",
            "afRun": "run-multi",
            "verdict": "PASS",
            "deviceId": "dev-2",
            "devices": [{ "id": "dev-2", "platform": "android" }],
            "builtCommitSha": "1234567890abcdef",
            "checkoutSha": "1234567890abcdef",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-multi-android-3",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "dev-2" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "dev-2" }
            ]
        }),
        &no_evidence_root(),
    );
    assert!(matches!(
        dropped_device_report,
        Err(DbError::Conflict {
            code: "report_target_mismatch",
            ..
        })
    ));

    db.heartbeat_qa_node(&json!({
        "nodeId": "node-multi",
        "simulators": [{ "platform": "android", "udidOrAvd": "dev-2", "name": "Dev 2" }]
    }))
    .expect("restore dev-2");
    db.revoke_qa_node_by_session_id("sess-multi")
        .expect("revoke node");
    let revoked_node_report = db.report_qa_attempt_with_evidence_files(
        Some("req-multi"),
        Some("android"),
        Some(3),
        &json!({
            "leaseId": l3,
            "nodeId": "node-multi",
            "afRun": "run-multi",
            "verdict": "PASS",
            "deviceId": "dev-2",
            "devices": [{ "id": "dev-2", "platform": "android" }],
            "builtCommitSha": "1234567890abcdef",
            "checkoutSha": "1234567890abcdef",
            "artifactSha256": sha,
            "installedSha256": sha,
            "appQaRunId": "dq-req-multi-android-3",
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": "dev-2" },
                { "id": "smoke.sync", "status": "PASS", "deviceId": "dev-2" }
            ]
        }),
        &no_evidence_root(),
    );
    assert!(matches!(
        revoked_node_report,
        Err(DbError::Forbidden {
            code: "qa_node_revoked",
            ..
        })
    ));
}

#[test]
fn interrupted_recovery_rejects_evidence_metadata_with_stale_lease() {
    let db = open_mem();
    db.register_qa_node(&json!({
        "nodeId": "node-int-ev",
        "sessionId": "sess-int-ev",
        "platforms": ["android"],
        "projectIds": ["proj-int-ev"],
        "simulators": [
            { "platform": "android", "udidOrAvd": "int-ev-android" }
        ]
    }))
    .expect("register node");
    db.create_qa_request(&json!({
        "requestId": "req-int-ev",
        "projectId": "proj-int-ev",
        "afRun": "run-int-ev",
        "commitSha": "abcdef1234",
        "suiteId": "af-mobile-smoke",
        "requiredPlatforms": ["android"]
    }))
    .expect("create request");
    db.approve_qa_request("req-int-ev", "owner", None)
        .expect("approve");

    let claimed = db
        .claim_qa_job(&json!({ "nodeId": "node-int-ev", "leaseTtlMs": 5000 }))
        .expect("claim");
    let lease_id = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    db.start_qa_job_lease(
        Some("req-int-ev"),
        Some("android"),
        Some(1),
        &json!({
            "leaseId": lease_id,
            "nodeId": "node-int-ev",
            "deviceId": "int-ev-android",
            "leaseTtlMs": 5000
        }),
    )
    .expect("start");

    let (exp_pre, exp_run) = db
        .sweep_expired_qa_leases_at(now_mono_ms() + 100_000)
        .expect("expire running lease");
    assert_eq!(exp_pre, 0);
    assert_eq!(exp_run, 1);

    let after_expiry = db.get_qa_request("req-int-ev").expect("get after expiry");
    assert_eq!(after_expiry["attempts"][0]["state"], "unknown");
    assert_eq!(after_expiry["attempts"][0]["verdict"], "unknown");
    assert_eq!(after_expiry["attempts"][0]["reasonCode"], "interrupted");
    assert_eq!(after_expiry["attempts"][0]["leaseId"], lease_id);
    assert!(after_expiry["attempts"][0]["cancelRequestedAt"].is_null());

    let recovery = json!({
        "leaseId": lease_id,
        "nodeId": "node-int-ev",
        "verdict": "BLOCKED",
        "code": "interrupted",
        "reasonCode": "interrupted",
        "failedStep": "recovered_interrupted_attempt"
    });
    let recover = |body: &serde_json::Value| {
        db.report_qa_attempt_with_evidence_files(
            Some("req-int-ev"),
            Some("android"),
            Some(1),
            body,
            &no_evidence_root(),
        )
    };

    let valid_sha = "a".repeat(64);
    let evidence_cases = [
        ("built_commit_sha", "builtCommitSha", json!("abcdef1234")),
        ("checkout_sha", "checkoutSha", json!("abcdef1234")),
        ("artifact_sha256", "artifactSha256", json!(valid_sha)),
        ("installed_sha256", "installedSha256", json!(valid_sha)),
        (
            "app_qa_run_id",
            "appQaRunId",
            json!("dq-req-int-ev-android-1"),
        ),
        (
            "required_test_ids",
            "requiredTestIds",
            json!(["smoke.launch"]),
        ),
        ("required_test_ids_empty", "requiredTestIds", json!([])),
        (
            "required_test_ids_non_array",
            "requiredTestIds",
            json!("smoke.launch"),
        ),
        (
            "required_test_ids_blank_entry",
            "requiredTestIds",
            json!([""]),
        ),
        (
            "tests",
            "tests",
            json!([{ "id": "smoke.launch", "status": "PASS", "deviceId": "int-ev-android" }]),
        ),
        ("tests_empty", "tests", json!([])),
    ];

    for (label, key, value) in evidence_cases {
        let mut with_evidence = recovery.clone();
        with_evidence[key] = value;
        let res = recover(&with_evidence);
        assert!(
            matches!(
                res,
                Err(DbError::Conflict {
                    code: "stale_lease",
                    ..
                })
            ),
            "{label} ({key}) must be rejected with stale_lease, got {res:?}"
        );
        let unchanged = db.get_qa_request("req-int-ev").expect("get unchanged");
        assert_eq!(unchanged["attempts"][0]["state"], "unknown", "{label}");
        assert_eq!(unchanged["attempts"][0]["verdict"], "unknown", "{label}");
    }

    let recovered = recover(&recovery).expect("plain interrupted recovery must succeed");
    assert_eq!(recovered["state"], "reported");
    assert_eq!(recovered["verdict"], "BLOCKED");
    assert_eq!(recovered["code"], "interrupted");
    assert_eq!(recovered["reasonCode"], "interrupted");
}

#[test]
fn list_qa_requests_matching_filters_rows_and_preserves_hydrated_json() {
    let db = open_mem();
    db.register_qa_node(&json!({
        "nodeId": "node-list-filter",
        "sessionId": "sess-list-filter",
        "platforms": ["android"],
        "projectIds": ["proj-keep"],
        "simulators": [{ "platform": "android", "udidOrAvd": "emu-list-filter" }]
    }))
    .expect("register node");

    for (request_id, project_id, af_run, commit_sha) in [
        ("req-keep-1", "proj-keep", "run-keep", "aaaa1111"),
        ("req-keep-2", "proj-keep", "run-keep", "bbbb2222"),
        ("req-drop-run", "proj-keep", "run-drop", "cccc3333"),
        ("req-drop-proj", "proj-drop", "run-keep", "dddd4444"),
    ] {
        db.create_qa_request(&json!({
            "requestId": request_id,
            "projectId": project_id,
            "afRun": af_run,
            "commitSha": commit_sha,
            "requiredPlatforms": ["android"]
        }))
        .expect("create request");
        db.approve_qa_request(request_id, "owner", None)
            .expect("approve request");
    }

    let keep = |item: &serde_json::Value| {
        item.get("projectId").and_then(serde_json::Value::as_str) == Some("proj-keep")
            && item.get("afRun").and_then(serde_json::Value::as_str) == Some("run-keep")
    };

    let full = db.list_qa_requests().expect("list_qa_requests");
    let expected: Vec<_> = full.into_iter().filter(|item| keep(item)).collect();
    let filtered = db
        .list_qa_requests_matching(keep)
        .expect("list_qa_requests_matching");

    assert_eq!(filtered.len(), 2);
    assert!(
        filtered
            .iter()
            .any(|item| item["requestId"] == "req-keep-1")
    );
    assert!(
        filtered
            .iter()
            .any(|item| item["requestId"] == "req-keep-2")
    );
    assert!(
        !filtered
            .iter()
            .any(|item| item["requestId"] == "req-drop-run" || item["requestId"] == "req-drop-proj")
    );
    assert!(filtered.iter().all(|item| item["nodeOnline"] == true));
    assert!(filtered.iter().all(|item| {
        item["attempts"]
            .as_array()
            .is_some_and(|attempts| !attempts.is_empty())
    }));
    assert_eq!(filtered, expected);
}

#[test]
fn qa_request_after_git_rechecks_archive_path_and_projection_transition_atomically() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-qa-after-git-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let arch_dir = root.join("arch-repo");
    let moved_dir = root.join("moved-repo");
    let ok_dir = root.join("ok-repo");
    let race_dir = root.join("race-repo");
    let other_dir = root.join("other-repo");
    for d in [
        &data_dir, &arch_dir, &moved_dir, &ok_dir, &race_dir, &other_dir,
    ] {
        std::fs::create_dir_all(d).expect("mkdir");
    }
    let db = open_mem();

    let git_head_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let proj_pr_sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let pid_arch = db
        .create_project(&json!({ "name": "ArchAfterGit", "path": arch_dir.display().to_string() }))
        .expect("create arch project")
        .0
        .id;
    db.archive_project(&pid_arch).expect("archive project");
    let err = db
        .create_or_group_qa_request_with_projection_after_git(
            &json!({
                "requestId": "req-after-git-archived",
                "projectId": pid_arch,
                "afRun": "run-archived",
                "requiredPlatforms": ["android"]
            }),
            &data_dir,
            arch_dir.to_str().expect("utf8"),
            git_head_sha,
        )
        .expect_err("archived project must be refused at write time");
    assert!(
        matches!(
            err,
            DbError::Conflict {
                code: "project_archived",
                ..
            }
        ),
        "unexpected error: {err:?}"
    );

    let pid_moved = db
        .create_project(
            &json!({ "name": "MovedAfterGit", "path": moved_dir.display().to_string() }),
        )
        .expect("create moved project")
        .0
        .id;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET path = ?1 WHERE id = ?2",
            rusqlite::params![other_dir.display().to_string(), pid_moved],
        )?;
        Ok(())
    })
    .expect("update project path");
    let err = db
        .create_or_group_qa_request_with_projection_after_git(
            &json!({
                "requestId": "req-after-git-moved",
                "projectId": pid_moved,
                "afRun": "run-moved",
                "requiredPlatforms": ["android"]
            }),
            &data_dir,
            moved_dir.to_str().expect("utf8"),
            git_head_sha,
        )
        .expect_err("moved project path must reject stale git sha");
    assert!(
        matches!(
            err,
            DbError::Conflict {
                code: "commit_sha_unavailable",
                ..
            }
        ),
        "unexpected error: {err:?}"
    );

    let pid_ok = db
        .create_project(&json!({ "name": "OkAfterGit", "path": ok_dir.display().to_string() }))
        .expect("create ok project")
        .0
        .id;
    let created = db
        .create_or_group_qa_request_with_projection_after_git(
            &json!({
                "requestId": "req-after-git-ok",
                "projectId": pid_ok,
                "afRun": "run-ok",
                "requiredPlatforms": ["android"]
            }),
            &data_dir,
            ok_dir.to_str().expect("utf8"),
            git_head_sha,
        )
        .expect("untracked unarchived matching path succeeds");
    match created {
        af_desk_db::CreateQaRequestOutcome::Created(val) => {
            assert_eq!(val["commitSha"], git_head_sha);
        }
        other => panic!("expected Created, got {other:?}"),
    }

    let proj_db = data_dir.join("projection.db");
    let conn = rusqlite::Connection::open(&proj_db).expect("open projection.db");
    conn.execute_batch(
        "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT NOT NULL);
         CREATE TABLE runs (project TEXT NOT NULL, run TEXT NOT NULL, PRIMARY KEY (project, run));
         CREATE TABLE cards (project TEXT NOT NULL, key TEXT NOT NULL, PRIMARY KEY (project, key));
         CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
    )
    .expect("init projection schema");
    conn.execute(
        "INSERT INTO projects (id, path) VALUES (?1, ?2)",
        rusqlite::params!["af-race-proj", race_dir.display().to_string()],
    )
    .expect("insert project");
    conn.execute(
        "INSERT INTO meta (k, v) VALUES (?1, ?2)",
        rusqlite::params![
            "project_board:af-race-proj",
            json!({ "prs": [{ "run": "run-with-pr", "sha": proj_pr_sha }] }).to_string()
        ],
    )
    .expect("insert board");
    drop(conn);

    let pid_race = db
        .create_project(&json!({ "name": "RaceAfterGit", "path": race_dir.display().to_string() }))
        .expect("create race project")
        .0
        .id;
    let tracked_ok = db
        .create_or_group_qa_request_with_projection_after_git(
            &json!({
                "requestId": "req-after-git-tracked-pr",
                "projectId": pid_race,
                "afRun": "run-with-pr",
                "requiredPlatforms": ["android"]
            }),
            &data_dir,
            race_dir.to_str().expect("utf8"),
            git_head_sha,
        )
        .expect("projection transition must use pr sha instead of mismatch");
    match tracked_ok {
        af_desk_db::CreateQaRequestOutcome::Created(val) => {
            assert_eq!(val["commitSha"], proj_pr_sha);
        }
        other => panic!("expected Created, got {other:?}"),
    }

    let tracked_no_pr = db
        .create_or_group_qa_request_with_projection_after_git(
            &json!({
                "requestId": "req-after-git-tracked-nopr",
                "projectId": pid_race,
                "afRun": "run-no-pr",
                "requiredPlatforms": ["android"]
            }),
            &data_dir,
            race_dir.to_str().expect("utf8"),
            git_head_sha,
        )
        .expect_err("projection transition without pr must return pr_required");
    assert!(
        matches!(
            tracked_no_pr,
            DbError::Conflict {
                code: "pr_required",
                ..
            }
        ),
        "unexpected error: {tracked_no_pr:?}"
    );

    let persisted = db.list_qa_requests().expect("list qa requests");
    assert_eq!(
        persisted.len(),
        2,
        "only valid requests must persist: {persisted:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
