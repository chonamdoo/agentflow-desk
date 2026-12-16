use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::qa_oncall_repro::OncallReproDispatch;
use af_desk_db::{DbError, DeskDb};
use serde_json::json;

const ONCALL_MIGRATION: &str = "20261216120000_qa_request_oncall_repro";

fn open_mem() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open_in_memory")
}

fn temp_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "af-oncall-followups-{tag}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).expect("mkdir temp root");
    dir
}

fn dispatch(plan_id: &str, project_id: &str, node: &str) -> OncallReproDispatch {
    OncallReproDispatch {
        plan_id: plan_id.to_string(),
        project_id: project_id.to_string(),
        platform: "android".to_string(),
        commit_sha: "1234567890abcdef1234567890abcdef12345678".to_string(),
        suite_version: "a".repeat(64),
        target_node_id: node.to_string(),
        approved_by: "local-human".to_string(),
        approved_by_kind: "desktop_owner".to_string(),
        force_reassign: false,
    }
}

fn register(db: &DeskDb, node_id: &str, project_ids: &[&str]) {
    db.register_qa_node(&json!({
        "nodeId": node_id,
        "sessionId": format!("sess-{node_id}"),
        "platforms": ["android"],
        "projectIds": project_ids,
        "simulators": [{ "platform": "android", "udidOrAvd": format!("emu-{node_id}") }]
    }))
    .expect("register node");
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
fn project_pinned_at_first_dispatch_wins_even_when_the_node_covers_both_projects() {
    let db = open_mem();
    register(&db, "node-two", &["proj-1", "proj-2"]);
    db.dispatch_oncall_repro_attempt(&dispatch("p-two", "proj-1", "node-two"))
        .expect("first dispatch pins proj-1");
    let claimed = db
        .claim_qa_job(&json!({ "nodeId": "node-two", "leaseTtlMs": 60_000 }))
        .expect("claim");
    let lease = claimed["job"]["leaseId"].as_str().expect("lease");
    db.release_qa_job_lease(
        Some("oncall-p-two"),
        Some("android"),
        Some(1),
        &json!({ "leaseId": lease, "nodeId": "node-two" }),
    )
    .expect("release back to queued");

    let mut moved = dispatch("p-two", "proj-2", "node-two");
    moved.force_reassign = true;
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&moved)
                .expect_err("another project is refused although the node is scoped to it")
        ),
        "repro_project_mismatch"
    );
    let request = db.get_qa_request("oncall-p-two").expect("request");
    assert_eq!(request["projectId"], "proj-1");
}

#[test]
fn dispatch_to_a_revoked_target_node_is_refused_and_creates_no_request() {
    let db = open_mem();
    register(&db, "node-gone", &["proj-1"]);
    assert_eq!(
        db.revoke_qa_node_by_session_id("sess-node-gone")
            .expect("revoke"),
        1
    );
    assert_eq!(
        code(
            db.dispatch_oncall_repro_attempt(&dispatch("p-gone", "proj-1", "node-gone"))
                .expect_err("revoked target node")
        ),
        "qa_node_revoked"
    );
    assert!(db.oncall_repro_bindings().expect("bindings").is_empty());
}

fn copy_migrations_before(dst: &Path, stop_at: &str) {
    let src = af_desk_db::test_support::migrations_dir();
    let mut found = false;
    for entry in fs::read_dir(&src).expect("read migrations") {
        let entry = entry.expect("migration entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.as_str() >= stop_at {
            found |= name == stop_at;
            continue;
        }
        if entry.path().is_dir() {
            let to = dst.join(&name);
            fs::create_dir_all(&to).expect("mkdir migration");
            for file in fs::read_dir(entry.path()).expect("read migration dir") {
                let file = file.expect("migration file");
                fs::copy(file.path(), to.join(file.file_name())).expect("copy migration");
            }
        } else {
            fs::copy(entry.path(), dst.join(&name)).expect("copy migration file");
        }
    }
    assert!(found, "{stop_at} must exist in the migrations directory");
}

#[test]
fn upgrading_a_database_from_before_oncall_repro_marks_existing_requests_af_run() {
    let root = temp_root("migrate-kind");
    let old_migrations = root.join("migrations");
    fs::create_dir_all(&old_migrations).expect("mkdir old migrations");
    copy_migrations_before(&old_migrations, ONCALL_MIGRATION);
    let db_path = root.join("agentflow.db");

    let old = DeskDb::open(&db_path, Some(&old_migrations)).expect("open old schema");
    old.close().expect("close old schema");
    {
        let conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("raw open");
        let has_kind: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('qa_requests') WHERE name = 'kind'",
                [],
                |r| r.get(0),
            )
            .expect("table info");
        assert_eq!(has_kind, 0, "the old schema has no kind column");
        conn.execute(
            "INSERT INTO qa_requests (request_id, project_id, af_run, card_key, commit_sha,
                suite_id, suite_version, required_platforms_json, payload_sha256, state,
                created_at, updated_at)
             VALUES ('req-legacy', 'proj-1', 'run-legacy', 'card-legacy', 'abcdef1234',
                'smoke', '1', '[\"android\"]', ?1, 'approved',
                '2026-12-01T00:00:00.000Z', '2026-12-01T00:00:00.000Z')",
            ["c".repeat(64)],
        )
        .expect("insert legacy request");
    }

    let upgraded = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open upgraded schema");
    let legacy = upgraded
        .get_qa_request("req-legacy")
        .expect("legacy request");
    assert_eq!(legacy["kind"], "af_run");
    assert!(legacy["targetNodeId"].is_null());
    upgraded.close().expect("close upgraded");
    let _ = fs::remove_dir_all(&root);
}
