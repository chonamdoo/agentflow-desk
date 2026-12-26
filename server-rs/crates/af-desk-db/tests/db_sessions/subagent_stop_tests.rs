use af_desk_db::migrate::DeskDb;
use af_desk_db_core::DbError;
use chrono::Utc;
use rusqlite::params;
use serde_json::json;

use af_desk_db::subagent_stop::*;

fn seed_active_subagent(db: &DeskDb, item_id: &str, child_id: &str) -> String {
    let (session, _) = db
        .create_session(
            &json!({"provider": "claude", "role": "worker"}),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("create session");
    let session_id = session.id;
    let now = Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, 'root', ?2)",
            params![&session_id, now],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES (?1, 'turn-1', 'root', 'running', ?2)",
            params![&session_id, now],
        )?;
        let data = json!({
            "id": item_id,
            "kind": "subagent",
            "status": "in_progress",
            "childThreadId": child_id
        })
        .to_string();
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, ?2, 'root', 'turn-1', 1, 'subagent', 'in_progress', ?3, ?4, ?4)",
            params![&session_id, item_id, data, now],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
             VALUES (?1, ?2, 'root', ?3, ?4)",
            params![&session_id, child_id, item_id, now],
        )?;
        Ok(())
    })
    .expect("seed active subagent");
    session_id
}

#[test]
fn subagent_stop_persists_once_per_generation_and_reconciles_to_unknown_on_boot() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let s1 = seed_active_subagent(&db, "item-1", "child-1");
    let s2 = seed_active_subagent(&db, "item-2", "child-2");

    let inserted = db
        .insert_subagent_stop_in_flight(InsertSubagentStopParams {
            session_id: &s1,
            item_id: "item-1",
            child_thread_id: "child-1",
            turn_id: "turn-1",
            task_id: "task-1",
            control_id_sha256: "hash-1",
            principal_key: "local",
            request_id: "req-1",
        })
        .expect("insert first");
    assert!(inserted);

    let duplicate = db
        .insert_subagent_stop_in_flight(InsertSubagentStopParams {
            session_id: &s1,
            item_id: "item-1",
            child_thread_id: "child-1",
            turn_id: "turn-1",
            task_id: "task-1",
            control_id_sha256: "hash-2",
            principal_key: "mobile:dev",
            request_id: "req-2",
        })
        .expect("duplicate ignored");
    assert!(!duplicate);

    let next_gen = db
        .insert_subagent_stop_in_flight(InsertSubagentStopParams {
            session_id: &s1,
            item_id: "item-1",
            child_thread_id: "child-1",
            turn_id: "turn-2",
            task_id: "task-2",
            control_id_sha256: "hash-next",
            principal_key: "local",
            request_id: "req-next",
        })
        .expect("next generation allowed");
    assert!(next_gen);

    assert!(
        db.settle_subagent_stop_request(&s1, "item-1", "req-1", SubagentStopState::Requested)
            .expect("settle requested")
    );
    assert!(
        db.insert_subagent_stop_in_flight(InsertSubagentStopParams {
            session_id: &s2,
            item_id: "item-2",
            child_thread_id: "child-2",
            turn_id: "turn-1",
            task_id: "task-2",
            control_id_sha256: "hash-3",
            principal_key: "local",
            request_id: "req-3",
        })
        .expect("insert second")
    );

    let repaired = db
        .with_conn(reconcile_subagent_stop_requests_on_boot)
        .expect("boot reconcile");
    assert_eq!(repaired, 3);

    let r1 = db
        .get_subagent_stop_request_for_generation(&s1, "item-1", "turn-1", "task-1")
        .expect("load r1")
        .expect("r1 exists");
    assert_eq!(r1.state, SubagentStopState::Unknown);
    let r2 = db
        .get_subagent_stop_request(&s2, "item-2")
        .expect("load r2")
        .expect("r2 exists");
    assert_eq!(r2.state, SubagentStopState::Unknown);
}

#[test]
fn subagent_stop_insert_rejects_missing_and_terminal_items() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let s1 = seed_active_subagent(&db, "item-term", "child-term");

    let missing = db.insert_subagent_stop_in_flight(InsertSubagentStopParams {
        session_id: &s1,
        item_id: "item-missing",
        child_thread_id: "child-term",
        turn_id: "turn-1",
        task_id: "task-1",
        control_id_sha256: "hash",
        principal_key: "local",
        request_id: "req-missing",
    });
    assert!(matches!(
        missing,
        Err(DbError::NotFound {
            code: "subagent_not_found",
            ..
        })
    ));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE items SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
            params![&s1, "item-term"],
        )?;
        Ok(())
    })
    .expect("complete item");

    let stale = db.insert_subagent_stop_in_flight(InsertSubagentStopParams {
        session_id: &s1,
        item_id: "item-term",
        child_thread_id: "child-term",
        turn_id: "turn-1",
        task_id: "task-1",
        control_id_sha256: "hash",
        principal_key: "local",
        request_id: "req-stale",
    });
    assert!(matches!(
        stale,
        Err(DbError::Conflict {
            code: "subagent_stale",
            ..
        })
    ));
    assert!(
        db.get_subagent_stop_request(&s1, "item-term")
            .expect("query")
            .is_none()
    );
}
