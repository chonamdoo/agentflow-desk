use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const COMMIT: &str = "abcdef1234";

fn evidence_root(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "af-qa-report-evidence-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn setup(request_id: &str) -> DeskDb {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open_in_memory");
    db.register_qa_node(&json!({
        "nodeId": "node-ev",
        "sessionId": "sess-ev",
        "platforms": ["android"],
        "projectIds": ["proj-ev"],
        "simulators": [{ "platform": "android", "udidOrAvd": "device-ev" }]
    }))
    .expect("register");
    db.create_qa_request(&json!({
        "requestId": request_id,
        "projectId": "proj-ev",
        "afRun": "run-ev",
        "commitSha": COMMIT,
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("create");
    db.approve_qa_request(request_id, "owner", None)
        .expect("approve");
    db
}

fn claim_and_start(db: &DeskDb, request_id: &str, attempt: i64) -> String {
    let claimed = db
        .claim_qa_job(
            &json!({ "nodeId": "node-ev", "platforms": ["android"], "leaseTtlMs": 60_000 }),
        )
        .expect("claim");
    assert_eq!(claimed["job"]["attempt"], attempt);
    let lease = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    db.start_qa_job_lease(
        Some(request_id),
        Some("android"),
        Some(attempt),
        &json!({ "leaseId": lease, "nodeId": "node-ev", "deviceId": "device-ev", "leaseTtlMs": 60_000 }),
    )
    .expect("start");
    lease
}

fn bound_report(request_id: &str, attempt: i64, lease: &str, verdict: &str) -> Value {
    let art = "e".repeat(64);
    json!({
        "leaseId": lease,
        "nodeId": "node-ev",
        "deviceId": "device-ev",
        "verdict": verdict,
        "builtCommitSha": COMMIT,
        "checkoutSha": COMMIT,
        "artifactSha256": art,
        "installedSha256": art,
        "appQaRunId": format!("dq-{request_id}-android-{attempt}"),
        "requiredTestIds": ["smoke.launch"],
        "tests": [{ "id": "smoke.launch", "status": verdict }]
    })
}

fn write_evidence(
    db: &DeskDb,
    root: &Path,
    request_id: &str,
    attempt: i64,
    artifact_id: &str,
    bytes: &[u8],
) -> PathBuf {
    let rel = format!("{request_id}/android/{attempt}/{artifact_id}");
    let file = root.join(&rel);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir evidence");
    std::fs::write(&file, bytes).expect("write evidence");
    db.record_qa_artifact_idempotent(af_desk_db::write::QaArtifactInput {
        request_id,
        platform: "android",
        attempt,
        artifact_id,
        rel_path: &rel,
        sha256: &format!("{:x}", Sha256::digest(bytes)),
        bytes: i64::try_from(bytes.len()).expect("len"),
    })
    .expect("record evidence file");
    file
}

fn report(
    db: &DeskDb,
    request_id: &str,
    attempt: i64,
    body: &Value,
    root: &Path,
) -> Result<Value, DbError> {
    db.report_qa_attempt_with_evidence_files(
        Some(request_id),
        Some("android"),
        Some(attempt),
        body,
        root,
    )
}

fn assert_evidence_missing(res: Result<Value, DbError>, label: &str) {
    assert!(
        matches!(
            res,
            Err(DbError::Conflict {
                code: "evidence_missing",
                ..
            })
        ),
        "{label} must be rejected with 409 evidence_missing, got {res:?}"
    );
}

#[test]
fn af_run_pass_and_fail_need_intact_summary_json_and_report_evidence() {
    for verdict in ["PASS", "FAIL"] {
        let rid = format!("req-ev-{}", verdict.to_ascii_lowercase());
        let db = setup(&rid);
        let lease = claim_and_start(&db, &rid, 1);
        let body = bound_report(&rid, 1, &lease, verdict);
        let root = evidence_root(verdict);

        assert_evidence_missing(
            report(&db, &rid, 1, &body, &root),
            &format!("{verdict} with no evidence files"),
        );
        assert_eq!(
            db.get_qa_request(&rid).expect("request")["attempts"][0]["state"],
            "running",
            "{verdict} without evidence must not be recorded"
        );

        write_evidence(&db, &root, &rid, 1, "summary.json", br#"{"status":"done"}"#);
        assert_evidence_missing(
            report(&db, &rid, 1, &body, &root),
            &format!("{verdict} with summary.json but no report"),
        );

        let report_file = write_evidence(&db, &root, &rid, 1, "report.html", b"<p>report</p>");
        std::fs::write(&report_file, b"<p>tampered</p>").expect("tamper report");
        assert_evidence_missing(
            report(&db, &rid, 1, &body, &root),
            &format!("{verdict} with a tampered report"),
        );
        std::fs::write(&report_file, b"<p>report</p>").expect("restore report");

        let recorded = report(&db, &rid, 1, &body, &root).expect("bound report with evidence");
        assert_eq!(recorded["state"], "reported");
        assert_eq!(recorded["verdict"], verdict);
        assert_eq!(recorded["bindingChain"]["matched"], true);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn af_run_blocked_and_downgraded_reports_need_no_evidence_files() {
    let rid = "req-ev-blocked";
    let db = setup(rid);
    let lease = claim_and_start(&db, rid, 1);
    let blocked = report(
        &db,
        rid,
        1,
        &json!({
            "leaseId": lease,
            "nodeId": "node-ev",
            "deviceId": "device-ev",
            "verdict": "BLOCKED",
            "code": "infra_error",
            "reasonCode": "infra_error"
        }),
        &evidence_root("blocked"),
    )
    .expect("BLOCKED is allowed with a reason code only");
    assert_eq!(blocked["verdict"], "BLOCKED");

    db.rerun_qa_job(rid, "android").expect("rerun");
    let lease2 = claim_and_start(&db, rid, 2);
    let mut mismatched = bound_report(rid, 2, &lease2, "PASS");
    mismatched["builtCommitSha"] = json!("0000000000");
    let downgraded = report(&db, rid, 2, &mismatched, &evidence_root("downgraded"))
        .expect("a mismatched PASS is recorded as BLOCKED without evidence");
    assert_eq!(downgraded["verdict"], "BLOCKED");
    assert_eq!(downgraded["code"], "binding_mismatch");
}

#[test]
fn lease_that_expires_while_evidence_is_verified_is_stale_and_not_recorded() {
    let rid = "req-ev-expire-mid-verify";
    let db = setup(rid);
    let lease = claim_and_start(&db, rid, 1);
    let root = evidence_root("expire-mid-verify");
    write_evidence(&db, &root, rid, 1, "summary.json", br#"{"ok":true}"#);
    write_evidence(&db, &root, rid, 1, "report.html", b"<html>report</html>");
    let now = af_desk_db::qa_nodes_leases::now_mono_ms();

    let late = af_desk_db::test_support::report_qa_attempt_with_evidence_files_at(
        &db,
        Some(rid),
        Some("android"),
        Some(1),
        &bound_report(rid, 1, &lease, "PASS"),
        &root,
        (now, now + 3_600_000),
    );
    assert!(
        matches!(
            late,
            Err(DbError::Conflict {
                code: "stale_lease",
                ..
            })
        ),
        "a lease that expired before the result is written must be stale, got {late:?}"
    );
    let attempt = db.get_qa_request(rid).expect("request")["attempts"][0].clone();
    assert_ne!(attempt["state"], "reported", "attempt: {attempt}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn qa_evidence_reads_prefer_structured_host_columns_over_record_json() {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open_in_memory");
    let created = db
        .create_qa_evidence(
            &json!({
                "evidenceId": "ev-conflict-1",
                "projectId": "proj-ev",
                "runId": "run-ev",
                "layer": "release_build",
                "hostCli": "codex",
                "externalManualHandoff": true,
                "verdict": { "status": "pass" }
            }),
            "owner-host",
        )
        .expect("create_qa_evidence");
    assert_eq!(created["evidenceId"], "ev-conflict-1");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_evidence_records \
             SET record_json = ?2 \
             WHERE evidence_id = ?1",
            rusqlite::params![
                "ev-conflict-1",
                json!({
                    "evidenceId": "ev-conflict-1",
                    "projectId": "spoofed-project",
                    "runId": "spoofed-run",
                    "layer": "store_decision",
                    "hostCli": "spoofed-cli",
                    "externalManualHandoff": false,
                    "submittedBy": "spoofed-user",
                    "submittedAt": "1970-01-01T00:00:00Z",
                    "verdict": { "status": "fail" }
                })
                .to_string()
            ],
        )?;
        Ok(())
    })
    .expect("tamper record_json");

    let one = db
        .get_qa_evidence("ev-conflict-1")
        .expect("get_qa_evidence")
        .expect("stored row");
    assert_eq!(one["projectId"], "proj-ev");
    assert_eq!(one["runId"], "run-ev");
    assert_eq!(one["layer"], "release_build");
    assert_eq!(one["hostCli"], "codex");
    assert_eq!(one["externalManualHandoff"], true);
    assert_eq!(one["submittedBy"], "owner-host");
    assert_ne!(one["submittedAt"], "1970-01-01T00:00:00Z");
    assert_eq!(one["verdict"]["status"], "pass");

    let listed = db
        .list_qa_evidence(
            Some("proj-ev"),
            Some("run-ev"),
            Some("release_build"),
            |_| true,
        )
        .expect("list_qa_evidence");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0], one);
    assert_eq!(listed[0]["hostCli"], "codex");
    assert_eq!(listed[0]["externalManualHandoff"], true);
    assert_eq!(listed[0]["submittedBy"], "owner-host");
    assert_ne!(listed[0]["submittedAt"], "1970-01-01T00:00:00Z");
    assert_eq!(listed[0]["verdict"]["status"], "pass");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_evidence_records SET record_json = '[]', run_id = NULL",
            [],
        )?;
        Ok(())
    })
    .expect("replace record_json with a non-object");
    let bare = db
        .get_qa_evidence("ev-conflict-1")
        .expect("get_qa_evidence")
        .expect("stored row");
    assert_eq!(bare["projectId"], "proj-ev");
    assert_eq!(bare["runId"], serde_json::Value::Null);
    assert_eq!(bare["layer"], "release_build");
    assert_eq!(db.get_qa_evidence("ev-missing").expect("read"), None);
}
