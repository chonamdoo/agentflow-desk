#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::test_support::migrations_dir;
use af_desk_db::{DbError, DeskDb};

const FACTORY_MIGRATION: &str = "20261205120000_factory_loop_rs";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-factory-schema-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info(\"{table}\")"))
        .expect("prepare table_info");
    stmt.query_map([], |r| r.get::<_, String>(1))
        .expect("query table_info")
        .map(|r| r.expect("column name"))
        .collect()
}

fn names(list: &[&str]) -> HashSet<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn schema_sql(conn: &Connection, kind: &str, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type = ?1 AND name = ?2",
        params![kind, name],
        |r| r.get(0),
    )
    .optional()
    .expect("read sqlite_master")
}

fn factory_migration_rows(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM __drizzle_migrations WHERE name = ?1",
        [FACTORY_MIGRATION],
        |r| r.get(0),
    )
    .expect("count factory migration rows")
}

fn insert_item(
    conn: &Connection,
    id: &str,
    project_id: &str,
    work_key: &str,
    updated_at: &str,
) -> Result<usize, af_desk_db::rusqlite::Error> {
    conn.execute(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at)
         VALUES (?1, ?2, 'queued', ?3, ?4, '2026-12-01T00:00:00Z', ?5)",
        params![
            id,
            project_id,
            work_key,
            format!("{{\"id\":\"{id}\",\"stage\":\"queued\"}}"),
            updated_at
        ],
    )
}

fn insert_event(
    conn: &Connection,
    item_id: &str,
    seq: i64,
    event: &str,
) -> Result<usize, af_desk_db::rusqlite::Error> {
    conn.execute(
        "INSERT INTO factory_item_events (project_id, item_id, seq, event, at)
         VALUES ('p1', ?1, ?2, ?3, '2026-12-01T00:00:00Z')",
        params![item_id, seq, event],
    )
}

fn insert_report(
    conn: &Connection,
    run_id: &str,
    head_sha: &str,
    round: i64,
    report: &str,
) -> Result<usize, af_desk_db::rusqlite::Error> {
    conn.execute(
        "INSERT INTO factory_review_gate_reports
         (project_id, item_id, run_id, head_sha, round, manifest_sha256, report, mode, created_at)
         VALUES ('p1', 'c', ?1, ?2, ?3, 'm0', ?4, 'shadow', '2026-12-01T00:00:00Z')",
        params![run_id, head_sha, round, report],
    )
}

fn assert_constraint(res: Result<usize, af_desk_db::rusqlite::Error>, needle: &str, what: &str) {
    let err = res.expect_err(what);
    assert!(err.to_string().contains(needle), "{what}: {err}");
}

fn assert_factory_schema(conn: &Connection) {
    assert!(columns(conn, "factory_items").contains("rev"));
    let rev_default: String = conn
        .query_row(
            "SELECT dflt_value FROM pragma_table_info('factory_items') WHERE name = 'rev'",
            [],
            |r| r.get(0),
        )
        .expect("rev default");
    assert_eq!(rev_default, "0");

    let idx = schema_sql(conn, "index", "factory_items_project_issue_uniq")
        .expect("issue unique index missing");
    assert!(idx.contains("UNIQUE"), "{idx}");
    assert!(idx.contains("GLOB 'issue:*'"), "{idx}");
    let events_idx =
        schema_sql(conn, "index", "factory_item_events_project_at").expect("events index missing");
    assert!(events_idx.contains("`project_id`,`at`"), "{events_idx}");

    assert_eq!(
        columns(conn, "factory_item_events"),
        names(&["project_id", "item_id", "seq", "event", "at"])
    );
    assert_eq!(
        columns(conn, "factory_review_gate_reports"),
        names(&[
            "project_id",
            "item_id",
            "run_id",
            "head_sha",
            "round",
            "manifest_sha256",
            "report",
            "mode",
            "created_at",
        ])
    );
    assert_eq!(factory_migration_rows(conn), 1);
}

fn assert_new_table_constraints(conn: &Connection) -> Result<(), DbError> {
    insert_event(conn, "c", 1, "{\"kind\":\"admitted\"}")?;
    insert_event(conn, "c", 2, "{}")?;
    insert_event(conn, "d", 1, "{}")?;
    assert_constraint(
        insert_event(conn, "c", 3, "not json"),
        "CHECK",
        "event must be JSON",
    );
    assert_constraint(
        insert_event(conn, "c", 1, "{}"),
        "UNIQUE",
        "seq must be unique per item",
    );

    insert_report(conn, "r1", "h1", 1, "{\"verdict\":\"accept\"}")?;
    insert_report(conn, "r1", "h1", 2, "{}")?;
    insert_report(conn, "r1", "h2", 1, "{}")?;
    insert_report(conn, "r2", "h1", 1, "{}")?;
    assert_constraint(
        insert_report(conn, "r1", "h1", 3, "not json"),
        "CHECK",
        "report must be JSON",
    );
    assert_constraint(
        insert_report(conn, "r1", "h1", 1, "{}"),
        "UNIQUE",
        "report key must be unique",
    );
    Ok(())
}

#[test]
fn factory_schema_applies_on_empty_db_and_is_idempotent() {
    let dir = unique_temp_dir("empty");
    let db_path = dir.join("agentflow.db");
    let mig = migrations_dir();

    {
        let db = DeskDb::open(&db_path, Some(&mig)).expect("open empty db");
        db.with_conn(|conn| {
            assert_factory_schema(conn);

            insert_item(conn, "a", "p1", "work", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "b", "p1", "work", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "c", "p1", "issue:12", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "d", "p2", "issue:12", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "u1", "p1", "ISSUE:12", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "u2", "p1", "ISSUE:12", "2026-12-01T00:00:00Z")?;
            assert_constraint(
                insert_item(conn, "e", "p1", "issue:12", "2026-12-02T00:00:00Z"),
                "UNIQUE",
                "same issue twice in one project must be rejected",
            );

            let rev: i64 =
                conn.query_row("SELECT rev FROM factory_items WHERE id = 'c'", [], |r| {
                    r.get(0)
                })?;
            assert_eq!(rev, 0);

            assert_new_table_constraints(conn)
        })
        .expect("exercise fresh schema");
        db.close().expect("close");
    }

    let db = DeskDb::open(&db_path, Some(&mig)).expect("re-open idempotently");
    db.with_conn(|conn| {
        assert_factory_schema(conn);
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM factory_items", [], |r| r.get(0))?;
        assert_eq!(count, 6);
        let events: i64 =
            conn.query_row("SELECT COUNT(*) FROM factory_item_events", [], |r| r.get(0))?;
        assert_eq!(events, 3);
        let reports: i64 = conn.query_row(
            "SELECT COUNT(*) FROM factory_review_gate_reports",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(reports, 4);
        Ok(())
    })
    .expect("check reopened schema");
    drop(db);
    let _ = fs::remove_dir_all(&dir);
}

type ItemRow = (String, String, String, i64, String);

fn item_rows(conn: &Connection) -> Vec<ItemRow> {
    let mut stmt = conn
        .prepare("SELECT id, project_id, work_key, rev, item FROM factory_items ORDER BY id")
        .expect("prepare items");
    stmt.query_map([], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .expect("query items")
    .collect::<Result<_, _>>()
    .expect("read items")
}

fn assert_upgraded_rows(conn: &Connection) {
    let rows = item_rows(conn);
    assert_eq!(rows.len(), 9);
    for (id, _, _, rev, item) in &rows {
        assert_eq!(*rev, 0, "{id}");
        assert_eq!(item, &format!("{{\"id\":\"{id}\",\"stage\":\"queued\"}}"));
    }
    let key_of = |id: &str| {
        rows.iter()
            .find(|r| r.0 == id)
            .map(|r| r.2.clone())
            .expect("row present")
    };
    assert_eq!(key_of("w1"), "work");
    assert_eq!(key_of("w2"), "work");
    assert_eq!(key_of("new7"), "issue:7");
    assert_eq!(key_of("old7"), "issue-dup:7:old7");
    assert_eq!(key_of("tie7b"), "issue:7");
    assert_eq!(key_of("tie7a"), "issue-dup:7:tie7a");
    assert_eq!(key_of("only8"), "issue:8");
    assert_eq!(key_of("other7"), "issue:7");
    assert_eq!(key_of("upper7"), "ISSUE:7");
}

#[test]
fn factory_schema_upgrades_previous_schema_with_existing_factory_rows() {
    let dir = unique_temp_dir("upgrade");
    let db_path = dir.join("agentflow.db");
    let mig = migrations_dir();

    {
        let db = DeskDb::open(&db_path, Some(&mig)).expect("open db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "DROP INDEX factory_items_project_issue_uniq;
                 ALTER TABLE factory_items DROP COLUMN rev;
                 DROP TABLE factory_item_events;
                 DROP TABLE factory_review_gate_reports;",
            )?;
            conn.execute(
                "DELETE FROM __drizzle_migrations WHERE name = ?1",
                [FACTORY_MIGRATION],
            )?;
            assert!(!columns(conn, "factory_items").contains("rev"));
            assert!(schema_sql(conn, "table", "factory_item_events").is_none());
            assert_eq!(factory_migration_rows(conn), 0);

            insert_item(conn, "w1", "p1", "work", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "w2", "p1", "work", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "old7", "p1", "issue:7", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "new7", "p1", "issue:7", "2026-12-03T00:00:00Z")?;
            insert_item(conn, "tie7a", "p3", "issue:7", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "tie7b", "p3", "issue:7", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "only8", "p1", "issue:8", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "other7", "p2", "issue:7", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "upper7", "p1", "ISSUE:7", "2026-12-04T00:00:00Z")?;
            conn.execute(
                "INSERT INTO factory_loops (project_id, state, loop, updated_at)
                 VALUES ('p1', 'idle', '{\"state\":\"idle\"}', '2026-12-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("rewind to previous factory schema");
        db.close().expect("close");
    }

    {
        let db = DeskDb::open(&db_path, Some(&mig)).expect("upgrade previous schema");
        db.with_conn(|conn| {
            assert_factory_schema(conn);
            assert_upgraded_rows(conn);
            assert_constraint(
                insert_item(conn, "again8", "p1", "issue:8", "2026-12-04T00:00:00Z"),
                "UNIQUE",
                "upgraded db must reject a second issue:8",
            );
            let loop_state: String = conn.query_row(
                "SELECT state FROM factory_loops WHERE project_id = 'p1'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(loop_state, "idle");
            assert_new_table_constraints(conn)
        })
        .expect("check upgraded rows");
        db.close().expect("close upgraded");
    }

    let db = DeskDb::open(&db_path, Some(&mig)).expect("re-open upgraded db");
    db.with_conn(|conn| {
        assert_factory_schema(conn);
        assert_upgraded_rows(conn);
        Ok(())
    })
    .expect("check second reopen");
    drop(db);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn factory_review_lessons_roundtrip_dedup_redact_cap_and_respect_forget() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let created = db
        .create_project(&serde_json::json!({
            "name": "Lessons",
            "path": "/tmp/lessons-project"
        }))
        .expect("create project");
    let pid = created.0.id;

    let saved = db
        .set_project_factory_mode_with_tuning_at(
            &pid,
            "software_factory",
            Some(&serde_json::json!({ "dailyBudgetUsd": 10.0 })),
            af_desk_db::factory::FactoryTuningPatch {
                spot_check_percent: Some(Some(15)),
                learn_from_reviews: Some(Some(false)),
            },
            100,
            af_desk_db::post_merge_watch::LimitsWriter::OWNER,
        )
        .expect("save tuning");
    assert_eq!(saved["loop"]["tuning"]["spotCheckPercent"], 15);
    assert_eq!(saved["loop"]["tuning"]["learnFromReviews"], false);

    let updated = db
        .set_project_factory_mode_with_tuning_at(
            &pid,
            "software_factory",
            None,
            af_desk_db::factory::FactoryTuningPatch {
                spot_check_percent: None,
                learn_from_reviews: Some(Some(true)),
            },
            100,
            af_desk_db::post_merge_watch::LimitsWriter::OWNER,
        )
        .expect("update learnFromReviews");
    assert_eq!(updated["loop"]["tuning"]["spotCheckPercent"], 15);
    assert_eq!(updated["loop"]["tuning"]["learnFromReviews"], true);

    let long_lesson = "x".repeat(af_desk_db::factory::MAX_FACTORY_LESSON_CHARS + 40);
    let count = db
        .record_factory_review_lessons(
            &pid,
            "item-1",
            Some(42),
            &[
                "Use bearer token sk-1234567890abcdef1234567890 safely.".to_string(),
                "  use   bearer token sk-1234567890abcdef1234567890 safely! ".to_string(),
                long_lesson,
                "Third distinct rule".to_string(),
                "Fourth rule exceeds per-verdict cap".to_string(),
            ],
        )
        .expect("record lessons");
    assert_eq!(count, 3);

    let brief = db
        .list_factory_lessons_for_brief(&pid, 20)
        .expect("list brief lessons");
    assert_eq!(brief.len(), 3);
    assert!(
        brief
            .iter()
            .all(|l| !l.contains("sk-1234567890abcdef1234567890"))
    );
    assert!(
        brief
            .iter()
            .all(|l| !l.contains("Fourth rule exceeds per-verdict cap"))
    );
    assert!(
        brief
            .iter()
            .any(|l| l.chars().count() == af_desk_db::factory::MAX_FACTORY_LESSON_CHARS)
    );

    let dup_count = db
        .record_factory_review_lessons(
            &pid,
            "item-2",
            Some(43),
            &["Third distinct rule.".to_string()],
        )
        .expect("record dup");
    assert_eq!(dup_count, 1);
    let state = db.get_factory_project_state(&pid).expect("factory state");
    let third = state["lessons"]
        .as_array()
        .expect("lessons array")
        .iter()
        .find(|row| row["lesson"]["text"] == "Third distinct rule")
        .expect("third lesson");
    assert_eq!(third["lesson"]["times"], 2);
    let third_id = third["id"].as_str().expect("id").to_string();

    assert!(
        db.remove_factory_lesson(&pid, &third_id)
            .expect("forget lesson")
    );
    let relearn = db
        .record_factory_review_lessons(
            &pid,
            "item-3",
            Some(44),
            &["THIRD DISTINCT RULE!".to_string()],
        )
        .expect("relearn forgotten");
    assert_eq!(relearn, 0);
    let brief_after = db
        .list_factory_lessons_for_brief(&pid, 20)
        .expect("brief after forget");
    assert!(
        brief_after
            .iter()
            .all(|l| !l.contains("Third distinct rule"))
    );

    let ranked = db
        .record_factory_review_lessons_for_verdict(
            &pid,
            "item-ranked",
            Some(45),
            Some("v:item-ranked:45:aaa:1"),
            &[
                af_desk_db::factory::FactoryLessonInput {
                    severity: "minor".to_string(),
                    message: "Minor skipped because cap fills first".to_string(),
                },
                af_desk_db::factory::FactoryLessonInput {
                    severity: "blocking".to_string(),
                    message: "THIRD DISTINCT RULE!".to_string(),
                },
                af_desk_db::factory::FactoryLessonInput {
                    severity: "blocking".to_string(),
                    message: "Blocking rule A".to_string(),
                },
                af_desk_db::factory::FactoryLessonInput {
                    severity: "major".to_string(),
                    message: "Major rule B".to_string(),
                },
                af_desk_db::factory::FactoryLessonInput {
                    severity: "major".to_string(),
                    message: "Major rule C".to_string(),
                },
            ],
        )
        .expect("ranked record");
    assert_eq!(ranked, 3);
    let brief_ranked = db
        .list_factory_lessons_for_brief_if_enabled(&pid, 20)
        .expect("ranked brief");
    assert!(brief_ranked.iter().any(|l| l == "Blocking rule A"));
    assert!(brief_ranked.iter().any(|l| l == "Major rule B"));
    assert!(brief_ranked.iter().any(|l| l == "Major rule C"));
    assert!(
        brief_ranked
            .iter()
            .all(|l| !l.contains("Minor skipped because cap fills first"))
    );

    let replay = db
        .record_factory_review_lessons_for_verdict(
            &pid,
            "item-ranked",
            Some(45),
            Some("v:item-ranked:45:aaa:1"),
            &[af_desk_db::factory::FactoryLessonInput {
                severity: "blocking".to_string(),
                message: "Blocking rule A".to_string(),
            }],
        )
        .expect("replay same verdict");
    assert_eq!(replay, 0);
    let state_after = db.get_factory_project_state(&pid).expect("state");
    assert!(
        state_after["loop"]["loop"]
            .get("lessonVerdictKeys")
            .is_none()
    );
    let rule_a = state_after["lessons"]
        .as_array()
        .expect("lessons")
        .iter()
        .find(|row| row["lesson"]["text"] == "Blocking rule A")
        .expect("rule A");
    assert_eq!(rule_a["lesson"]["times"], 1);

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO factory_lessons (id, project_id, key, lesson, last_seen_at, removed_at) \
             VALUES ('legacy-1', ?1, 'keep legacy note', '\"Keep legacy note\"', '2026-12-01T00:00:00Z', NULL)",
            [&pid],
        )?;
        Ok(())
    })
    .expect("seed legacy string lesson");
    let bumped_legacy = db
        .record_factory_review_lessons(
            &pid,
            "item-leg",
            Some(46),
            &["keep legacy note!".to_string()],
        )
        .expect("bump legacy");
    assert_eq!(bumped_legacy, 1);
    let state_legacy = db.get_factory_project_state(&pid).expect("state legacy");
    let legacy_row = state_legacy["lessons"]
        .as_array()
        .expect("lessons")
        .iter()
        .find(|row| row["id"] == "legacy-1")
        .expect("legacy row");
    assert_eq!(legacy_row["lesson"]["text"], "Keep legacy note");
    assert_eq!(legacy_row["lesson"]["times"], 2);

    db.set_project_factory_mode_with_tuning_at(
        &pid,
        "software_factory",
        None,
        af_desk_db::factory::FactoryTuningPatch {
            spot_check_percent: None,
            learn_from_reviews: Some(Some(false)),
        },
        100,
        af_desk_db::post_merge_watch::LimitsWriter::OWNER,
    )
    .expect("disable learnFromReviews");
    assert_eq!(
        db.record_factory_review_lessons_for_verdict(
            &pid,
            "item-off",
            Some(47),
            Some("v:item-off:47:bbb:1"),
            &[af_desk_db::factory::FactoryLessonInput {
                severity: "blocking".to_string(),
                message: "Must not save while disabled".to_string(),
            }],
        )
        .expect("record while off"),
        0
    );
    assert!(
        db.list_factory_lessons_for_brief_if_enabled(&pid, 20)
            .expect("brief while off")
            .is_empty()
    );
}

#[test]
fn factory_project_drain_persists_across_reopen_and_transitions_atomically() {
    let dir = std::env::temp_dir().join(format!(
        "af-factory-drain-db-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("agentflow.db");
    let mig = migrations_dir();

    let (pid, in_flight_id) = {
        let db = DeskDb::open(&db_path, Some(&mig)).expect("open db");
        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "Drain DB",
                "path": "/tmp/drain-db-project"
            }))
            .expect("create project");
        let pid = proj.id;
        db.set_project_factory_mode_at(
            &pid,
            "dark_factory",
            Some(&serde_json::json!({ "dailyBudgetUsd": 10.0 })),
            1_764_892_800,
        )
        .expect("set dark_factory");

        let idle_res = db
            .start_project_drain(&pid, None, 1_764_892_800)
            .expect("idle drain");
        assert_eq!(idle_res["on"], true);
        assert_eq!(idle_res["draining"], false);
        assert_eq!(idle_res["inFlight"], 0);
        assert_eq!(idle_res["killSwitch"], true);
        assert_eq!(idle_res["state"], "stopped");
        assert!(idle_res["drain"].is_null());

        let stopped_again = db
            .start_project_drain(&pid, Some(Some(30)), 1_764_892_810)
            .expect("drain while stopped");
        assert_eq!(stopped_again["on"], true);
        assert_eq!(stopped_again["draining"], false);
        assert_eq!(stopped_again["killSwitch"], true);
        assert_eq!(stopped_again["state"], "stopped");

        db.resume_project_factory(&pid).expect("resume");

        let in_flight = af_factory_core::ItemState {
            id: "drain-item-1".to_string(),
            issue: af_factory_core::IssueRef {
                repo: "acme/demo".to_string(),
                number: 1,
                title: "Active build".to_string(),
                author: "maintainer".to_string(),
                labels: Vec::new(),
                created_at: 1_764_892_800,
            },
            work_type: Some(af_factory_core::WorkType::Bug),
            trust: Some(af_factory_core::TrustKind::Trusted),
            last_request_id: Some("req-1".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: Some("codex".to_string()),
            post_merge: None,
            data: af_factory_core::StageData::Building {
                request_id: "req-1".to_string(),
                run: Some("run-1".to_string()),
            },
        };
        let row = db
            .insert_factory_item_from_issue(
                &pid,
                &in_flight,
                &af_factory_core::ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: af_factory_core::WorkType::Bug,
                    request_id: Some("req-1".to_string()),
                },
                "2026-12-05T00:00:00Z",
            )
            .expect("insert in-flight");

        let draining = db
            .start_project_drain(&pid, Some(Some(30)), 1_764_892_800)
            .expect("start drain");
        assert_eq!(draining["on"], false);
        assert_eq!(draining["draining"], true);
        assert_eq!(draining["inFlight"], 1);
        assert_eq!(draining["killSwitch"], false);
        assert_eq!(draining["state"], "draining");
        assert_eq!(draining["drain"]["inFlight"], 1);
        assert_eq!(draining["drain"]["total"], 1);
        let started_at = draining["drain"]["since"].as_str().unwrap().to_string();
        assert!(draining["drain"]["deadline"].is_string());

        let redrain_keep = db
            .start_project_drain(&pid, None, 1_764_892_900)
            .expect("re-drain omitting limit");
        assert_eq!(redrain_keep["drain"]["since"], started_at);
        assert!(redrain_keep["drain"]["deadline"].is_null());

        let redrain_clear = db
            .start_project_drain(&pid, Some(None), 1_764_892_910)
            .expect("re-drain clearing limit");
        assert_eq!(redrain_clear["drain"]["since"], started_at);
        assert!(redrain_clear["drain"]["deadline"].is_null());

        let redrain_set = db
            .start_project_drain(&pid, Some(Some(10)), 1_764_892_920)
            .expect("re-drain setting limit");
        assert_eq!(redrain_set["drain"]["since"], started_at);
        assert!(redrain_set["drain"]["deadline"].is_string());

        let scout_err = db
            .validate_factory_control_target(&pid, "scout")
            .expect_err("scout blocked while draining");
        assert!(matches!(
            scout_err,
            af_desk_db::DbError::Conflict {
                code: "draining",
                ..
            }
        ));
        assert!(db.validate_factory_control_target(&pid, "tick").is_ok());

        db.close().expect("close");
        (pid, row.id)
    };

    let db = DeskDb::open(&db_path, Some(&mig)).expect("reopen db");
    assert!(db.is_project_draining(&pid).expect("still draining"));
    let state = db.get_factory_project_state(&pid).expect("state");
    assert_eq!(state["loop"]["state"], "draining");
    assert_eq!(state["drain"]["inFlight"], 1);
    assert_eq!(state["drain"]["total"], 1);

    let merged = db
        .merge_factory_loop_state(&pid, "building", &serde_json::json!({ "lastError": null }))
        .expect("merge preserves draining");
    assert_eq!(merged["state"], "draining");

    let probed = db
        .record_factory_idle_probe(&pid, "tick")
        .expect("idle probe preserves draining");
    assert_eq!(probed["state"], "draining");

    let paused = db
        .merge_factory_loop_state(
            &pid,
            "paused",
            &serde_json::json!({ "pausedReason": "failures" }),
        )
        .expect("merge preserves paused while draining");
    assert_eq!(paused["state"], "paused");

    let redrain_paused = db
        .start_project_drain(&pid, Some(Some(15)), 1_764_892_930)
        .expect("start drain on paused loop preserves paused");
    assert_eq!(redrain_paused["draining"], true);
    assert_eq!(redrain_paused["state"], "paused");

    let probed_paused = db
        .record_factory_idle_probe(&pid, "tick")
        .expect("idle probe preserves paused while draining");
    assert_eq!(probed_paused["state"], "paused");

    let stopped_transient = db
        .merge_factory_loop_state(&pid, "stopped", &serde_json::json!({ "reason": "estop" }))
        .expect("transient stop keeps drain json");
    assert_eq!(stopped_transient["state"], "stopped");
    let stopped_state = db.get_factory_project_state(&pid).expect("stopped state");
    assert_eq!(stopped_state["loop"]["state"], "stopped");
    assert!(stopped_state["drain"].is_null());
    assert!(db.is_project_draining(&pid).expect("persisted drain kept"));

    let resumed = db
        .resume_project_factory(&pid)
        .expect("resume clears drain");
    assert_eq!(resumed["killSwitch"], false);
    assert_eq!(resumed["state"], "idle");
    assert!(!db.is_project_draining(&pid).expect("drain cleared"));

    db.start_project_drain(&pid, Some(Some(5)), 1_764_892_800)
        .expect("restart drain");
    let hard = db.set_project_kill_switch(&pid, true).expect("hard stop");
    assert_eq!(hard["killSwitch"], true);
    assert_eq!(hard["state"], "stopped");
    assert!(hard["drain"].is_null());
    assert!(!db.is_project_draining(&pid).expect("cleared by hard stop"));

    db.resume_project_factory(&pid).expect("resume again");
    db.start_project_drain(&pid, Some(Some(1)), 1_764_892_800)
        .expect("drain with 1m deadline");
    match db
        .complete_project_drain_if_ready(&pid, 1_764_892_859)
        .expect("before deadline")
    {
        af_desk_db::factory::DrainCompletion::StillDraining { in_flight, .. } => {
            assert_eq!(in_flight, 1);
        }
        other => panic!("expected StillDraining, got {other:?}"),
    }
    match db
        .complete_project_drain_if_ready(&pid, 1_764_892_860)
        .expect("at deadline")
    {
        af_desk_db::factory::DrainCompletion::Stopped { expired, value } => {
            assert!(expired);
            assert_eq!(value["killSwitch"], true);
            assert_eq!(value["state"], "stopped");
            assert!(value["drain"].is_null());
        }
        other => panic!("expected Stopped, got {other:?}"),
    }
    assert!(!db.is_project_draining(&pid).expect("expired drain cleared"));
    assert!(db.get_project(&pid).expect("project").kill_switch);
    assert!(!in_flight_id.is_empty());

    let (non_factory_proj, _) = db
        .create_project(&serde_json::json!({
            "name": "Manual Proj",
            "path": "/tmp/manual-drain-proj"
        }))
        .expect("create manual project");
    let manual_err = db
        .start_project_drain(&non_factory_proj.id, None, 1_764_892_800)
        .expect_err("non-factory drain rejected");
    assert!(matches!(
        manual_err,
        af_desk_db::DbError::Conflict {
            code: "drain_unavailable",
            ..
        }
    ));

    let unattached_non_spec = af_factory_core::ItemState {
        id: "unattached-non-spec".to_string(),
        issue: af_factory_core::IssueRef {
            repo: "acme/demo".to_string(),
            number: 2,
            title: "Starting build".to_string(),
            author: "maintainer".to_string(),
            labels: Vec::new(),
            created_at: 1_764_892_800,
        },
        work_type: Some(af_factory_core::WorkType::Bug),
        trust: Some(af_factory_core::TrustKind::Trusted),
        last_request_id: Some("req-2".to_string()),
        protected_touched: false,
        retry_count: 0,
        fix_attempts: 0,
        revise_feedback: None,
        previous_prs: Vec::new(),
        previous_runs: Vec::new(),
        spec_approval: None,
        provider: Some("codex".to_string()),
        post_merge: None,
        data: af_factory_core::StageData::Building {
            request_id: "req-2".to_string(),
            run: None,
        },
    };
    let unattached_spec_pending = af_factory_core::ItemState {
        id: "unattached-spec-pending".to_string(),
        spec_approval: Some(af_factory_core::SpecApprovalRecord {
            state: af_factory_core::SpecApprovalState::Pending,
            requested_at: Some("2026-12-05T00:00:00Z".to_string()),
            decided_at: None,
            by: None,
            feedback: None,
            rounds: 0,
            sent_at: None,
        }),
        ..unattached_non_spec.clone()
    };
    assert!(af_desk_db::factory::is_item_in_flight_for_drain(
        &unattached_non_spec
    ));
    assert!(!af_desk_db::factory::is_item_in_flight_for_drain(
        &unattached_spec_pending
    ));

    let drain_ids: std::collections::BTreeSet<String> =
        ["drain-item-1".to_string()].into_iter().collect();
    assert!(!af_desk_db::factory::is_item_in_flight_for_drain_with_ids(
        &unattached_non_spec,
        &drain_ids
    ));
    let unattached_in_drain = af_factory_core::ItemState {
        id: "drain-item-1".to_string(),
        ..unattached_non_spec.clone()
    };
    assert!(af_desk_db::factory::is_item_in_flight_for_drain_with_ids(
        &unattached_in_drain,
        &drain_ids
    ));

    let queued_retry = af_factory_core::ItemState {
        id: "drain-item-1".to_string(),
        data: af_factory_core::StageData::Queued {
            request_id: "req-1".to_string(),
            resume_required: false,
        },
        ..unattached_non_spec.clone()
    };
    let queued_other = af_factory_core::ItemState {
        id: "other-item".to_string(),
        ..queued_retry.clone()
    };
    assert!(af_desk_db::factory::is_item_in_flight_for_drain_with_ids(
        &queued_retry,
        &drain_ids
    ));
    assert!(!af_desk_db::factory::is_item_in_flight_for_drain_with_ids(
        &queued_other,
        &drain_ids
    ));

    db.archive_project(&pid).expect("archive");
    let archived_err = db
        .start_project_drain(&pid, None, 1_764_892_800)
        .expect_err("archived drain rejected");
    assert!(matches!(
        archived_err,
        af_desk_db::DbError::Conflict {
            code: "project_archived",
            ..
        }
    ));

    drop(db);
    let _ = fs::remove_dir_all(&dir);
}
