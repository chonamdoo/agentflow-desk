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
        "af-desk-db-ci-env-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn create_project_defaults_and_persists_agent_ci_env() {
    let mig_dir = migrations_dir();
    let dir = unique_temp_dir("create");
    let db_path = dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");

    for invalid in [json!("yes"), json!(null), json!(1), json!([]), json!({})] {
        let err = db
            .create_project(&json!({
                "name": "BadCreate",
                "path": "/tmp/ci-env-bad-create",
                "agentCiEnv": invalid,
            }))
            .expect_err("non-bool agentCiEnv on create must fail");
        match err {
            DbError::InvalidInput { code, .. } => assert_eq!(code, "invalid_agent_ci_env"),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    let (default_proj, created_default) = db
        .create_project(&json!({ "name": "DefaultCiOn", "path": "/tmp/ci-env-default-on" }))
        .expect("create default project");
    assert!(created_default);
    assert!(default_proj.agent_ci_env);

    let (off_proj, created_off) = db
        .create_project(&json!({
            "name": "InitCiOff",
            "path": "/tmp/ci-env-init-off",
            "agentCiEnv": false,
        }))
        .expect("create project with agentCiEnv=false");
    assert!(created_off);
    assert!(!off_proj.agent_ci_env);

    let serialized = serde_json::to_value(&off_proj).expect("serialize project");
    assert_eq!(serialized["agentCiEnv"], json!(false));
    let roundtrip: ProjectRecord = serde_json::from_value(serialized).expect("deserialize project");
    assert!(!roundtrip.agent_ci_env);

    db.close().expect("close db");
    let reopened = DeskDb::open(&db_path, Some(&mig_dir)).expect("reopen db");
    assert!(reopened.get_project(&default_proj.id).unwrap().agent_ci_env);
    assert!(!reopened.get_project(&off_proj.id).unwrap().agent_ci_env);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn update_project_validates_and_persists_agent_ci_env_across_reopen() {
    let mig_dir = migrations_dir();
    let dir = unique_temp_dir("update");
    let db_path = dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");

    let (proj, _) = db
        .create_project(&json!({ "name": "CiToggle", "path": "/tmp/ci-env-toggle" }))
        .expect("create project");
    assert!(proj.agent_ci_env);

    for invalid in [json!("false"), json!(null), json!(0), json!([]), json!({})] {
        let err = db
            .update_project(&proj.id, &json!({ "agentCiEnv": invalid }))
            .expect_err("non-bool agentCiEnv on update must fail");
        match err {
            DbError::InvalidInput { code, .. } => assert_eq!(code, "invalid_agent_ci_env"),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    let disabled = db
        .update_project(&proj.id, &json!({ "agentCiEnv": false }))
        .expect("disable agentCiEnv");
    assert!(!disabled.agent_ci_env);

    let renamed = db
        .update_project(&proj.id, &json!({ "name": "CiToggleRenamed" }))
        .expect("rename without agentCiEnv");
    assert!(!renamed.agent_ci_env);
    assert_eq!(renamed.name, "CiToggleRenamed");

    db.close().expect("close db");
    let reopened = DeskDb::open(&db_path, Some(&mig_dir)).expect("reopen db");
    assert!(!reopened.get_project(&proj.id).unwrap().agent_ci_env);

    let reenabled = reopened
        .update_project(&proj.id, &json!({ "agentCiEnv": true }))
        .expect("re-enable agentCiEnv");
    assert!(reenabled.agent_ci_env);

    let _ = fs::remove_dir_all(&dir);
}
