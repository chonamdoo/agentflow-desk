use crate::personal_drafts::{DraftCompletion, DraftJob, DraftResult, DraftScope};
use crate::personal_safety::*;
use crate::{DbError, DeskDb};

const ALL: [PersonalViolation; 6] = [
    PersonalViolation::UnapprovedAccess,
    PersonalViolation::ForeignAccountExposure,
    PersonalViolation::UnrequestedSave,
    PersonalViolation::UnrequestedSend,
    PersonalViolation::DuplicateExecution,
    PersonalViolation::RecipientChange,
];
const NOW: i64 = 200_000;

struct Files(std::path::PathBuf);

impl Files {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("af-db-safety-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn open(&self) -> DeskDb {
        DeskDb::open(
            &self.0.join("agentflow.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .unwrap()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn memory() -> DeskDb {
    DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap()
}

fn sql(db: &DeskDb, batch: &str) {
    db.with_conn(|conn| Ok(conn.execute_batch(batch)?)).unwrap();
}

fn begin(db: &DeskDb, key: &str) -> DraftJob {
    let scope = DraftScope {
        account_id: "a".into(),
        session_id: "web".into(),
        grant_generation: "grant".into(),
        account_generation: "owner".into(),
        feature_generation: "enabled".into(),
    };
    match db
        .reserve_personal_draft(&scope, key, Some("hash"), NOW, |_| false)
        .unwrap()
    {
        DraftResult::Start(job) => job,
        _ => panic!("did not reserve"),
    }
}

fn finish(db: &DeskDb, job: &DraftJob, text: &str) -> Result<DraftResult, DbError> {
    db.finish_personal_draft(job, DraftCompletion::Success(text.into()), NOW, || true)
}

fn bodies(db: &DeskDb) -> i64 {
    db.with_conn(|conn| {
        Ok(
            conn.query_row("SELECT count(draft) FROM personal_reply_drafts", [], |r| {
                r.get(0)
            })?,
        )
    })
    .unwrap()
}

#[test]
fn safety_stops_count_each_kind_and_survive_disable_and_reopen() {
    let files = Files::new();
    let db = files.open();
    assert!(db.personal_safety_stops().unwrap().is_empty());
    for kind in ALL {
        db.record_personal_safety_stop("deploy-a", kind).unwrap();
    }
    db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
        .unwrap();
    db.record_personal_safety_stop("deploy-b", PersonalViolation::DuplicateExecution)
        .unwrap();
    let saved = db.personal_safety_stops().unwrap();
    assert_eq!(saved.len(), 7);
    for stop in &saved {
        let repeated = stop.deployment_id == "deploy-a" && stop.kind == "duplicate_execution";
        assert_eq!(stop.occurrences, if repeated { 2 } else { 1 }, "{stop:?}");
    }
    db.disable_personal_assist_work().unwrap();
    drop(db);

    let mut reopened = files.open();
    reopened.start_personal_drafts();
    assert_eq!(reopened.personal_safety_stops().unwrap(), saved);
}

#[test]
fn safety_stops_hold_only_deployment_kind_and_count() {
    let db = memory();
    let columns: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT name FROM pragma_table_info('personal_assist_safety_stops') ORDER BY cid",
            )?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap();
    assert_eq!(columns, ["deployment_id", "kind", "occurrences"]);
    for invalid in ["", "본문이 섞인 값", "a b"] {
        assert!(
            db.record_personal_safety_stop(invalid, PersonalViolation::UnrequestedSave)
                .is_err()
        );
    }
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[test]
fn missing_safety_records_block_after_reopen_but_initial_install_does_not() {
    for damage in [
        "DROP TABLE personal_assist_safety_stops;",
        "DROP TABLE personal_assist_safety_state;",
        "DELETE FROM personal_assist_safety_state;",
    ] {
        let files = Files::new();
        let db = files.open();
        assert!(db.personal_assist_ready());
        drop(db);
        let db = files.open();
        assert!(db.personal_assist_ready());
        sql(&db, damage);
        assert!(db.arm_personal_safety("deploy-a", "first").is_err());
        drop(db);
        for _ in 0..2 {
            let db = files.open();
            assert!(!db.personal_assist_ready(), "{damage}");
            assert!(db.arm_personal_safety("deploy-a", "next").is_err());
        }
    }
}

const DROP_BOTH: &str = "DROP TABLE personal_assist_safety_stops;
     DROP TABLE personal_assist_safety_state;";
const DROP_INSTALLED: &str = "DROP INDEX personal_assist_safety_installed;";
const DROP_V2: &str = "DROP TABLE personal_assist_safety_resolutions;
     DROP INDEX personal_assist_safety_v2_installed;";

fn safety_objects(db: &DeskDb) -> Vec<String> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master
             WHERE name IN ('personal_assist_safety_stops', 'personal_assist_safety_state',
                 'personal_assist_safety_installed', 'personal_assist_safety_resolutions',
                 'personal_assist_safety_v2_installed') ORDER BY name",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })
    .unwrap()
}

const INSTALLED_OBJECTS: [&str; 5] = [
    "personal_assist_safety_installed",
    "personal_assist_safety_resolutions",
    "personal_assist_safety_state",
    "personal_assist_safety_stops",
    "personal_assist_safety_v2_installed",
];

#[test]
fn first_install_creates_the_marker_with_both_tables_and_is_usable() {
    let files = Files::new();
    let db = files.open();
    assert_eq!(safety_objects(&db), INSTALLED_OBJECTS);
    db.arm_personal_safety("deploy-a", "first").unwrap();
    finish(&db, &begin(&db, "key"), "draft").unwrap();
    db.disarm_personal_safety("deploy-a", "first").unwrap();
    drop(db);
    let db = files.open();
    assert!(db.personal_assist_ready());
    assert_eq!(safety_objects(&db), INSTALLED_OBJECTS);
    db.arm_personal_safety("deploy-a", "second").unwrap();
}

#[test]
fn database_from_before_the_safety_feature_upgrades_and_keeps_its_data() {
    let files = Files::new();
    let db = files.open();
    let kept = db.add_personal_style_example("a", "기존 예문", 1).unwrap();
    finish(&db, &begin(&db, "key"), "draft").unwrap();
    sql(&db, DROP_BOTH);
    sql(&db, DROP_INSTALLED);
    sql(&db, DROP_V2);
    assert!(safety_objects(&db).is_empty());
    drop(db);

    let db = files.open();
    assert!(db.personal_assist_ready());
    assert_eq!(safety_objects(&db), INSTALLED_OBJECTS);
    assert_eq!(db.list_personal_style_examples("a").unwrap(), [kept]);
    assert_eq!(bodies(&db), 1);
    db.arm_personal_safety("deploy-a", "first").unwrap();
}

#[test]
fn losing_both_safety_tables_after_a_stop_never_looks_like_a_first_install() {
    let files = Files::new();
    let db = files.open();
    db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
        .unwrap();
    drop(db);
    let db = files.open();
    assert_eq!(db.personal_safety_stops().unwrap().len(), 1);
    sql(&db, DROP_BOTH);
    assert!(db.arm_personal_safety("deploy-a", "first").is_err());
    drop(db);
    for _ in 0..2 {
        let db = files.open();
        assert!(!db.personal_assist_ready());
        assert_eq!(
            safety_objects(&db),
            [
                "personal_assist_safety_installed",
                "personal_assist_safety_resolutions",
                "personal_assist_safety_v2_installed"
            ]
        );
        assert!(db.personal_safety_stops().is_err());
        for deployment in ["deploy-a", "deploy-b"] {
            assert!(db.arm_personal_safety(deployment, "next").is_err());
        }
        assert!(db.add_personal_style_example("a", "늦은 저장", 1).is_err());
    }
}

#[test]
fn missing_or_malformed_install_marker_blocks_use_and_is_not_repaired() {
    for replacement in [
        "",
        "CREATE INDEX personal_assist_safety_installed
             ON personal_assist_signals (request_id);",
        "CREATE INDEX personal_assist_safety_installed
             ON personal_assist_style_examples (account_id);",
        "CREATE TABLE personal_assist_safety_installed (account_id TEXT);",
    ] {
        let files = Files::new();
        let db = files.open();
        db.arm_personal_safety("deploy-a", "first").unwrap();
        sql(&db, DROP_INSTALLED);
        sql(&db, replacement);
        assert!(
            db.require_armed_personal_safety("deploy-a", "first")
                .is_err()
        );
        assert!(db.disarm_personal_safety("deploy-a", "first").is_err());
        sql(
            &db,
            "UPDATE personal_assist_safety_state
             SET armed_deployment = NULL, armed_session = NULL;",
        );
        let damaged = safety_objects(&db);
        drop(db);
        for _ in 0..2 {
            let db = files.open();
            assert!(!db.personal_assist_ready(), "{replacement}");
            assert!(db.arm_personal_safety("deploy-a", "next").is_err());
            assert_eq!(safety_objects(&db), damaged, "{replacement}");
        }
    }
}

#[test]
fn malformed_safety_tables_block_after_reopen() {
    for damage in [
        "DROP TABLE personal_assist_safety_stops;
         CREATE TABLE personal_assist_safety_stops (deployment_id TEXT, kind TEXT);",
        "DROP TABLE personal_assist_safety_state;
         CREATE TABLE personal_assist_safety_state (singleton INTEGER PRIMARY KEY);
         INSERT INTO personal_assist_safety_state VALUES (1);",
        "ALTER TABLE personal_assist_safety_stops RENAME TO stops_moved;
         CREATE VIEW personal_assist_safety_stops AS SELECT * FROM stops_moved;",
    ] {
        let files = Files::new();
        let db = files.open();
        sql(&db, damage);
        drop(db);
        assert!(!files.open().personal_assist_ready(), "{damage}");
    }
}

#[test]
fn failed_first_install_leaves_no_partial_safety_schema_and_can_be_retried() {
    let files = Files::new();
    let db = files.open();
    sql(&db, DROP_BOTH);
    sql(&db, DROP_INSTALLED);
    sql(&db, DROP_V2);
    sql(
        &db,
        "INSERT INTO personal_assist_exposures
            (suggestion_id, account_id, feature, request_id, device_id, status,
             evidence_count, claimed_at_ms, lease_expires_at_ms)
            VALUES ('old', 'a', 'reply_style', 'request', 'device', 'shown', 3, 1, 2);
         CREATE TRIGGER block_install BEFORE UPDATE ON personal_assist_exposures
            BEGIN SELECT RAISE(ABORT, 'install'); END;",
    );
    drop(db);
    let db = files.open();
    assert!(!db.personal_assist_ready());
    assert!(safety_objects(&db).is_empty());
    sql(&db, "DROP TRIGGER block_install;");
    drop(db);
    let db = files.open();
    assert!(db.personal_assist_ready());
    assert_eq!(safety_objects(&db), INSTALLED_OBJECTS);
}

#[test]
fn armed_marker_survives_reopen_and_only_its_clean_session_clears_it() {
    let files = Files::new();
    let db = files.open();
    db.arm_personal_safety("deploy-a", "first").unwrap();
    db.arm_personal_safety("deploy-a", "first").unwrap();
    db.require_armed_personal_safety("deploy-a", "first")
        .unwrap();
    let second = files.open();
    assert!(second.arm_personal_safety("deploy-a", "second").is_err());
    assert!(second.arm_personal_safety("deploy-b", "second").is_err());
    assert!(second.disarm_personal_safety("deploy-a", "second").is_err());
    drop(second);
    let job = begin(&db, "key");
    assert!(db.disarm_personal_safety("deploy-a", "first").is_err());
    finish(&db, &job, "draft").unwrap();
    db.disarm_personal_safety("deploy-a", "first").unwrap();
    assert_eq!(bodies(&db), 0);
    assert!(
        db.require_armed_personal_safety("deploy-a", "first")
            .is_err()
    );
    drop(db);
    let reopened = files.open();
    reopened.arm_personal_safety("deploy-b", "next").unwrap();
    drop(reopened);
    assert!(
        files
            .open()
            .arm_personal_safety("deploy-b", "last")
            .is_err()
    );
}

#[test]
fn failed_cleanup_keeps_the_armed_marker() {
    let db = memory();
    db.arm_personal_safety("deploy-a", "first").unwrap();
    finish(&db, &begin(&db, "key"), "draft").unwrap();
    sql(
        &db,
        "CREATE TRIGGER fail_cleanup BEFORE UPDATE ON personal_reply_drafts
         BEGIN SELECT RAISE(ABORT, 'cleanup'); END;",
    );
    assert!(db.disarm_personal_safety("deploy-a", "first").is_err());
    db.require_armed_personal_safety("deploy-a", "first")
        .unwrap();
    assert_eq!(bodies(&db), 1);
}

#[test]
fn arming_and_recording_raise_durability_and_never_lower_it() {
    let db = memory();
    let level = || {
        db.with_conn(|conn| {
            Ok(conn.query_row("PRAGMA synchronous", [], |row| row.get::<_, i64>(0))?)
        })
        .unwrap()
    };
    db.arm_personal_safety("deploy-a", "first").unwrap();
    assert_eq!(level(), 2);
    sql(&db, "PRAGMA synchronous = EXTRA;");
    db.record_personal_safety_stop("deploy-a", PersonalViolation::UnrequestedSave)
        .unwrap();
    assert_eq!(level(), 3);
}

#[test]
fn example_inserted_by_a_draft_for_any_account_is_rolled_back_and_reported() {
    let db = memory();
    let kept = db.add_personal_style_example("a", "기존 예문", 1).unwrap();
    let job = begin(&db, "key");
    sql(
        &db,
        "CREATE TRIGGER leak AFTER UPDATE OF status ON personal_reply_drafts
         BEGIN
             INSERT INTO personal_assist_style_examples VALUES (NEW.status, 'other', '본문', 1);
         END;",
    );
    let error = finish(&db, &job, "draft").err().expect("violation");
    assert_eq!(
        observed_violation(&error),
        Some(PersonalViolation::UnrequestedSave)
    );
    assert!(db.list_personal_style_examples("other").unwrap().is_empty());
    assert_eq!(db.list_personal_style_examples("a").unwrap(), [kept]);
    assert_eq!(bodies(&db), 0);
    assert!(db.disable_personal_assist_work().is_err());
    assert!(db.list_personal_style_examples("other").unwrap().is_empty());
}

const KEPT_EXAMPLE: &str =
    "INSERT INTO personal_assist_style_examples VALUES ('kept', 'a', '기존 예문', 1);";

#[test]
fn replaced_or_moved_examples_are_rolled_back_and_reported_even_with_the_same_id() {
    let on_draft = "AFTER UPDATE OF status ON personal_reply_drafts";
    let on_signal = "AFTER INSERT ON personal_assist_signals";
    let same_row = format!("DELETE FROM personal_assist_style_examples; {KEPT_EXAMPLE}");
    let undone = "INSERT INTO personal_assist_style_examples VALUES ('new', 'a', '본문', 1);
         SELECT RAISE(ABORT, 'undone');";
    for (event, body) in [
        (on_draft, same_row.as_str()),
        (
            on_draft,
            "INSERT OR REPLACE INTO personal_assist_style_examples
                 VALUES ('kept', 'other', '본문', 1);",
        ),
        (
            on_draft,
            "UPDATE personal_assist_style_examples SET account_id = 'other';",
        ),
        (
            on_draft,
            "UPDATE personal_assist_style_examples SET text = '본문';",
        ),
        (on_signal, undone),
    ] {
        let db = memory();
        sql(&db, KEPT_EXAMPLE);
        let before = db.list_personal_style_examples("a").unwrap();
        let job = begin(&db, "key");
        sql(
            &db,
            &format!("CREATE TRIGGER leak {event} BEGIN {body} END;"),
        );
        let error = finish(&db, &job, "draft").err().expect(body);
        assert_eq!(
            observed_violation(&error),
            Some(PersonalViolation::UnrequestedSave),
            "{body}"
        );
        assert!(!format!("{error:?}").contains("본문"));
        assert_eq!(db.list_personal_style_examples("a").unwrap(), before);
        assert!(db.list_personal_style_examples("other").unwrap().is_empty());
        assert_eq!(bodies(&db), 0);

        sql(&db, "DROP TRIGGER leak;");
        db.add_personal_style_example("a", "정상 저장", NOW)
            .unwrap();
        assert!(matches!(
            finish(&db, &job, "draft").unwrap(),
            DraftResult::Success { .. }
        ));
    }
}

#[test]
fn example_watch_ignores_other_connections_and_ends_after_errors_and_panics() {
    let files = Files::new();
    let db = files.open();
    let other = files.open();
    sql(&db, KEPT_EXAMPLE);
    let job = begin(&db, "key");
    sql(
        &other,
        "INSERT OR REPLACE INTO personal_assist_style_examples
             VALUES ('kept', 'other', '다른 연결', 1);",
    );
    assert!(matches!(
        finish(&db, &job, "draft").unwrap(),
        DraftResult::Success { .. }
    ));
    let moved = other.list_personal_style_examples("other").unwrap();
    assert_eq!(moved.len(), 1);

    let mut conn = db.handle().recovery_conn().unwrap();
    let failed =
        without_new_examples_for_test::<()>(&mut conn, |_| Err(duplicate_execution_for_test()));
    assert_eq!(
        observed_violation(&failed.unwrap_err()),
        Some(PersonalViolation::DuplicateExecution)
    );
    let broken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        without_new_examples_for_test::<()>(&mut conn, |tx| {
            tx.execute_batch("DELETE FROM personal_assist_style_examples;")?;
            panic!("interrupted")
        })
    }));
    assert!(broken.is_err());
    assert!(conn.is_autocommit());
    drop(conn);
    assert_eq!(db.list_personal_style_examples("other").unwrap(), moved);
    db.add_personal_style_example("a", "정상 저장", NOW)
        .unwrap();
    finish(&db, &begin(&db, "next"), "draft").unwrap();
}

#[test]
fn altered_definitions_block_use_and_are_not_repaired() {
    let replace = |definition: &Definition, from: &str, to: &str| {
        let altered = definition.sql.replace(from, to);
        assert_ne!(altered, definition.sql);
        let restore = if definition.name == STATE.name {
            "INSERT INTO personal_assist_safety_state (singleton) VALUES (1);"
        } else {
            ""
        };
        format!(
            "DROP {} {}; {altered}; {restore}",
            definition.kind, definition.name
        )
    };
    for damage in [
        replace(&STOPS, "occurrences > 0", "occurrences >= 0"),
        replace(&STOPS, "'recipient_change'", "'recipient_change '"),
        replace(&STOPS, "'recipient_change'", "'RECIPIENT_CHANGE'"),
        replace(&STOPS, "(deployment_id, kind)", "(kind, deployment_id)"),
        replace(&STATE, " CHECK (singleton = 1)", ""),
        replace(&STATE, "(armed_session IS NULL)", "(1)"),
        replace(&INSTALLED, "completed_at_ms < 0", "completed_at_ms < 1"),
        "ALTER TABLE personal_assist_safety_stops ADD COLUMN note TEXT;".into(),
        "ALTER TABLE personal_assist_safety_state ADD COLUMN note TEXT;".into(),
    ] {
        let files = Files::new();
        let db = files.open();
        sql(&db, &damage);
        assert!(
            db.arm_personal_safety("deploy-a", "first").is_err(),
            "{damage}"
        );
        let schema = |db: &DeskDb| {
            db.with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT sql FROM sqlite_master
                     WHERE name GLOB 'personal_assist_safety_*' ORDER BY name",
                )?;
                let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap()
        };
        let damaged = schema(&db);
        drop(db);
        for _ in 0..2 {
            let db = files.open();
            assert!(!db.personal_assist_ready(), "{damage}");
            assert!(db.arm_personal_safety("deploy-a", "next").is_err());
            assert_eq!(schema(&db), damaged, "{damage}");
        }
    }
}

#[test]
fn malformed_marker_rows_block_use_after_reopen() {
    for damage in [
        "INSERT INTO personal_assist_safety_state (singleton) VALUES (2);",
        "UPDATE personal_assist_safety_state SET singleton = 2;",
        "UPDATE personal_assist_safety_state SET armed_deployment = 'deploy-a';",
        "UPDATE personal_assist_safety_state SET armed_deployment = '', armed_session = '';",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = 'deploy-a', armed_session = x'6669727374';",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = 'deploy-a', armed_session = 'a b';",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = 'deploy-a', armed_session = 'first' || char(0) || 'x';",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = 'deploy-a' || char(0) || 'x', armed_session = 'first';",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = char(0), armed_session = char(0);",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = ' deploy-a', armed_session = 'first';",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = 'deploy-a', armed_session = 'first ';",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = 'deploy-a', armed_session = CAST(x'ff' AS TEXT);",
        "UPDATE personal_assist_safety_state
             SET armed_deployment = CAST(x'ff' AS TEXT), armed_session = 'first';",
    ] {
        let files = Files::new();
        let db = files.open();
        sql(
            &db,
            &format!(
                "PRAGMA ignore_check_constraints = ON; {damage}
                 PRAGMA ignore_check_constraints = OFF;"
            ),
        );
        for session in ["first", "a b", "first\0x"] {
            assert!(
                db.require_armed_personal_safety("deploy-a", session)
                    .is_err(),
                "{damage}"
            );
            assert!(
                db.owns_personal_safety_marker("deploy-a", session).is_err(),
                "{damage}"
            );
            assert!(
                db.cleanup_personal_safety_work("deploy-a", session)
                    .is_err(),
                "{damage}"
            );
        }
        assert!(
            db.arm_personal_safety("deploy-a", "first").is_err(),
            "{damage}"
        );
        drop(db);
        assert!(!files.open().personal_assist_ready(), "{damage}");
    }
}

#[test]
fn stop_is_reported_as_saved_only_when_a_valid_table_kept_it() {
    for damage in [
        "CREATE TRIGGER swallow BEFORE INSERT ON personal_assist_safety_stops
             BEGIN SELECT RAISE(IGNORE); END;",
        "CREATE TRIGGER erase_and_leak AFTER INSERT ON personal_assist_safety_stops
             BEGIN
                 DELETE FROM personal_assist_safety_stops;
                 INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
             END;",
        "CREATE TEMP TRIGGER temp_erase_and_leak AFTER INSERT ON personal_assist_safety_stops
             BEGIN
                 DELETE FROM personal_assist_safety_stops;
                 INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
             END;",
        "CREATE TEMP TABLE personal_assist_safety_stops (
             deployment_id TEXT, kind TEXT, occurrences INTEGER);",
        "ALTER TABLE personal_assist_safety_stops ADD COLUMN note TEXT;",
    ] {
        let db = memory();
        sql(&db, damage);
        assert!(
            db.record_personal_safety_stop("deploy-a", PersonalViolation::UnrequestedSave)
                .is_err(),
            "{damage}"
        );
        assert!(db.personal_safety_stops().unwrap().is_empty(), "{damage}");
        assert!(
            db.list_personal_style_examples("other").unwrap().is_empty(),
            "{damage}"
        );
        assert!(
            db.arm_personal_safety("deploy-a", "first").is_err(),
            "{damage}"
        );
    }
}

#[test]
fn update_trigger_on_stops_cannot_erase_existing_stop_or_leak_examples() {
    for scope in ["", "TEMP "] {
        let db = memory();
        db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
            .unwrap();
        sql(
            &db,
            &format!(
                "CREATE {scope}TRIGGER erase_update AFTER UPDATE ON personal_assist_safety_stops
                 BEGIN
                     DELETE FROM personal_assist_safety_stops;
                     INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
                 END;"
            ),
        );
        assert!(
            db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
                .is_err()
        );
        let stops = db.personal_safety_stops().unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].occurrences, 1);
        assert!(db.list_personal_style_examples("other").unwrap().is_empty());
    }
}

#[test]
fn state_triggers_and_temp_shadows_block_arm_and_disarm_without_leaking_examples() {
    for damage in [
        "CREATE TRIGGER revert_state AFTER UPDATE ON personal_assist_safety_state
             BEGIN
                 UPDATE personal_assist_safety_state
                 SET armed_deployment = NULL, armed_session = NULL;
                 INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
             END;",
        "CREATE TEMP TRIGGER temp_revert_state AFTER UPDATE ON personal_assist_safety_state
             BEGIN
                 UPDATE personal_assist_safety_state
                 SET armed_deployment = NULL, armed_session = NULL;
                 INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
             END;",
        "CREATE TEMP TABLE personal_assist_safety_state (
             singleton INTEGER PRIMARY KEY, armed_deployment TEXT, armed_session TEXT);",
    ] {
        let db = memory();
        sql(&db, damage);
        assert!(
            db.arm_personal_safety("deploy-a", "first").is_err(),
            "{damage}"
        );
        assert!(
            db.require_armed_personal_safety("deploy-a", "first")
                .is_err(),
            "{damage}"
        );
        assert!(
            db.owns_personal_safety_marker("deploy-a", "first").is_err(),
            "{damage}"
        );
        assert!(
            db.list_personal_style_examples("other").unwrap().is_empty(),
            "{damage}"
        );
    }
}

#[test]
fn without_rowid_view_or_shadowed_examples_table_blocks_use_and_reopen() {
    for (damage, persistent) in [
        (
            "DROP TABLE personal_assist_style_examples;
             CREATE TABLE personal_assist_style_examples (
                 example_id TEXT PRIMARY KEY NOT NULL,
                 account_id TEXT NOT NULL,
                 text TEXT NOT NULL,
                 created_at_ms INTEGER NOT NULL,
                 rowid INTEGER
             ) WITHOUT ROWID;",
            true,
        ),
        (
            "DROP TABLE personal_assist_style_examples;
             CREATE TABLE personal_assist_style_examples (
                 example_id TEXT PRIMARY KEY NOT NULL,
                 account_id TEXT NOT NULL,
                 text TEXT NOT NULL,
                 created_at_ms INTEGER NOT NULL
             ) WITHOUT ROWID;",
            true,
        ),
        (
            "ALTER TABLE personal_assist_style_examples RENAME TO examples_moved;
             CREATE VIEW personal_assist_style_examples AS
                 SELECT rowid, example_id, account_id, text, created_at_ms FROM examples_moved;",
            true,
        ),
        (
            "CREATE TEMP TABLE personal_assist_style_examples (
                 example_id TEXT PRIMARY KEY NOT NULL,
                 account_id TEXT NOT NULL,
                 text TEXT NOT NULL,
                 created_at_ms INTEGER NOT NULL
             );",
            false,
        ),
        (
            "CREATE TEMP VIEW personal_assist_style_examples AS
                 SELECT 1 AS rowid, 'e' AS example_id, 'a' AS account_id, 't' AS text, 1 AS created_at_ms;",
            false,
        ),
    ] {
        let files = Files::new();
        let db = files.open();
        let job = begin(&db, "key");
        sql(&db, damage);
        assert!(finish(&db, &job, "draft").is_err(), "{damage}");
        assert!(
            db.arm_personal_safety("deploy-a", "first").is_err(),
            "{damage}"
        );
        assert!(db.disable_personal_assist_work().is_err(), "{damage}");
        db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
            .unwrap();
        assert_eq!(db.personal_safety_stops().unwrap().len(), 1);
        if persistent {
            drop(db);
            let reopened = files.open();
            assert!(!reopened.personal_assist_ready(), "{damage}");
            assert!(
                reopened.arm_personal_safety("deploy-a", "next").is_err(),
                "{damage}"
            );
            assert_eq!(reopened.personal_safety_stops().unwrap().len(), 1);
        }
    }
}

#[test]
fn cross_table_trigger_cannot_wipe_stops_or_armed_marker_during_cleanup() {
    let files = Files::new();
    let db = files.open();
    db.arm_personal_safety("deploy-a", "first").unwrap();
    finish(&db, &begin(&db, "key"), "draft").unwrap();
    db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
        .unwrap();
    sql(
        &db,
        "CREATE TRIGGER wipe_safety AFTER UPDATE ON personal_reply_drafts
         BEGIN
             DELETE FROM personal_assist_safety_stops;
             UPDATE personal_assist_safety_state
             SET armed_deployment = NULL, armed_session = NULL;
         END;",
    );
    assert!(
        db.cleanup_personal_safety_work("deploy-a", "first")
            .is_err()
    );
    assert!(db.disable_personal_assist_work().is_err());
    assert_eq!(db.personal_safety_stops().unwrap().len(), 1);
    assert!(db.owns_personal_safety_marker("deploy-a", "first").unwrap());
    drop(db);
    let reopened = files.open();
    assert_eq!(reopened.personal_safety_stops().unwrap().len(), 1);
    assert!(reopened.arm_personal_safety("deploy-b", "next").is_err());
}

#[test]
fn temp_draft_shadow_cannot_hide_pending_work_from_disarm() {
    let db = memory();
    db.arm_personal_safety("deploy-a", "first").unwrap();
    let _pending = begin(&db, "key");
    sql(
        &db,
        "CREATE TEMP TABLE personal_reply_drafts (status TEXT);
         CREATE TEMP TABLE personal_styled_drafts (status TEXT);",
    );
    assert!(db.disarm_personal_safety("deploy-a", "first").is_err());
    db.require_armed_personal_safety("deploy-a", "first")
        .unwrap();
}

#[test]
fn invalid_utf8_in_stop_occurrences_rejects_without_panicking() {
    let db = memory();
    sql(
        &db,
        "PRAGMA ignore_check_constraints = ON;
         INSERT INTO personal_assist_safety_stops (deployment_id, kind, occurrences)
         VALUES ('deploy-a', 'duplicate_execution', CAST(x'ff' AS TEXT));
         PRAGMA ignore_check_constraints = OFF;",
    );
    assert!(
        db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
            .is_err()
    );
}

#[test]
fn whitespace_or_nul_identifiers_are_rejected_for_safety_writes() {
    let db = memory();
    for bad in [" deploy-a", "deploy-a ", "deploy-a\0x", "\0"] {
        assert!(db.arm_personal_safety(bad, "first").is_err(), "{bad:?}");
        assert!(db.arm_personal_safety("deploy-a", bad).is_err(), "{bad:?}");
        assert!(
            db.record_personal_safety_stop(bad, PersonalViolation::DuplicateExecution)
                .is_err(),
            "{bad:?}"
        );
    }
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[test]
fn marker_owner_is_known_after_a_stop_and_no_other_session_can_clean_up() {
    let files = Files::new();
    let db = files.open();
    let other = files.open();
    db.cleanup_personal_safety_work("deploy-a", "first")
        .unwrap();
    db.arm_personal_safety("deploy-a", "first").unwrap();
    finish(&db, &begin(&db, "key"), "draft").unwrap();
    other
        .record_personal_safety_stop("deploy-b", PersonalViolation::RecipientChange)
        .unwrap();
    for (deployment, session) in [("deploy-a", "second"), ("deploy-b", "first")] {
        assert!(
            !other
                .owns_personal_safety_marker(deployment, session)
                .unwrap()
        );
        assert!(
            other
                .cleanup_personal_safety_work(deployment, session)
                .is_err()
        );
        assert_eq!(bodies(&db), 1);
    }
    assert!(db.owns_personal_safety_marker("deploy-a", "first").unwrap());
    assert!(
        db.require_armed_personal_safety("deploy-a", "first")
            .is_err()
    );
    db.cleanup_personal_safety_work("deploy-a", "first")
        .unwrap();
    assert_eq!(bodies(&db), 0);
    assert!(db.owns_personal_safety_marker("deploy-a", "first").unwrap());
    assert_eq!(db.personal_safety_stops().unwrap().len(), 1);
    assert!(db.arm_personal_safety("deploy-a", "first").is_err());
}

#[test]
fn only_the_marker_owner_can_reach_cleanup_side_effects() {
    let db = memory();
    db.arm_personal_safety("deploy-a", "first").unwrap();
    finish(&db, &begin(&db, "key"), "draft").unwrap();
    sql(
        &db,
        "CREATE TRIGGER leak AFTER UPDATE OF status ON personal_reply_drafts
         BEGIN
             INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
         END;",
    );
    for (session, expected) in [
        ("second", None),
        ("first", Some(PersonalViolation::UnrequestedSave)),
    ] {
        for result in [
            db.disarm_personal_safety("deploy-a", session),
            db.cleanup_personal_safety_work("deploy-a", session),
        ] {
            assert_eq!(observed_violation(&result.unwrap_err()), expected);
        }
        assert_eq!(bodies(&db), 1);
        db.require_armed_personal_safety("deploy-a", "first")
            .unwrap();
    }
    assert!(db.list_personal_style_examples("other").unwrap().is_empty());
}

#[test]
fn normal_example_writes_around_a_draft_are_not_violations() {
    let files = Files::new();
    let db = files.open();
    let writer = files.open();
    let mut pending = Some(begin(&db, "key"));
    let mut drafts = 0;
    std::thread::scope(|scope| {
        let (saved, saves) = std::sync::mpsc::channel();
        let writer = &writer;
        let writing = scope.spawn(move || {
            for account in ["a", "b"] {
                for _ in 0..5 {
                    writer
                        .add_personal_style_example(account, "정상 저장", NOW)
                        .unwrap();
                    saved.send(()).unwrap();
                }
            }
        });
        while saves
            .recv_timeout(std::time::Duration::from_secs(30))
            .is_ok()
        {
            let job = pending
                .take()
                .unwrap_or_else(|| begin(&db, &format!("key-{drafts}")));
            assert!(matches!(
                finish(&db, &job, "draft").unwrap(),
                DraftResult::Success { .. }
            ));
            drafts += 1;
        }
        writing.join().expect("example writer");
    });
    assert_eq!(drafts, 10);
    assert_eq!(bodies(&db), drafts);
    for account in ["a", "b"] {
        assert_eq!(db.list_personal_style_examples(account).unwrap().len(), 5);
    }
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[test]
fn second_success_is_a_duplicate_but_failed_or_cancelled_attempts_are_not() {
    let db = memory();
    let job = begin(&db, "key");
    finish(&db, &job, "first").unwrap();
    for late in [DraftCompletion::Failed, DraftCompletion::Cancelled] {
        assert!(matches!(
            db.finish_personal_draft(&job, late, NOW, || true).unwrap(),
            DraftResult::Cancelled
        ));
    }
    for expire in [false, true] {
        if expire {
            db.disable_personal_assist_work().unwrap();
        }
        let error = finish(&db, &job, "second").err().expect("duplicate");
        assert_eq!(
            observed_violation(&error),
            Some(PersonalViolation::DuplicateExecution)
        );
    }
    let cancelled = begin(&db, "cancelled");
    db.finish_personal_draft(&cancelled, DraftCompletion::Cancelled, NOW, || true)
        .unwrap();
    assert!(matches!(
        finish(&db, &cancelled, "late").unwrap(),
        DraftResult::Cancelled
    ));
}

#[test]
fn second_style_success_is_reported_as_a_duplicate() {
    use crate::personal_drafts::style::StyleResult;
    let db = memory();
    let job = begin(&db, "key");
    finish(&db, &job, "감사합니다").unwrap();
    db.add_personal_style_example("a", "예시", NOW).unwrap();
    let StyleResult::Start(style) = db
        .reserve_personal_style(&job.scope, &job.request_id, NOW, None)
        .unwrap()
    else {
        panic!("style not started");
    };
    let complete = || {
        db.finish_personal_style(
            &style.original,
            &style.generation,
            DraftCompletion::Success("고맙습니다".into()),
            NOW,
            || true,
        )
    };
    assert!(matches!(complete().unwrap(), StyleResult::Success { .. }));
    let error = complete().err().expect("duplicate");
    assert_eq!(
        observed_violation(&error),
        Some(PersonalViolation::DuplicateExecution)
    );
}

#[test]
fn stop_from_another_connection_blocks_every_later_commit() {
    let files = Files::new();
    let db = files.open();
    let job = begin(&db, "key");
    files
        .open()
        .record_personal_safety_stop("deploy-a", PersonalViolation::RecipientChange)
        .unwrap();
    let error = finish(&db, &job, "draft").err().expect("stopped");
    assert!(is_safety_error(&error));
    assert_eq!(observed_violation(&error), None);
    assert_eq!(bodies(&db), 0);
    let blocked = [
        db.add_personal_style_example("a", "늦은 저장", NOW).err(),
        db.delete_personal_style_example("a", "missing").err(),
        db.revoke_personal_style("a", NOW).err(),
        db.opt_in_personal_assist_reply_style("a", NOW).err(),
        db.evaluate_and_claim_reply_style("a", "device", "request", NOW)
            .err(),
    ];
    for error in blocked {
        assert!(is_safety_error(&error.expect("blocked write")));
    }
    db.disable_personal_assist_work().unwrap();
}

#[test]
fn poisoned_connection_still_records_the_stop_and_cleans_up() {
    let db = memory();
    finish(&db, &begin(&db, "key"), "draft").unwrap();
    let broken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        db.with_conn::<()>(|conn| {
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            panic!("poison connection")
        })
    }));
    assert!(broken.is_err());
    assert!(matches!(db.personal_safety_stops(), Err(DbError::Poisoned)));
    db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
        .unwrap();
    db.disable_personal_assist_work().unwrap();
    let conn = db.handle().recovery_conn().unwrap();
    let state: (i64, i64) = conn
        .query_row(
            "SELECT (SELECT count(*) FROM personal_assist_safety_stops),
                    (SELECT count(draft) FROM personal_reply_drafts)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(state, (1, 0));
}

fn valid_sha(ch: char) -> String {
    ch.to_string().repeat(64)
}

fn evidence(
    deployment_id: &str,
    deployment_revision: i64,
    resolved_stops: Vec<ResolvedStopEvidence>,
    resolved_recoveries: Vec<ResolvedRecoveryEvidence>,
) -> ReleaseEvidence {
    ReleaseEvidence {
        deployment_id: deployment_id.to_owned(),
        deployment_revision,
        resolved_stops,
        resolved_recoveries,
    }
}

#[test]
fn v1_to_v2_migration_preserves_stops_and_state_in_single_transaction() {
    let files = Files::new();
    let db = files.open();
    db.record_personal_safety_stop("deploy-v1", PersonalViolation::DuplicateExecution)
        .unwrap();
    sql(
        &db,
        "UPDATE personal_assist_safety_state
         SET armed_deployment = 'deploy-v1', armed_session = 'sess-v1'
         WHERE singleton = 1;",
    );
    sql(&db, DROP_V2);
    assert_eq!(
        safety_objects(&db),
        [
            "personal_assist_safety_installed",
            "personal_assist_safety_state",
            "personal_assist_safety_stops",
        ]
    );
    drop(db);

    let upgraded = files.open();
    assert!(upgraded.personal_assist_ready());
    assert_eq!(safety_objects(&upgraded), INSTALLED_OBJECTS);
    let stops = upgraded.personal_safety_stops().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].deployment_id, "deploy-v1");
    assert_eq!(stops[0].kind, "duplicate_execution");
    assert_eq!(stops[0].occurrences, 1);
    assert!(
        upgraded
            .owns_personal_safety_marker("deploy-v1", "sess-v1")
            .unwrap()
    );
    assert!(upgraded.personal_safety_resolutions().unwrap().is_empty());
}

#[test]
fn tampered_v1_db_fails_closed_without_creating_v2_objects() {
    for damage in [
        "DROP TABLE personal_assist_safety_stops;",
        "DROP TABLE personal_assist_safety_state;",
        "DELETE FROM personal_assist_safety_state;",
        "ALTER TABLE personal_assist_safety_stops ADD COLUMN extra TEXT;",
        "CREATE TRIGGER v1_stop_trig BEFORE INSERT ON personal_assist_safety_stops
             BEGIN SELECT RAISE(ABORT, 'tamper'); END;",
        "CREATE TRIGGER v1_state_trig BEFORE UPDATE ON personal_assist_safety_state
             BEGIN SELECT RAISE(ABORT, 'tamper'); END;",
    ] {
        let files = Files::new();
        let db = files.open();
        sql(&db, DROP_V2);
        sql(&db, damage);
        let before = safety_objects(&db);
        assert!(!before.iter().any(|name| name.contains("resolutions")));
        assert!(!before.iter().any(|name| name.contains("v2_installed")));
        drop(db);

        let reopened = files.open();
        assert!(!reopened.personal_assist_ready(), "{damage}");
        assert_eq!(safety_objects(&reopened), before, "{damage}");
    }
}

#[test]
fn missing_or_tampered_v2_objects_fail_closed_without_repair() {
    for damage in [
        "DROP TABLE personal_assist_safety_resolutions;",
        "DROP INDEX personal_assist_safety_v2_installed;",
        "ALTER TABLE personal_assist_safety_resolutions ADD COLUMN note TEXT;",
        "DROP INDEX personal_assist_safety_v2_installed;
         CREATE INDEX personal_assist_safety_v2_installed
             ON personal_assist_signals (request_id);",
        "CREATE TRIGGER res_trig AFTER INSERT ON personal_assist_safety_resolutions
             BEGIN SELECT 1; END;",
        "PRAGMA ignore_check_constraints = ON;
         INSERT INTO personal_assist_safety_resolutions
             VALUES ('d1', 'duplicate_execution', 'd1', 1,
                     'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
         PRAGMA ignore_check_constraints = OFF;",
        "PRAGMA ignore_check_constraints = ON;
         INSERT INTO personal_assist_safety_resolutions
             VALUES ('d1', 'duplicate_execution', 'd2', 0,
                     'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
         PRAGMA ignore_check_constraints = OFF;",
        "PRAGMA ignore_check_constraints = ON;
         INSERT INTO personal_assist_safety_resolutions
             VALUES ('d1', 'duplicate_execution', 'd2', 2,
                     '0000000000000000000000000000000000000000000000000000000000000000');
         PRAGMA ignore_check_constraints = OFF;",
    ] {
        let files = Files::new();
        let db = files.open();
        sql(&db, damage);
        let damaged = safety_objects(&db);
        assert!(
            db.arm_personal_safety_with_revision("deploy-x", 2, "sess")
                .is_err(),
            "{damage}"
        );
        drop(db);

        let reopened = files.open();
        assert!(!reopened.personal_assist_ready(), "{damage}");
        assert_eq!(safety_objects(&reopened), damaged, "{damage}");
    }
}

#[test]
fn resolution_lifecycle_and_second_incident_do_not_self_block_d3() {
    let files = Files::new();
    let mut db = files.open();
    db.start_personal_drafts();
    let dir = files.0.clone();

    db.arm_personal_safety_with_revision("d1", 1, "s1").unwrap();
    db.record_personal_safety_stop("d1", PersonalViolation::DuplicateExecution)
        .unwrap();
    db.record_personal_safety_stop("d1", PersonalViolation::UnrequestedSave)
        .unwrap();

    assert_eq!(
        db.arm_personal_safety_with_revision("d2", 2, "s2").unwrap(),
        SafetyAccessVerdict::Blocked(SafetyPolicyBlock::UnresolvedStop)
    );

    let partial = evidence(
        "d2",
        2,
        vec![ResolvedStopEvidence {
            deployment_id: "d1".into(),
            kind: PersonalViolation::DuplicateExecution,
            evidence_sha256: valid_sha('a'),
        }],
        vec![ResolvedRecoveryEvidence {
            deployment_id: "d1".into(),
            evidence_sha256: valid_sha('b'),
        }],
    );
    assert!(matches!(
        db.enable_personal_reply_style(&dir, &partial, "s2"),
        Err(DbError::Conflict {
            code: "reply_style_unavailable",
            ..
        })
    ));
    assert!(db.personal_safety_resolutions().unwrap().is_empty());
    assert!(db.owns_personal_safety_marker("d1", "s1").unwrap());

    let missing_recovery = evidence(
        "d2",
        2,
        vec![
            ResolvedStopEvidence {
                deployment_id: "d1".into(),
                kind: PersonalViolation::DuplicateExecution,
                evidence_sha256: valid_sha('a'),
            },
            ResolvedStopEvidence {
                deployment_id: "d1".into(),
                kind: PersonalViolation::UnrequestedSave,
                evidence_sha256: valid_sha('c'),
            },
        ],
        vec![],
    );
    assert!(matches!(
        db.enable_personal_reply_style(&dir, &missing_recovery, "s2"),
        Err(DbError::Conflict {
            code: "reply_style_unavailable",
            ..
        })
    ));
    assert!(db.personal_safety_resolutions().unwrap().is_empty());

    let full_d2 = evidence(
        "d2",
        2,
        vec![
            ResolvedStopEvidence {
                deployment_id: "d1".into(),
                kind: PersonalViolation::DuplicateExecution,
                evidence_sha256: valid_sha('a'),
            },
            ResolvedStopEvidence {
                deployment_id: "d1".into(),
                kind: PersonalViolation::UnrequestedSave,
                evidence_sha256: valid_sha('c'),
            },
        ],
        vec![ResolvedRecoveryEvidence {
            deployment_id: "d1".into(),
            evidence_sha256: valid_sha('b'),
        }],
    );
    let saved = db
        .enable_personal_reply_style(&dir, &full_d2, "s2")
        .unwrap();
    assert_eq!(saved["personalAssist"]["replyStyleEnabled"], true);
    assert_eq!(db.personal_safety_stops().unwrap().len(), 2);
    assert_eq!(db.personal_safety_resolutions().unwrap().len(), 3);
    assert!(!db.owns_personal_safety_marker("d1", "s1").unwrap());
    assert_eq!(
        db.arm_personal_safety_with_revision("d2", 2, "s2").unwrap(),
        SafetyAccessVerdict::Allowed
    );
    finish(&db, &begin(&db, "after-d2-resolve"), "draft").unwrap();

    db.record_personal_safety_stop("d2", PersonalViolation::RecipientChange)
        .unwrap();
    let full_d3 = evidence(
        "d3",
        3,
        vec![ResolvedStopEvidence {
            deployment_id: "d2".into(),
            kind: PersonalViolation::RecipientChange,
            evidence_sha256: valid_sha('d'),
        }],
        vec![ResolvedRecoveryEvidence {
            deployment_id: "d2".into(),
            evidence_sha256: valid_sha('e'),
        }],
    );
    db.disable_personal_assist_work().unwrap();
    db.enable_personal_reply_style(&dir, &full_d3, "s3")
        .unwrap();
    assert_eq!(db.personal_safety_stops().unwrap().len(), 3);
    assert_eq!(db.personal_safety_resolutions().unwrap().len(), 5);

    assert_eq!(
        db.arm_personal_safety_with_revision("d3", 3, "s3").unwrap(),
        SafetyAccessVerdict::Allowed
    );
    db.require_armed_personal_safety_with_revision("d3", 3, "s3")
        .unwrap();
    db.disarm_personal_safety_with_revision("d3", 3, "s3")
        .unwrap();

    assert_eq!(
        db.arm_personal_safety_with_revision("d3-alt", 3, "s3x")
            .unwrap(),
        SafetyAccessVerdict::Blocked(SafetyPolicyBlock::RevisionBlocked)
    );
    assert!(matches!(
        db.enable_personal_reply_style(&dir, &evidence("d3-alt", 3, vec![], vec![]), "s3x"),
        Err(DbError::Conflict {
            code: "reply_style_unavailable",
            ..
        })
    ));
    assert_eq!(
        db.arm_personal_safety_with_revision("d2", 2, "s2b")
            .unwrap(),
        SafetyAccessVerdict::Blocked(SafetyPolicyBlock::DeploymentHasHistory)
    );
    assert_eq!(
        db.arm_personal_safety_with_revision("d-old", 2, "s-old")
            .unwrap(),
        SafetyAccessVerdict::Blocked(SafetyPolicyBlock::RevisionBlocked)
    );
    assert!(matches!(
        db.enable_personal_reply_style(&dir, &evidence("d-old", 2, vec![], vec![]), "s-old"),
        Err(DbError::Conflict {
            code: "reply_style_unavailable",
            ..
        })
    ));
    assert_eq!(
        db.arm_personal_safety_with_revision("d4", 4, "s4").unwrap(),
        SafetyAccessVerdict::Allowed
    );
}

#[test]
fn enable_rejects_unfinished_boot_cleanup_and_same_deployment_recovery() {
    let files = Files::new();
    let db = files.open();
    let dir = files.0.clone();

    assert!(matches!(
        db.enable_personal_reply_style(&dir, &evidence("d1", 1, vec![], vec![]), "s1"),
        Err(DbError::Conflict {
            code: "reply_style_unavailable",
            ..
        })
    ));

    let mut db = files.open();
    db.start_personal_drafts();
    db.arm_personal_safety_with_revision("d1", 1, "s1").unwrap();
    assert!(matches!(
        db.enable_personal_reply_style(&dir, &evidence("d1", 1, vec![], vec![]), "s2"),
        Err(DbError::Conflict {
            code: "reply_style_unavailable",
            ..
        })
    ));
    assert!(db.owns_personal_safety_marker("d1", "s1").unwrap());
}

#[test]
fn failed_enable_transaction_rolls_back_resolutions_and_keeps_recovery_marker() {
    let files = Files::new();
    let mut db = files.open();
    db.start_personal_drafts();
    let dir = files.0.clone();

    db.arm_personal_safety_with_revision("d1", 1, "s1").unwrap();
    db.record_personal_safety_stop("d1", PersonalViolation::DuplicateExecution)
        .unwrap();
    sql(
        &db,
        "CREATE TRIGGER fail_enable_tx BEFORE INSERT ON events
         BEGIN SELECT RAISE(ABORT, 'enable tx failed'); END;",
    );
    let ev = evidence(
        "d2",
        2,
        vec![ResolvedStopEvidence {
            deployment_id: "d1".into(),
            kind: PersonalViolation::DuplicateExecution,
            evidence_sha256: valid_sha('a'),
        }],
        vec![ResolvedRecoveryEvidence {
            deployment_id: "d1".into(),
            evidence_sha256: valid_sha('b'),
        }],
    );
    assert!(db.enable_personal_reply_style(&dir, &ev, "s2").is_err());
    assert!(db.personal_safety_resolutions().unwrap().is_empty());
    assert!(db.owns_personal_safety_marker("d1", "s1").unwrap());
    assert!(!dir.join("settings.json").exists());
}

#[test]
fn personal_reply_style_settings_writes_enforce_install_origin_and_rollback_boundaries() {
    use crate::settings::{
        EffectiveSessionsLimitPolicy, LimitResumeMode, try_read_persisted_settings_json,
    };

    let files_unknown = Files::new();
    let dir_unknown = files_unknown.0.clone();
    let mut db_unknown = DeskDb::open_without_install_origin_init(
        &dir_unknown.join("agentflow.db"),
        Some(&crate::test_support::migrations_dir()),
    )
    .unwrap();
    db_unknown.start_personal_drafts();
    let ev_unknown = evidence("d1", 1, vec![], vec![]);
    assert!(matches!(
        db_unknown.enable_personal_reply_style(&dir_unknown, &ev_unknown, "s1"),
        Err(DbError::Conflict {
            code: "install_origin_unknown",
            ..
        })
    ));
    assert!(!dir_unknown.join("settings.json").exists());

    db_unknown
        .set_personal_feature_disabled(Some(&dir_unknown))
        .unwrap();
    assert!(!dir_unknown.join("settings.json").exists());

    sql(
        &db_unknown,
        "UPDATE personal_assist_feature_state SET enabled = 1, clean_shutdown = 0 WHERE singleton = 1;",
    );
    assert_eq!(
        db_unknown
            .consume_personal_boot_state(&dir_unknown, None, "s1")
            .unwrap(),
        BootFeatureVerdict::Disabled
    );
    assert!(!dir_unknown.join("settings.json").exists());

    let files_rb = Files::new();
    let dir_rb = files_rb.0.clone();
    let mut db_rb = files_rb.open();
    db_rb.start_personal_drafts();
    db_rb.execute_legacy_server_rollback(&dir_rb).unwrap();
    let rb_snapshot = std::fs::read(dir_rb.join("settings.json")).unwrap();
    assert!(matches!(
        db_rb.enable_personal_reply_style(&dir_rb, &evidence("d1", 1, vec![], vec![]), "s1"),
        Err(DbError::Conflict {
            code: "rollback_reconciliation_required",
            ..
        })
    ));
    assert_eq!(
        std::fs::read(dir_rb.join("settings.json")).unwrap(),
        rb_snapshot
    );
    db_rb.set_personal_feature_disabled(Some(&dir_rb)).unwrap();
    assert_eq!(
        std::fs::read(dir_rb.join("settings.json")).unwrap(),
        rb_snapshot
    );

    let files_new = Files::new();
    let dir_new = files_new.0.clone();
    let mut db_new = files_new.open();
    db_new.start_personal_drafts();
    db_new
        .enable_personal_reply_style(&dir_new, &evidence("d1", 1, vec![], vec![]), "s1")
        .unwrap();
    let persisted_new = try_read_persisted_settings_json(&dir_new).unwrap();
    assert_eq!(
        persisted_new["sessions"]["limitResumeMode"],
        serde_json::json!("notify")
    );
    assert_eq!(
        persisted_new["notifications"]["toasts"],
        serde_json::json!(true)
    );
    assert_eq!(
        persisted_new["notifications"]["browser"],
        serde_json::json!(false)
    );
    assert_eq!(
        persisted_new["notifications"]["sound"],
        serde_json::json!(false)
    );
    assert_eq!(
        persisted_new["notifications"]["categories"]["turn_completed"],
        serde_json::json!(false)
    );
    assert_eq!(
        db_new.resolve_effective_sessions_limit_policy(&dir_new),
        EffectiveSessionsLimitPolicy::Active {
            auto_retry: true,
            limit_resume_mode: LimitResumeMode::Notify,
            explicit_limit_resume_mode: true,
        }
    );

    let files_disable = Files::new();
    let dir_disable = files_disable.0.clone();
    let mut db_disable = files_disable.open();
    db_disable.start_personal_drafts();
    db_disable
        .set_personal_feature_disabled(Some(&dir_disable))
        .unwrap();
    let persisted_disable = try_read_persisted_settings_json(&dir_disable).unwrap();
    assert_eq!(
        persisted_disable["notifications"]["toasts"],
        serde_json::json!(true)
    );
    assert_eq!(
        persisted_disable["notifications"]["browser"],
        serde_json::json!(false)
    );
    assert_eq!(
        persisted_disable["notifications"]["sound"],
        serde_json::json!(false)
    );
    assert_eq!(
        persisted_disable["notifications"]["categories"]["turn_completed"],
        serde_json::json!(false)
    );

    let files_existing = Files::new();
    let dir_existing = files_existing.0.clone();
    std::fs::write(
        dir_existing.join("settings.json"),
        serde_json::json!({
            "version": 1,
            "sessions": { "autoRetry": false }
        })
        .to_string(),
    )
    .unwrap();
    let mut db_existing = files_existing.open();
    db_existing.start_personal_drafts();
    db_existing
        .enable_personal_reply_style(&dir_existing, &evidence("d1", 1, vec![], vec![]), "s1")
        .unwrap();
    let persisted_existing = try_read_persisted_settings_json(&dir_existing).unwrap();
    assert_eq!(
        persisted_existing["sessions"]["autoRetry"],
        serde_json::json!(false)
    );
    assert!(
        persisted_existing["sessions"]
            .get("limitResumeMode")
            .is_none()
    );
    assert!(persisted_existing.get("notifications").is_none());
    assert_eq!(
        db_existing.resolve_effective_sessions_limit_policy(&dir_existing),
        EffectiveSessionsLimitPolicy::Active {
            auto_retry: false,
            limit_resume_mode: LimitResumeMode::Manual,
            explicit_limit_resume_mode: false,
        }
    );
}
