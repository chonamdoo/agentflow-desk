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
    let Object(manifest): Object<Manifest> = serde_json::from_str(EMBEDDED_MANIFEST).unwrap();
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

fn positional(value: &Value, order: &[&str]) -> Value {
    Value::Array(order.iter().map(|key| value[*key].clone()).collect())
}

#[test]
fn release_proof_rejects_arrays_and_duplicate_fields_at_every_level() {
    let valid = synthetic_manifest("deploy-a");
    let app = [
        "version",
        "commit",
        "contractRevision",
        "result",
        "evidenceSha256",
    ];
    let mut arrays = vec![positional(&valid, &["schema", "release"])];
    for (path, order) in [
        ("/release", &["deploymentId", "implementation", "apps"][..]),
        (
            "/release/implementation",
            &["issue1748", "issue1749", "issue1750"],
        ),
        ("/release/apps", &["web", "mac", "android", "ios"]),
        ("/release/apps/web", &app),
        ("/release/apps/mac", &app),
        ("/release/apps/android", &app),
        ("/release/apps/ios", &app),
    ] {
        let mut changed = valid.clone();
        let target = changed.pointer_mut(path).unwrap();
        *target = positional(target, order);
        arrays.push(changed);
    }
    for manifest in arrays {
        assert!(
            proven_deployment(&manifest.to_string()).is_none(),
            "{manifest}"
        );
    }
    let raw = valid.to_string();
    for field in [
        r#""schema":1"#,
        r#""deploymentId":"deploy-a""#,
        r#""result":"passed""#,
        r#""contractRevision":1"#,
    ] {
        let repeated = raw.replacen(field, &format!("{field},{field}"), 1);
        assert_ne!(repeated, raw, "{field}");
        assert!(proven_deployment(&repeated).is_none(), "{field}");
    }
    for path in ["/release", "/release/implementation", "/release/apps"] {
        let key = path.rsplit('/').next().unwrap();
        let field = format!("\"{key}\":{}", valid.pointer(path).unwrap());
        let repeated = raw.replacen(&field, &format!("{field},{field}"), 1);
        assert_ne!(repeated, raw, "{path}");
        assert!(proven_deployment(&repeated).is_none(), "{path}");
    }
}

fn gate(deployment: &str) -> ReleaseGate {
    ReleaseGate::from_manifest(&synthetic_manifest(deployment).to_string())
}

fn stop(gate: &ReleaseGate, db: &DeskDb, violation: PersonalViolation) {
    gate.trip(Some(violation));
    gate.settle(db);
}

fn shut_down(gate: &ReleaseGate, db: &DeskDb) {
    let clean = gate.begin_shutdown();
    gate.finish_shutdown(db, clean);
}

const FAIL_STOP: &str = "CREATE TRIGGER fail_stop BEFORE INSERT ON personal_assist_safety_stops
     BEGIN SELECT RAISE(ABORT, 'stop save'); END;";

#[test]
fn only_a_clean_shutdown_lets_the_next_process_open() {
    let db = test_db();
    let first = gate("deploy-a");
    first.check(&db).unwrap();
    assert!(gate("deploy-a").check(&db).is_err());
    first.check(&db).unwrap();
    shut_down(&first, &db);
    assert!(first.check(&db).is_err());
    let second = gate("deploy-a");
    second.check(&db).unwrap();
    drop(second);
    for deployment in ["deploy-a", "deploy-b"] {
        assert!(gate(deployment).check(&db).is_err(), "{deployment}");
    }
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[test]
fn unsaved_stop_still_blocks_after_the_file_is_reopened() {
    let dir = std::env::temp_dir().join(format!("af-release-{}", uuid::Uuid::new_v4()));
    let open = || {
        DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .unwrap()
    };
    let db = open();
    let first = gate("deploy-a");
    first.check(&db).unwrap();
    db.with_conn(|conn| Ok(conn.execute_batch(FAIL_STOP)?))
        .unwrap();
    stop(&first, &db, PersonalViolation::DuplicateExecution);
    shut_down(&first, &db);
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_stop;")?))
        .unwrap();
    drop((first, db));
    for deployment in ["deploy-a", "deploy-b"] {
        let mut db = open();
        db.start_personal_drafts();
        assert!(db.personal_safety_stops().unwrap().is_empty());
        assert!(gate(deployment).check(&db).is_err(), "{deployment}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn poisoned_latch_still_saves_the_stop_and_cleans_up() {
    let db = test_db();
    let gate = gate("deploy-a");
    gate.check(&db).unwrap();
    let broken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = gate.latch.lock().unwrap();
        panic!("poison latch");
    }));
    assert!(broken.is_err());
    assert!(!gate.is_open());
    stop(&gate, &db, PersonalViolation::DuplicateExecution);
    assert_eq!(db.personal_safety_stops().unwrap()[0].occurrences, 1);
    assert!(!gate.latch().cleanup_due);
}

#[test]
fn check_never_reports_open_after_a_concurrent_close() {
    for _ in 0..20 {
        let db = test_db();
        let gate = gate("deploy-a");
        gate.check(&db).unwrap();
        let (held, locked) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let blocked = &db;
            scope.spawn(move || {
                blocked
                    .with_conn(|_| {
                        held.send(()).unwrap();
                        wait.recv().unwrap();
                        Ok(())
                    })
                    .unwrap();
            });
            locked.recv().unwrap();
            let checking = scope.spawn(|| gate.check(&db));
            gate.trip(None);
            release.send(()).unwrap();
            assert!(checking.join().unwrap().is_err());
        });
        gate.settle(&db);
        assert!(!gate.is_open());
    }
}

#[test]
fn unknown_state_stays_closed_after_recovery_without_counting_a_violation() {
    let db = test_db();
    let gate = gate("deploy-a");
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
    let first = gate("deploy-a");
    first.check(&db).unwrap();
    stop(&first, &db, PersonalViolation::DuplicateExecution);
    for _ in 0..2 {
        assert!(first.check(&db).is_err());
    }
    for deployment in ["deploy-a", "deploy-b"] {
        assert!(gate(deployment).check(&db).is_err(), "{deployment}");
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
    let gate = gate("deploy-a");
    db.with_conn(|conn| Ok(conn.execute_batch(FAIL_STOP)?))
        .unwrap();
    stop(&gate, &db, PersonalViolation::UnrequestedSave);
    assert!(!gate.is_open());
    assert!(db.personal_safety_stops().unwrap().is_empty());
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_stop;")?))
        .unwrap();
    for _ in 0..2 {
        assert!(gate.check(&db).is_err());
        gate.settle(&db);
    }
    let stops = db.personal_safety_stops().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].occurrences, 1);
}
