use af_desk_db::qa_oncall_repro::{OncallReproDispatch, oncall_repro_outcome};
use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};

fn no_evidence_root() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "af-qa-no-evidence-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

const SHA: &str = "1234567890abcdef1234567890abcdef12345678";

fn open_mem() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open_in_memory")
}

fn register(db: &DeskDb, node_id: &str, platforms: &[&str], device: &str) {
    db.register_qa_node(&json!({
        "nodeId": node_id,
        "sessionId": format!("sess-{node_id}"),
        "platforms": platforms,
        "projectIds": ["proj-1"],
        "simulators": [{ "platform": platforms[0], "udidOrAvd": device }]
    }))
    .expect("register node");
}

fn dispatch(plan_id: &str, platform: &str, node: &str, force: bool) -> OncallReproDispatch {
    OncallReproDispatch {
        plan_id: plan_id.to_string(),
        project_id: "proj-1".to_string(),
        platform: platform.to_string(),
        commit_sha: SHA.to_string(),
        suite_version: "a".repeat(64),
        target_node_id: node.to_string(),
        approved_by: "local-human".to_string(),
        approved_by_kind: "desktop_owner".to_string(),
        force_reassign: force,
    }
}

fn claim(db: &DeskDb, node: &str) -> Value {
    db.claim_qa_job(&json!({ "nodeId": node, "leaseTtlMs": 60_000 }))
        .expect("claim")
}

fn code(err: DbError) -> &'static str {
    match err {
        DbError::Conflict { code, .. }
        | DbError::Forbidden { code, .. }
        | DbError::InvalidInput { code, .. }
        | DbError::NotFound { code, .. } => code,
        other => panic!("unexpected error {other}"),
    }
}

#[test]
fn oncall_repro_dispatch_targets_one_node_fences_generations_and_close_releases_lease() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");
    register(&db, "node-b", &["android"], "emu-b");

    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&dispatch("p-web", "web", "node-a", false))
                .expect_err("web is not a QA lease platform")
        ),
        "invalid_request"
    );
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&dispatch("p-ios", "ios", "node-a", false))
                .expect_err("node-a has no ios scope")
        ),
        "qa_node_scope_mismatch"
    );
    let mut mobile = dispatch("p-mobile", "android", "node-a", false);
    mobile.approved_by_kind = "mobile_standard".to_string();
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&mobile)
                .expect_err("mobile sessions cannot dispatch oncall repro")
        ),
        "owner_approval_required"
    );
    assert!(db.oncall_repro_bindings().expect("bindings").is_empty());

    let first = db
        .dispatch_oncall_repro_attempt(&dispatch("p1", "android", "node-a", false))
        .expect("dispatch p1");
    assert_eq!(first["requestId"], "oncall-p1");
    assert_eq!(first["generation"], 1);
    assert_eq!(first["attemptState"], "queued");
    let req = db.get_qa_request("oncall-p1").expect("qa request");
    assert_eq!(req["kind"], "oncall_repro");
    assert_eq!(req["targetNodeId"], "node-a");
    assert_eq!(req["afRun"], "oncall-repro:p1");

    assert!(claim(&db, "node-b")["job"].is_null());
    let job = claim(&db, "node-a");
    assert_eq!(job["job"]["requestId"], "oncall-p1");
    let lease1 = job["job"]["leaseId"].as_str().expect("lease1").to_string();

    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&dispatch("p1", "android", "node-b", false))
                .expect_err("active attempt blocks a second dispatch")
        ),
        "lease_already_active"
    );
    let second = db
        .dispatch_oncall_repro_attempt(&dispatch("p1", "android", "node-b", true))
        .expect("force reassign a leased attempt");
    assert_eq!(second["generation"], 2);
    assert_eq!(second["targetNodeId"], "node-b");
    let started_old = db
        .start_qa_job_lease(
            Some("oncall-p1"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease1, "nodeId": "node-a" }),
        )
        .expect_err("revoked generation 1 lease cannot start");
    assert_eq!(code(started_old), "stale_lease");
    assert!(claim(&db, "node-a")["job"].is_null());
    let job2 = claim(&db, "node-b");
    assert_eq!(job2["job"]["attempt"], 2);

    let closed = db
        .close_oncall_repro_request("p1")
        .expect("close")
        .expect("binding");
    assert_eq!(closed["requestState"], "closed");
    assert_eq!(closed["attemptState"], "cancelled");
    assert_eq!(closed["leaseState"], "released");
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&dispatch("p1", "android", "node-a", false))
                .expect_err("closed request cannot dispatch")
        ),
        "qa_request_not_active"
    );
    assert!(claim(&db, "node-b")["job"].is_null());
    assert!(
        db.close_oncall_repro_request("p-none")
            .expect("noop")
            .is_none()
    );
}

#[test]
fn untargeted_af_run_requests_stay_claimable_by_any_scoped_node() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");
    register(&db, "node-b", &["android"], "emu-b");
    db.create_qa_request(&json!({
        "requestId": "req-af-1",
        "projectId": "proj-1",
        "afRun": "run-1",
        "commitSha": SHA,
        "requiredPlatforms": ["android"]
    }))
    .expect("create af_run request");
    db.approve_qa_request("req-af-1", "local-human", None)
        .expect("approve");
    db.dispatch_oncall_repro_attempt(&dispatch("p2", "android", "node-a", false))
        .expect("dispatch p2");
    let b = claim(&db, "node-b");
    assert_eq!(b["job"]["requestId"], "req-af-1");
    let a = claim(&db, "node-a");
    assert_eq!(a["job"]["requestId"], "oncall-p2");
    let af_req = db.get_qa_request("req-af-1").expect("af request");
    assert_eq!(af_req["kind"], "af_run");
    assert!(af_req["targetNodeId"].is_null());
}

#[test]
fn oncall_repro_outcome_maps_qa_verdicts_without_pass() {
    assert_eq!(
        oncall_repro_outcome("reported", Some("FAIL"), Some("repro_reproduced")),
        Some("reproduced")
    );
    assert_eq!(
        oncall_repro_outcome("reported", Some("BLOCKED"), Some("repro_not_reproduced")),
        Some("not_reproduced")
    );
    assert_eq!(
        oncall_repro_outcome("reported", Some("BLOCKED"), Some("infra_error")),
        Some("failed")
    );
    assert_eq!(
        oncall_repro_outcome("unknown", Some("unknown"), Some("lease_expired")),
        Some("timed_out")
    );
    assert_eq!(oncall_repro_outcome("running", None, None), None);
    assert_eq!(oncall_repro_outcome("queued", None, None), None);
}

fn evidence(lease: &str, rid: &str, attempt: i64, verdict: &str, code: &str) -> Value {
    let art = "c".repeat(64);
    json!({
        "leaseId": lease,
        "nodeId": "node-a",
        "deviceId": "emu-a",
        "verdict": verdict,
        "code": code,
        "builtCommitSha": SHA,
        "checkoutSha": SHA,
        "artifactSha256": art,
        "installedSha256": art,
        "appQaRunId": format!("dq-{rid}-android-{attempt}")
    })
}

fn evidence_root(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "af-qa-oncall-{tag}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ))
}

fn write_evidence(
    db: &DeskDb,
    root: &std::path::Path,
    rid: &str,
    attempt: i64,
    artifact_id: &str,
    bytes: &[u8],
) -> std::path::PathBuf {
    use sha2::{Digest, Sha256};
    let rel = format!("{rid}/android/{attempt}/{artifact_id}");
    let file = root.join(&rel);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir evidence");
    std::fs::write(&file, bytes).expect("write evidence");
    db.record_qa_artifact_idempotent(af_desk_db::write::QaArtifactInput {
        request_id: rid,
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

fn attach_evidence_file(db: &DeskDb, rid: &str, attempt: i64) -> std::path::PathBuf {
    let root = evidence_root(&format!("attach-{rid}-{attempt}"));
    write_evidence(
        db,
        &root,
        rid,
        attempt,
        "summary.json",
        br#"{"reproduced":true}"#,
    );
    write_evidence(db, &root, rid, attempt, "report.md", b"# repro report\n");
    root
}

fn claim_and_start(db: &DeskDb, rid: &str, attempt: i64) -> String {
    let job = claim(db, "node-a");
    assert_eq!(job["job"]["requestId"], rid);
    assert_eq!(job["job"]["attempt"], attempt);
    let lease = job["job"]["leaseId"].as_str().expect("lease").to_string();
    db.start_qa_job_lease(
        Some(rid),
        Some("android"),
        Some(attempt),
        &json!({ "leaseId": lease, "nodeId": "node-a", "deviceId": "emu-a", "leaseTtlMs": 60_000 }),
    )
    .expect("start");
    lease
}

#[test]
fn oncall_repro_outcomes_require_the_pinned_commit_binding_chain() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");

    db.dispatch_oncall_repro_attempt(&dispatch("p3", "android", "node-a", false))
        .expect("dispatch p3");
    let lease1 = claim_and_start(&db, "oncall-p3", 1);
    let bare = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p3"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease1, "nodeId": "node-a", "deviceId": "emu-a", "verdict": "FAIL", "code": "repro_reproduced" }),
            &no_evidence_root(),
        )
        .expect("bare FAIL is recorded but not trusted");
    assert_eq!(bare["verdict"], "BLOCKED");
    assert_eq!(bare["reasonCode"], "binding_mismatch");
    let after_bare = db.oncall_repro_bindings().expect("bindings")["p3"].clone();
    assert_eq!(after_bare["outcome"], "failed");

    db.dispatch_oncall_repro_attempt(&dispatch("p3", "android", "node-a", false))
        .expect("failed outcome allows the next generation");
    let lease2 = claim_and_start(&db, "oncall-p3", 2);
    let mut wrong_commit = evidence(&lease2, "oncall-p3", 2, "FAIL", "repro_reproduced");
    wrong_commit["builtCommitSha"] = json!("abcdefabcdefabcdefabcdefabcdefabcdefabcd");
    let mismatched = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p3"),
            Some("android"),
            Some(2),
            &wrong_commit,
            &no_evidence_root(),
        )
        .expect("mismatched chain is recorded as BLOCKED");
    assert_eq!(mismatched["verdict"], "BLOCKED");
    assert_eq!(mismatched["code"], "binding_mismatch");

    db.dispatch_oncall_repro_attempt(&dispatch("p3", "android", "node-a", false))
        .expect("third generation");
    let lease3 = claim_and_start(&db, "oncall-p3", 3);
    let no_file = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p3"),
            Some("android"),
            Some(3),
            &evidence(&lease3, "oncall-p3", 3, "FAIL", "repro_reproduced"),
            &no_evidence_root(),
        )
        .expect_err("bound FAIL without an uploaded evidence file");
    assert_eq!(code(no_file), "evidence_missing");
    assert_eq!(
        db.oncall_repro_bindings().expect("bindings")["p3"]["attemptState"],
        "running"
    );
    let p3_root3 = attach_evidence_file(&db, "oncall-p3", 3);
    std::fs::remove_dir_all(&p3_root3).expect("cleanup p3 attempt 3 evidence");
    let pass = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p3"),
            Some("android"),
            Some(3),
            &evidence(&lease3, "oncall-p3", 3, "PASS", "ok"),
            &no_evidence_root(),
        )
        .expect("bound PASS is recorded but never trusted");
    assert_eq!(pass["verdict"], "BLOCKED");
    assert_eq!(pass["code"], "binding_mismatch");

    db.dispatch_oncall_repro_attempt(&dispatch("p3", "android", "node-a", false))
        .expect("fourth generation");
    let lease4 = claim_and_start(&db, "oncall-p3", 4);
    let p3_root4 = attach_evidence_file(&db, "oncall-p3", 4);
    let rootless = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p3"),
            Some("android"),
            Some(4),
            &evidence(&lease4, "oncall-p3", 4, "FAIL", "repro_reproduced"),
            &no_evidence_root(),
        )
        .expect_err("a repro FAIL is never accepted without checking files on disk");
    assert_eq!(code(rootless), "evidence_missing");
    let bound = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p3"),
            Some("android"),
            Some(4),
            &evidence(&lease4, "oncall-p3", 4, "FAIL", "repro_reproduced"),
            &p3_root4,
        )
        .expect("bound FAIL");
    std::fs::remove_dir_all(&p3_root4).expect("cleanup p3 attempt 4 evidence");
    assert_eq!(bound["verdict"], "FAIL");
    assert_eq!(bound["bindingChain"]["matched"], true);
    let done = db.oncall_repro_bindings().expect("bindings")["p3"].clone();
    assert_eq!(done["outcome"], "reproduced");
    assert_eq!(done["generation"], 4);
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&dispatch("p3", "android", "node-a", true))
                .expect_err("completed")
        ),
        "repro_already_completed"
    );

    db.dispatch_oncall_repro_attempt(&dispatch("p4", "android", "node-a", false))
        .expect("dispatch p4");
    let p4_lease1 = claim_and_start(&db, "oncall-p4", 1);
    let bare_not_reproduced = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p4"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": p4_lease1, "nodeId": "node-a", "deviceId": "emu-a", "verdict": "BLOCKED", "code": "repro_not_reproduced" }), &no_evidence_root())
        .expect("bare not reproduced");
    assert_eq!(bare_not_reproduced["code"], "binding_mismatch");
    assert_eq!(
        db.oncall_repro_bindings().expect("bindings")["p4"]["outcome"],
        "failed"
    );
    db.dispatch_oncall_repro_attempt(&dispatch("p4", "android", "node-a", false))
        .expect("p4 second generation");
    let p4_lease2 = claim_and_start(&db, "oncall-p4", 2);
    db.report_qa_attempt_with_evidence_files(
        Some("oncall-p4"),
        Some("android"),
        Some(2),
        &evidence(
            &p4_lease2,
            "oncall-p4",
            2,
            "BLOCKED",
            "repro_not_reproduced",
        ),
        &no_evidence_root(),
    )
    .expect("bound not reproduced");
    assert_eq!(
        db.oncall_repro_bindings().expect("bindings")["p4"]["outcome"],
        "not_reproduced"
    );
}

#[test]
fn generic_qa_routes_and_af_run_keys_cannot_touch_oncall_repro_requests() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");
    db.dispatch_oncall_repro_attempt(&dispatch("p5", "android", "node-a", false))
        .expect("dispatch p5");
    assert_eq!(
        code(db.rerun_qa_job("oncall-p5", "android").expect_err("rerun")),
        "oncall_repro_managed"
    );
    assert_eq!(
        code(
            db.cancel_qa_attempt("oncall-p5", "android", 1)
                .expect_err("cancel")
        ),
        "oncall_repro_managed"
    );
    assert_eq!(
        code(
            db.approve_qa_request("oncall-p5", "local-human", None)
                .expect_err("approve")
        ),
        "oncall_repro_managed"
    );
    assert_eq!(
        code(
            db.create_qa_request(&json!({
                "projectId": "proj-1",
                "afRun": "oncall-repro:p5",
                "commitSha": SHA
            }))
            .expect_err("reserved af_run key")
        ),
        "invalid_request"
    );
    let mut other_project = dispatch("p5", "android", "node-a", true);
    other_project.project_id = "proj-2".to_string();
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&other_project)
                .expect_err("project is pinned at first dispatch")
        ),
        "repro_project_mismatch"
    );
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&dispatch("p5", "ios", "node-a", true))
                .expect_err("platform is pinned at first dispatch")
        ),
        "repro_platform_mismatch"
    );
    let mut new_plan_other_project = dispatch("p7", "android", "node-a", false);
    new_plan_other_project.project_id = "proj-2".to_string();
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&new_plan_other_project)
                .expect_err("node is not scoped to proj-2")
        ),
        "qa_node_scope_mismatch"
    );
    assert!(
        db.claim_qa_job(&json!({ "nodeId": "node-a", "excludeOncallRepro": true }))
            .expect("claim with class b off")["job"]
            .is_null()
    );
}

#[test]
fn cleanup_of_a_running_attempt_rejects_later_heartbeat_and_report() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");
    db.dispatch_oncall_repro_attempt(&dispatch("p6", "android", "node-a", false))
        .expect("dispatch p6");
    let lease = claim_and_start(&db, "oncall-p6", 1);
    let closed = db
        .close_oncall_repro_request("p6")
        .expect("close")
        .expect("binding");
    assert_eq!(closed["requestState"], "closed");
    assert_eq!(closed["attemptState"], "running");
    assert_eq!(closed["cancelRequested"], true);
    assert_eq!(closed["leaseState"], "released");
    let hb = db
        .heartbeat_qa_job_lease(
            Some("oncall-p6"),
            Some("android"),
            Some(1),
            &json!({ "leaseId": lease, "nodeId": "node-a" }),
        )
        .expect_err("heartbeat after cleanup");
    assert_eq!(code(hb), "stale_lease");
    let rep = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p6"),
            Some("android"),
            Some(1),
            &evidence(&lease, "oncall-p6", 1, "FAIL", "repro_reproduced"),
            &no_evidence_root(),
        )
        .expect_err("report after cleanup");
    assert_eq!(code(rep), "qa_request_not_active");
}

#[test]
fn repro_fail_needs_intact_summary_json_and_report_under_the_server_root() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");
    db.dispatch_oncall_repro_attempt(&dispatch("p8", "android", "node-a", false))
        .expect("dispatch p8");
    let lease = claim_and_start(&db, "oncall-p8", 1);
    let root = evidence_root("p8");
    let report = evidence(&lease, "oncall-p8", 1, "FAIL", "repro_reproduced");
    let submit = || {
        db.report_qa_attempt_with_evidence_files(
            Some("oncall-p8"),
            Some("android"),
            Some(1),
            &report,
            &root,
        )
    };

    write_evidence(
        &db,
        &root,
        "oncall-p8",
        1,
        "repro-shot.png",
        b"screen bytes",
    );
    assert_eq!(
        code(submit().expect_err("screenshot only")),
        "evidence_missing"
    );
    write_evidence(
        &db,
        &root,
        "oncall-p8",
        1,
        "summary.json",
        br#"{"ok":true}"#,
    );
    assert_eq!(
        code(submit().expect_err("summary without report")),
        "evidence_missing"
    );
    let report_file = write_evidence(
        &db,
        &root,
        "oncall-p8",
        1,
        "report.md",
        b"repro evidence bytes",
    );
    std::fs::write(&report_file, b"repro evidence bytez").expect("same-size tamper");
    assert_eq!(
        code(submit().expect_err("tampered report")),
        "evidence_missing"
    );
    std::fs::remove_file(&report_file).expect("remove report");
    assert_eq!(
        code(submit().expect_err("missing report file")),
        "evidence_missing"
    );
    std::fs::write(&report_file, b"repro evidence bytes").expect("restore report");
    let shot = root.join("oncall-p8/android/1/repro-shot.png");
    std::fs::write(&shot, b"screen bytez").expect("same-size tamper of an extra file");
    assert_eq!(
        code(submit().expect_err("tampered extra evidence file")),
        "evidence_missing"
    );
    std::fs::write(&shot, b"screen bytes").expect("restore screenshot");
    let ok = submit().expect("intact summary and report");
    assert_eq!(ok["verdict"], "FAIL");
    assert_eq!(
        db.oncall_repro_bindings().expect("bindings")["p8"]["outcome"],
        "reproduced"
    );
    std::fs::remove_dir_all(&root).expect("cleanup evidence root");
}

#[test]
fn repro_fail_summary_json_must_be_a_json_object() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");
    db.dispatch_oncall_repro_attempt(&dispatch("p11", "android", "node-a", false))
        .expect("dispatch p11");
    let lease = claim_and_start(&db, "oncall-p11", 1);
    let root = evidence_root("p11");
    write_evidence(&db, &root, "oncall-p11", 1, "summary.json", b"[1,2]");
    write_evidence(&db, &root, "oncall-p11", 1, "report.md", b"# report\n");
    let rejected = db
        .report_qa_attempt_with_evidence_files(
            Some("oncall-p11"),
            Some("android"),
            Some(1),
            &evidence(&lease, "oncall-p11", 1, "FAIL", "repro_reproduced"),
            &root,
        )
        .expect_err("summary.json is not an object");
    assert_eq!(code(rejected), "evidence_missing");
    std::fs::remove_dir_all(&root).expect("cleanup evidence root");
}

#[test]
fn each_single_binding_link_mismatch_blocks_the_repro_outcome() {
    let db = open_mem();
    register(&db, "node-a", &["android"], "emu-a");
    let mutations: [(&str, Value); 4] = [
        (
            "checkoutSha",
            json!("abcdefabcdefabcdefabcdefabcdefabcdefabcd"),
        ),
        ("installedSha256", json!("f".repeat(64))),
        ("appQaRunId", json!("dq-oncall-p9-android-0")),
        ("deviceId", json!("emu-other")),
    ];
    for (generation, (field, value)) in (1_i64..).zip(mutations) {
        db.dispatch_oncall_repro_attempt(&dispatch("p9", "android", "node-a", false))
            .expect("dispatch p9");
        let lease = claim_and_start(&db, "oncall-p9", generation);
        let root = attach_evidence_file(&db, "oncall-p9", generation);
        std::fs::remove_dir_all(&root).expect("cleanup p9 evidence");
        let mut report = evidence(&lease, "oncall-p9", generation, "FAIL", "repro_reproduced");
        report[field] = value;
        match db.report_qa_attempt_with_evidence_files(
            Some("oncall-p9"),
            Some("android"),
            Some(generation),
            &report,
            &no_evidence_root(),
        ) {
            Ok(recorded) => {
                assert_eq!(recorded["verdict"], "BLOCKED", "{field}");
                assert_eq!(recorded["code"], "binding_mismatch", "{field}");
            }
            Err(err) => {
                assert_eq!(field, "deviceId");
                assert_eq!(code(err), "report_target_mismatch");
                db.close_oncall_repro_request("p9").expect("close p9");
                return;
            }
        }
        assert_eq!(
            db.oncall_repro_bindings().expect("bindings")["p9"]["outcome"],
            "failed",
            "{field}"
        );
    }
    panic!("deviceId mismatch must be rejected by the lease check");
}
