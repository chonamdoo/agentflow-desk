use super::*;
use serde_json::{Value, json};

pub(crate) fn synthetic_manifest(deployment: &str) -> Value {
    let app = json!({
        "version": "1.2.3",
        "commit": "a".repeat(40),
        "contractRevision": CONTRACT_REVISION,
        "result": "passed",
        "evidenceSha256": "b".repeat(64),
    });
    json!({
        "schema": MANIFEST_SCHEMA,
        "release": {
            "deploymentId": deployment,
            "implementation": {
                "issue1748": "c".repeat(40),
                "issue1749": "d".repeat(40),
                "issue1750": "e".repeat(40),
            },
            "apps": {"web": app, "mac": app, "android": app, "ios": app},
        },
    })
}

fn test_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap()
}

#[test]
fn embedded_manifest_is_readable_and_claims_no_release() {
    let manifest: Manifest = serde_json::from_str(EMBEDDED_MANIFEST).unwrap();
    assert_eq!(manifest.schema, MANIFEST_SCHEMA);
    assert!(manifest.release.is_none());
    let gate = ReleaseGate::default();
    assert!(!gate.is_open());
    let db = test_db();
    assert!(gate.check(&db).is_err());
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[test]
fn release_proof_requires_every_commit_platform_and_result() {
    let valid = synthetic_manifest("deploy-a");
    assert_eq!(
        proven_deployment(&valid.to_string()).as_deref(),
        Some("deploy-a")
    );
    let mut broken = vec![Value::Null, json!({}), json!({"schema": 1})];
    for (path, value) in [
        ("/schema", json!(2)),
        ("/release", Value::Null),
        ("/release/deploymentId", json!("")),
        ("/release/deploymentId", json!(" deploy-a")),
        ("/release/implementation/issue1748", json!("abc")),
        ("/release/implementation/issue1749", json!("0".repeat(40))),
        ("/release/implementation/issue1750", Value::Null),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(path).unwrap() = value;
        broken.push(changed);
    }
    for app in ["web", "mac", "android", "ios"] {
        for (field, value) in [
            ("version", json!("")),
            ("commit", json!("A".repeat(40))),
            ("contractRevision", json!(CONTRACT_REVISION + 1)),
            ("result", json!("failed")),
            ("result", json!("skipped")),
            ("evidenceSha256", json!("pending")),
        ] {
            let mut changed = valid.clone();
            changed["release"]["apps"][app][field] = value;
            broken.push(changed);
        }
        let mut missing = valid.clone();
        missing["release"]["apps"]
            .as_object_mut()
            .unwrap()
            .remove(app);
        broken.push(missing);
    }
    let mut unknown = valid;
    unknown["release"]["override"] = json!(true);
    broken.push(unknown);
    for manifest in broken {
        assert!(
            proven_deployment(&manifest.to_string()).is_none(),
            "{manifest}"
        );
    }
    assert!(proven_deployment("{").is_none());
}

#[test]
fn unknown_state_stays_closed_after_recovery_without_counting_a_violation() {
    let db = test_db();
    let gate = ReleaseGate::from_manifest(&synthetic_manifest("deploy-a").to_string());
    gate.check(&db).unwrap();
    let rename = |from: &str, to: &str| {
        db.with_conn(
            |conn| Ok(conn.execute_batch(&format!("ALTER TABLE {from} RENAME TO {to};"))?),
        )
        .unwrap();
    };
    rename("personal_assist_safety_stops", "stops_offline");
    assert!(gate.check(&db).is_err());
    rename("stops_offline", "personal_assist_safety_stops");
    assert!(gate.check(&db).is_err());
    assert!(!gate.is_open());
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[test]
fn stop_blocks_same_and_unrelated_deployments_after_restart() {
    let db = test_db();
    let gate = ReleaseGate::from_manifest(&synthetic_manifest("deploy-a").to_string());
    gate.check(&db).unwrap();
    gate.close(&db, Some(PersonalViolation::DuplicateExecution));
    for _ in 0..2 {
        assert!(gate.check(&db).is_err());
    }
    for deployment in ["deploy-a", "deploy-b"] {
        let restarted = ReleaseGate::from_manifest(&synthetic_manifest(deployment).to_string());
        assert!(restarted.check(&db).is_err(), "{deployment}");
    }
    let stops = db.personal_safety_stops().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].deployment_id, "deploy-a");
    assert_eq!(stops[0].kind, "duplicate_execution");
    assert_eq!(stops[0].occurrences, 1);
}

#[test]
fn failed_stop_save_blocks_at_once_and_is_retried_exactly_once() {
    let db = test_db();
    let gate = ReleaseGate::from_manifest(&synthetic_manifest("deploy-a").to_string());
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER fail_stop BEFORE INSERT ON personal_assist_safety_stops
             BEGIN SELECT RAISE(ABORT, 'stop save'); END;",
        )?)
    })
    .unwrap();
    gate.close(&db, Some(PersonalViolation::UnrequestedSave));
    assert!(!gate.is_open());
    assert!(db.personal_safety_stops().unwrap().is_empty());
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_stop;")?))
        .unwrap();
    for _ in 0..2 {
        assert!(gate.check(&db).is_err());
    }
    let stops = db.personal_safety_stops().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].occurrences, 1);
}
