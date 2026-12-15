use af_desk_db::qa_oncall_repro::{OncallReproDispatch, oncall_repro_outcome};
use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};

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
        "plan_already_cleaned"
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
