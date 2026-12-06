#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::{DbError, DeskDb, ProjectRecord};
use serde_json::json;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-ncp-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn migration_defaults_projects_to_false_and_reopens_idempotently() {
    let mig_dir = migrations_dir();
    let dir = unique_temp_dir("default");
    let db_path = dir.join("agentflow.db");

    {
        let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('legacy-p1', 'local', 'Legacy', 'legacy', '/tmp/legacy-ncp', '2026-12-06T00:00:00Z', '2026-12-06T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("insert legacy project");
        db.close().expect("close db");
    }

    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("re-open idempotently");
    let legacy = db.get_project("legacy-p1").expect("get legacy project");
    assert!(!legacy.no_comment_policy);

    let (created_default, is_new) = db
        .create_project(&json!({ "name": "DefaultOff", "path": "/tmp/ncp-default-off" }))
        .expect("create default project");
    assert!(is_new);
    assert!(!created_default.no_comment_policy);

    let (created_on, is_new_on) = db
        .create_project(&json!({
            "name": "OptInOn",
            "path": "/tmp/ncp-opt-in-on",
            "noCommentPolicy": true,
        }))
        .expect("create opt-in project");
    assert!(is_new_on);
    assert!(created_on.no_comment_policy);

    let serialized = serde_json::to_value(&created_default).expect("serialize project");
    assert_eq!(serialized["noCommentPolicy"], json!(false));

    let mut without_key = serialized.clone();
    without_key
        .as_object_mut()
        .expect("object")
        .remove("noCommentPolicy");
    let parsed_absent: ProjectRecord =
        serde_json::from_value(without_key).expect("deserialize absent noCommentPolicy");
    assert!(!parsed_absent.no_comment_policy);

    let mut with_null = serialized;
    with_null["noCommentPolicy"] = serde_json::Value::Null;
    let parsed_null: ProjectRecord =
        serde_json::from_value(with_null).expect("deserialize null noCommentPolicy");
    assert!(!parsed_null.no_comment_policy);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn update_and_create_validate_and_persist_no_comment_policy() {
    let mig_dir = migrations_dir();
    let dir = unique_temp_dir("toggle");
    let db_path = dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");

    for invalid in [json!("yes"), json!(null), json!(1), json!([]), json!({})] {
        let err = db
            .create_project(&json!({
                "name": "BadCreate",
                "path": "/tmp/ncp-bad-create",
                "noCommentPolicy": invalid,
            }))
            .expect_err("non-bool create must fail");
        match err {
            DbError::InvalidInput { code, .. } => assert_eq!(code, "invalid_no_comment_policy"),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    let (proj, _) = db
        .create_project(&json!({ "name": "ToggleProj", "path": "/tmp/ncp-toggle" }))
        .expect("create project");
    assert!(!proj.no_comment_policy);

    for invalid in [json!("true"), json!(null), json!(0), json!([]), json!({})] {
        let err = db
            .update_project(&proj.id, &json!({ "noCommentPolicy": invalid }))
            .expect_err("non-bool update must fail");
        match err {
            DbError::InvalidInput { code, .. } => assert_eq!(code, "invalid_no_comment_policy"),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    let enabled = db
        .update_project(&proj.id, &json!({ "noCommentPolicy": true }))
        .expect("enable policy");
    assert!(enabled.no_comment_policy);

    let renamed = db
        .update_project(&proj.id, &json!({ "name": "ToggleProjRenamed" }))
        .expect("rename without noCommentPolicy");
    assert!(renamed.no_comment_policy);

    let disabled = db
        .update_project(&proj.id, &json!({ "noCommentPolicy": false }))
        .expect("disable policy");
    assert!(!disabled.no_comment_policy);

    let _ = fs::remove_dir_all(&dir);
}
