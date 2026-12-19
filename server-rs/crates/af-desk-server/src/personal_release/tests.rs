use super::*;
use af_desk_db::personal_drafts::{DraftCompletion, DraftJob, DraftResult, DraftScope};
use serde_json::{Value, json};

pub(crate) fn synthetic_manifest_with(
    deployment: &str,
    deployment_revision: i64,
    resolved_stops: Value,
    resolved_recoveries: Value,
) -> Value {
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
            "deploymentRevision": deployment_revision,
            "implementation": {
                "issue1748": "c".repeat(40),
                "issue1749": "d".repeat(40),
                "issue1750": "e".repeat(40),
            },
            "apps": {"web": app, "mac": app, "android": app, "ios": app},
            "resolvedStops": resolved_stops,
            "resolvedRecoveries": resolved_recoveries,
        },
    })
}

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
            "deploymentRevision": 1,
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
    let parsed = proven_release(&valid.to_string()).unwrap();
    assert_eq!(parsed.deployment_id, "deploy-a");
    assert_eq!(parsed.deployment_revision, 1);
    assert!(parsed.resolved_stops.is_empty());
    assert!(parsed.resolved_recoveries.is_empty());
    let mut broken = vec![Value::Null, json!({}), json!({"schema": 1})];
    for (path, value) in [
        ("/schema", json!(2)),
        ("/release", Value::Null),
        ("/release/deploymentId", json!("")),
        ("/release/deploymentId", json!(" deploy-a")),
        ("/release/deploymentRevision", json!(0)),
        ("/release/deploymentRevision", json!(-1)),
        ("/release/deploymentRevision", json!(1.5)),
        ("/release/deploymentRevision", json!(1.0)),
        ("/release/deploymentRevision", json!("1")),
        ("/release/deploymentRevision", Value::Null),
        ("/release/implementation/issue1748", json!("abc")),
        ("/release/implementation/issue1749", json!("0".repeat(40))),
        ("/release/implementation/issue1750", Value::Null),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(path).unwrap() = value;
        broken.push(changed);
    }
    let mut missing_rev = valid.clone();
    missing_rev["release"]
        .as_object_mut()
        .unwrap()
        .remove("deploymentRevision");
    broken.push(missing_rev);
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
            proven_release(&manifest.to_string()).is_none(),
            "{manifest}"
        );
    }
    assert!(proven_release("{").is_none());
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
        (
            "/release",
            &[
                "deploymentId",
                "deploymentRevision",
                "implementation",
                "apps",
            ][..],
        ),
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
            proven_release(&manifest.to_string()).is_none(),
            "{manifest}"
        );
    }
    let raw = valid.to_string();
    for field in [
        r#""schema":1"#,
        r#""deploymentId":"deploy-a""#,
        r#""deploymentRevision":1"#,
        r#""result":"passed""#,
        r#""contractRevision":1"#,
    ] {
        let repeated = raw.replacen(field, &format!("{field},{field}"), 1);
        assert_ne!(repeated, raw, "{field}");
        assert!(proven_release(&repeated).is_none(), "{field}");
    }
    for path in ["/release", "/release/implementation", "/release/apps"] {
        let key = path.rsplit('/').next().unwrap();
        let field = format!("\"{key}\":{}", valid.pointer(path).unwrap());
        let repeated = raw.replacen(&field, &format!("{field},{field}"), 1);
        assert_ne!(repeated, raw, "{path}");
        assert!(proven_release(&repeated).is_none(), "{path}");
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

const LEAK_ON_CLEANUP: &str = "CREATE TRIGGER leak AFTER UPDATE OF status ON personal_reply_drafts
     WHEN NEW.status IN ('expired', 'cancelled') BEGIN
         INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
     END;";

fn sql(db: &DeskDb, batch: &str) {
    db.with_conn(|conn| Ok(conn.execute_batch(batch)?)).unwrap();
}

fn begin_draft(db: &DeskDb, key: &str) -> DraftJob {
    let scope = DraftScope {
        account_id: "a".into(),
        session_id: "web".into(),
        grant_generation: "grant".into(),
        account_generation: "owner".into(),
        feature_generation: "enabled".into(),
    };
    match db
        .reserve_personal_draft(&scope, key, Some("hash"), 200_000, |_| false)
        .unwrap()
    {
        DraftResult::Start(job) => job,
        _ => panic!("did not reserve"),
    }
}

fn finish_draft(db: &DeskDb, job: &DraftJob) {
    let done = DraftCompletion::Success("초안".into());
    assert!(matches!(
        db.finish_personal_draft(job, done, 200_000, || true)
            .unwrap(),
        DraftResult::Success { .. }
    ));
}

fn open_work(db: &DeskDb) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT count(*) FROM personal_reply_drafts WHERE status IN ('pending', 'succeeded')",
            [],
            |row| row.get(0),
        )?)
    })
    .unwrap()
}

fn owns_marker(gate: &ReleaseGate, db: &DeskDb) -> bool {
    db.owns_personal_safety_marker(&gate.evidence().unwrap().deployment_id, gate.session())
        .unwrap()
}

fn counts(db: &DeskDb) -> Vec<(String, i64)> {
    db.personal_safety_stops()
        .unwrap()
        .into_iter()
        .map(|stop| (stop.kind, stop.occurrences))
        .collect()
}

#[test]
fn unrequested_save_during_shutdown_is_counted_once_and_keeps_the_marker() {
    for pending in [false, true] {
        for save_fails in [false, true] {
            let db = test_db();
            let first = gate("deploy-a");
            first.check(&db).unwrap();
            let job = begin_draft(&db, "key");
            if !pending {
                finish_draft(&db, &job);
            }
            sql(&db, LEAK_ON_CLEANUP);
            if save_fails {
                sql(&db, FAIL_STOP);
            }
            shut_down(&first, &db);
            assert!(owns_marker(&first, &db));
            if save_fails {
                assert!(counts(&db).is_empty());
                sql(&db, "DROP TRIGGER fail_stop;");
            }
            for _ in 0..3 {
                first.settle(&db);
                shut_down(&first, &db);
            }
            let once = [("unrequested_save".to_owned(), 1)];
            assert_eq!(counts(&db), once);
            assert_eq!(open_work(&db), 1);
            assert!(db.list_personal_style_examples("other").unwrap().is_empty());
            sql(&db, "DROP TRIGGER leak;");
            first.settle(&db);
            assert_eq!(open_work(&db), 0);
            assert_eq!(counts(&db), once);
            assert!(owns_marker(&first, &db));
            assert!(gate("deploy-a").check(&db).is_err());
        }
    }
}

#[test]
fn unrequested_save_while_settling_a_stop_is_one_incident_per_kind() {
    for (violation, expected) in [
        (
            PersonalViolation::DuplicateExecution,
            vec![
                ("duplicate_execution".to_owned(), 1),
                ("unrequested_save".to_owned(), 1),
            ],
        ),
        (
            PersonalViolation::UnrequestedSave,
            vec![("unrequested_save".to_owned(), 1)],
        ),
    ] {
        let db = test_db();
        let first = gate("deploy-a");
        first.check(&db).unwrap();
        finish_draft(&db, &begin_draft(&db, "key"));
        sql(&db, LEAK_ON_CLEANUP);
        stop(&first, &db, violation);
        assert_eq!(counts(&db), expected);
        first.settle(&db);
        shut_down(&first, &db);
        assert_eq!(counts(&db), expected);
        assert!(owns_marker(&first, &db));
    }
}

#[test]
fn cleanup_failure_without_a_violation_is_retried_but_not_counted() {
    let db = test_db();
    let first = gate("deploy-a");
    first.check(&db).unwrap();
    finish_draft(&db, &begin_draft(&db, "key"));
    sql(
        &db,
        "CREATE TRIGGER fail_cleanup BEFORE UPDATE ON personal_reply_drafts
         BEGIN SELECT RAISE(ABORT, 'cleanup'); END;",
    );
    shut_down(&first, &db);
    assert_eq!(open_work(&db), 1);
    sql(&db, "DROP TRIGGER fail_cleanup;");
    first.settle(&db);
    assert_eq!(open_work(&db), 0);
    assert!(counts(&db).is_empty());
    assert!(owns_marker(&first, &db));
}

#[test]
fn other_gates_sharing_the_database_never_touch_the_owners_work() {
    let dir = std::env::temp_dir().join(format!("af-release-{}", uuid::Uuid::new_v4()));
    let open = || {
        DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .unwrap()
    };
    let db = open();
    let shared = open();
    let owner = gate("deploy-a");
    owner.check(&db).unwrap();
    finish_draft(&db, &begin_draft(&db, "saved"));
    let job = begin_draft(&db, "running");
    sql(&db, LEAK_ON_CLEANUP);
    for other in [gate("deploy-a"), gate("deploy-b"), ReleaseGate::default()] {
        assert!(other.check(&shared).is_err());
        other.settle(&shared);
        shut_down(&other, &shared);
        other.finish_shutdown(&shared, true);
        assert_eq!(open_work(&db), 2);
        assert!(owns_marker(&owner, &db));
        assert!(counts(&db).is_empty());
        owner.check(&db).unwrap();
    }
    sql(&db, "DROP TRIGGER leak;");
    finish_draft(&db, &job);
    shut_down(&owner, &db);
    assert_eq!(open_work(&db), 0);
    gate("deploy-b").check(&shared).unwrap();
    drop((db, shared));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_one_concurrent_shutdown_is_clean() {
    for _ in 0..20 {
        let db = test_db();
        let gate = gate("deploy-a");
        gate.check(&db).unwrap();
        let start = std::sync::Barrier::new(8);
        let clean = std::thread::scope(|scope| {
            let closing: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        gate.begin_shutdown()
                    })
                })
                .collect();
            closing
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .filter(|clean| *clean)
                .count()
        });
        assert_eq!(clean, 1);
        assert!(!gate.is_open());
    }
}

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

#[test]
fn manifest_validates_resolved_stops_and_resolved_recoveries_strictly() {
    let sha_a = "a".repeat(64);
    let sha_b = "b".repeat(64);
    let all_kinds = [
        "unapproved_access",
        "foreign_account_exposure",
        "unrequested_save",
        "unrequested_send",
        "duplicate_execution",
        "recipient_change",
    ];
    let stops: Vec<Value> = all_kinds
        .iter()
        .map(|kind| {
            json!({
                "deploymentId": "deploy-1",
                "kind": kind,
                "evidenceSha256": sha_a,
            })
        })
        .collect();
    let valid = synthetic_manifest_with(
        "deploy-2",
        2,
        Value::Array(stops),
        json!([{"deploymentId": "deploy-1", "evidenceSha256": sha_b}]),
    );
    let parsed = proven_release(&valid.to_string()).unwrap();
    assert_eq!(parsed.deployment_id, "deploy-2");
    assert_eq!(parsed.deployment_revision, 2);
    assert_eq!(parsed.resolved_stops.len(), 6);
    assert_eq!(parsed.resolved_recoveries.len(), 1);

    let broken = [
        synthetic_manifest_with("deploy-2", 2, Value::Null, json!([])),
        synthetic_manifest_with("deploy-2", 2, json!({}), json!([])),
        synthetic_manifest_with("deploy-2", 2, json!([]), Value::Null),
        synthetic_manifest_with("deploy-2", 2, json!([]), json!({})),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([["deploy-1", "duplicate_execution", sha_a]]),
            json!([]),
        ),
        synthetic_manifest_with("deploy-2", 2, json!([]), json!([["deploy-1", sha_b]])),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([{"deploymentId": "deploy-2", "kind": "duplicate_execution", "evidenceSha256": sha_a}]),
            json!([]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([]),
            json!([{"deploymentId": "deploy-2", "evidenceSha256": sha_b}]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([{"deploymentId": "deploy-1", "kind": "recovery", "evidenceSha256": sha_a}]),
            json!([]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([{"deploymentId": "deploy-1", "kind": "duplicate_execution", "evidenceSha256": "0".repeat(64)}]),
            json!([]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([{"deploymentId": "deploy-1", "kind": "duplicate_execution", "evidenceSha256": "A".repeat(64)}]),
            json!([]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([
                {"deploymentId": "deploy-1", "kind": "duplicate_execution", "evidenceSha256": sha_a},
                {"deploymentId": "deploy-1", "kind": "duplicate_execution", "evidenceSha256": sha_b}
            ]),
            json!([]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([]),
            json!([
                {"deploymentId": "deploy-1", "evidenceSha256": sha_a},
                {"deploymentId": "deploy-1", "evidenceSha256": sha_b}
            ]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([{"deploymentId": "deploy-1", "kind": "duplicate_execution", "evidenceSha256": sha_a, "extra": 1}]),
            json!([]),
        ),
        synthetic_manifest_with(
            "deploy-2",
            2,
            json!([]),
            json!([{"deploymentId": "deploy-1", "evidenceSha256": sha_b, "extra": 1}]),
        ),
    ];
    for manifest in broken {
        assert!(
            proven_release(&manifest.to_string()).is_none(),
            "{manifest}"
        );
    }
    let raw = valid.to_string();
    for field in [
        r#""kind":"duplicate_execution""#,
        r#""deploymentId":"deploy-1""#,
    ] {
        let dup = raw.replacen(field, &format!("{field},{field}"), 1);
        assert!(proven_release(&dup).is_none(), "{field}");
    }
}

#[test]
fn violation_free_transient_error_clean_shutdown_clears_marker_for_same_deployment() {
    let db = test_db();
    let first = gate("deploy-a");
    first.check(&db).unwrap();
    sql(
        &db,
        "CREATE TEMP TABLE personal_assist_safety_stops (x INTEGER);",
    );
    assert!(first.check(&db).is_err());
    assert!(!first.is_open());
    sql(&db, "DROP TABLE temp.personal_assist_safety_stops;");
    assert!(first.check(&db).is_err());
    assert!(db.personal_safety_stops().unwrap().is_empty());

    let plan = first.begin_shutdown_with_state(false);
    assert!(plan.clean_disarm);
    assert!(plan.persist_disabled);
    first.finish_shutdown_with_settings(&db, None, plan);
    assert!(!owns_marker(&first, &db));

    let second = gate("deploy-a");
    second.check(&db).unwrap();
    assert!(owns_marker(&second, &db));
}

#[test]
fn observing_preexisting_stop_or_recovery_does_not_close_new_instance_latch() {
    let db = test_db();
    let crashed = gate("deploy-a");
    crashed.check(&db).unwrap();
    drop(crashed);

    let next = ReleaseGate::from_manifest(
        &synthetic_manifest_with("deploy-b", 2, json!([]), json!([])).to_string(),
    );
    assert!(next.check(&db).is_err());
    assert!(next.is_open());
}
