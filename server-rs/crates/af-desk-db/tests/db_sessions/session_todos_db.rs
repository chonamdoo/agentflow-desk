use af_desk_db::session_todos::{
    ERR_TODO_IDEMPOTENCY_MISMATCH, ERR_TODO_PARENT_NOT_FOUND, ERR_TODO_REVISION_CONFLICT,
    ERR_TODO_SESSION_ARCHIVED, ERR_TODO_SINGLE_WRITER_CONFLICT, ERR_TODO_TOO_MANY_ENTRIES,
    ERR_TODO_WRITE_DISABLED, SessionTodosStore,
};
use af_desk_db::test_support::migrations_dir;
use af_desk_db::{DbError, DeskDb};
use af_protocol::session_todos::{
    SESSION_TODO_MAX_ENTRIES, SESSION_TODO_MAX_TEXT_CHARS, TodoPlanChangeEnvelope,
    TodoPlanChangeSemantics, TodoPlanEntry, TodoPlanSource, TodoStepStatus, TodoTrackingMode,
};

fn seed_session(db: &DeskDb, session_id: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions
                 (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                  status, cwd, created_at, updated_at)
             VALUES (?1, 'worker', 'user', 'todo test', ?2, 'write',
                     'provider-alpha', 'standard', 'idle', '/tmp/todo-test',
                     '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
            [session_id, &format!("wk-{session_id}")],
        )?;
        Ok(())
    })
    .expect("seed session");
}

fn entry(
    id: &str,
    position: u32,
    text: &str,
    status: TodoStepStatus,
    source: TodoPlanSource,
    supersedes_id: Option<&str>,
) -> TodoPlanEntry {
    TodoPlanEntry {
        entry_id: id.to_string(),
        native_id: None,
        position,
        entry_revision: 1,
        text: text.to_string(),
        status,
        source,
        supersedes_id: supersedes_id.map(str::to_string),
    }
}

fn make_env(
    session_id: &str,
    operation_id: &str,
    base_revision: u64,
    semantics: TodoPlanChangeSemantics,
    source: TodoPlanSource,
    entries: Vec<TodoPlanEntry>,
) -> TodoPlanChangeEnvelope {
    TodoPlanChangeEnvelope {
        session_id: session_id.to_string(),
        root_thread_id: format!("thr-{session_id}"),
        turn_id: "turn-1".to_string(),
        attempt_id: "att-1".to_string(),
        generation: 1,
        plan_id: format!("plan-{session_id}"),
        source,
        source_cursor: Some("seq-1".to_string()),
        operation_id: operation_id.to_string(),
        base_revision,
        semantics,
        entries,
        remove: Vec::new(),
        complete_input: matches!(
            semantics,
            TodoPlanChangeSemantics::ReplaceComplete | TodoPlanChangeSemantics::Clear
        ),
        confirmed: true,
        correlation_id: format!("corr-{operation_id}"),
    }
}

fn table_count(db: &DeskDb, table: &str, session_id: &str) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE session_id = ?1"),
            [session_id],
            |r| r.get(0),
        )?)
    })
    .expect("count rows")
}

#[test]
fn session_todos_migration_applies_cleanly_and_is_idempotent() {
    let dir = migrations_dir();
    let sql = std::fs::read_to_string(dir.join("20261226210000_session_todos/migration.sql"))
        .expect("read migration sql");
    let db = DeskDb::open_in_memory(Some(&dir)).expect("open db");
    db.with_conn(|conn| {
        for stmt in sql.split("--> statement-breakpoint") {
            let trimmed = stmt.trim();
            if !trimmed.is_empty() {
                conn.execute_batch(trimmed)?;
            }
        }
        for table in [
            "session_todo_plans",
            "session_todos",
            "session_todo_history",
        ] {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                [table],
                |r| r.get(0),
            )?;
            assert!(exists, "missing table {table}");
        }
        Ok(())
    })
    .expect("re-apply migration idempotently");
}

#[test]
fn session_todos_full_lifecycle_preserves_history_and_soft_deletes() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-life");

    assert!(db.get_session_todos("s-life").expect("initial").is_none());

    let rep = db
        .apply_session_todo_change(
            &make_env(
                "s-life",
                "op-1",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::FallbackMcp,
                vec![
                    entry(
                        "e1",
                        0,
                        "Inspect contract",
                        TodoStepStatus::InProgress,
                        TodoPlanSource::FallbackMcp,
                        None,
                    ),
                    entry(
                        "e2",
                        1,
                        "Write persistence layer",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        None,
                    ),
                ],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("replace");
    assert!(rep.changed);
    assert!(!rep.deduplicated);
    assert_eq!(rep.active_count, 2);
    assert_eq!(rep.assigned_ids, vec!["e1", "e2"]);
    assert_eq!(rep.state.snapshot.plan_revision, 1);
    assert!(rep.state.snapshot.active);
    assert_eq!(
        rep.state.tracking_mode,
        TodoTrackingMode::FallbackMcpTodoTool
    );

    let patch = db
        .apply_session_todo_change(
            &make_env(
                "s-life",
                "op-2",
                1,
                TodoPlanChangeSemantics::Patch,
                TodoPlanSource::FallbackMcp,
                vec![entry(
                    "e1",
                    0,
                    "Inspect contract",
                    TodoStepStatus::Completed,
                    TodoPlanSource::FallbackMcp,
                    None,
                )],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("patch");
    assert!(patch.changed);
    assert_eq!(patch.state.snapshot.plan_revision, 2);
    assert_eq!(
        patch.state.snapshot.entries[0].status,
        TodoStepStatus::Completed
    );
    assert_eq!(patch.state.snapshot.entries[0].entry_revision, 2);

    let split = db
        .apply_session_todo_change(
            &make_env(
                "s-life",
                "op-3",
                2,
                TodoPlanChangeSemantics::Split,
                TodoPlanSource::FallbackMcp,
                vec![
                    entry(
                        "e2a",
                        1,
                        "Add migration",
                        TodoStepStatus::InProgress,
                        TodoPlanSource::FallbackMcp,
                        Some("e2"),
                    ),
                    entry(
                        "e2b",
                        2,
                        "Add CRUD tests",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("e2"),
                    ),
                ],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("split");
    assert!(split.changed);
    assert_eq!(split.active_count, 3);
    assert_eq!(split.state.snapshot.plan_revision, 3);
    let ids: Vec<&str> = split
        .state
        .snapshot
        .entries
        .iter()
        .map(|e| e.entry_id.as_str())
        .collect();
    assert_eq!(ids, vec!["e1", "e2a", "e2b"]);
    assert_eq!(
        split.state.snapshot.entries[1].supersedes_id.as_deref(),
        Some("e2")
    );

    let mut rm_env = make_env(
        "s-life",
        "op-4",
        3,
        TodoPlanChangeSemantics::Patch,
        TodoPlanSource::FallbackMcp,
        Vec::new(),
    );
    rm_env.remove.push("e2b".to_string());
    let rm = db
        .apply_session_todo_change(&rm_env, TodoTrackingMode::FallbackMcpTodoTool)
        .expect("remove");
    assert!(rm.changed);
    assert_eq!(rm.active_count, 2);
    assert_eq!(rm.state.snapshot.plan_revision, 4);

    let cleared = db
        .apply_session_todo_change(
            &make_env(
                "s-life",
                "op-5",
                4,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("clear");
    assert!(cleared.changed);
    assert_eq!(cleared.active_count, 0);
    assert_eq!(cleared.state.snapshot.plan_revision, 5);
    assert!(!cleared.state.snapshot.active);
    assert!(cleared.state.snapshot.entries.is_empty());

    let fetched = db
        .get_session_todos("s-life")
        .expect("get after clear")
        .expect("explicit clear must remain distinct from None");
    assert!(!fetched.snapshot.active);
    assert!(fetched.snapshot.entries.is_empty());
    assert_eq!(fetched.snapshot.plan_revision, 5);

    assert_eq!(table_count(&db, "session_todos", "s-life"), 4);
    assert_eq!(table_count(&db, "session_work_items", "s-life"), 0);

    let history = db
        .list_session_todo_history("s-life", Some("plan-s-life"))
        .expect("history");
    assert_eq!(history.len(), 5);
    assert_eq!(
        history[0].semantics,
        TodoPlanChangeSemantics::ReplaceComplete
    );
    assert_eq!(history[2].semantics, TodoPlanChangeSemantics::Split);
    assert_eq!(history[4].semantics, TodoPlanChangeSemantics::Clear);
}

#[test]
fn session_todos_revision_conflict_and_split_missing_parent_roll_back_atomically() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-atomic");

    db.apply_session_todo_change(
        &make_env(
            "s-atomic",
            "op-1",
            0,
            TodoPlanChangeSemantics::ReplaceComplete,
            TodoPlanSource::NativeTool,
            vec![entry(
                "e1",
                0,
                "Initial step",
                TodoStepStatus::InProgress,
                TodoPlanSource::NativeTool,
                None,
            )],
        ),
        TodoTrackingMode::NativeStructuredPlanTool,
    )
    .expect("seed plan");

    let conflict = db
        .apply_session_todo_change(
            &make_env(
                "s-atomic",
                "op-stale",
                0,
                TodoPlanChangeSemantics::Patch,
                TodoPlanSource::NativeTool,
                vec![entry(
                    "e2",
                    1,
                    "Must not persist",
                    TodoStepStatus::Pending,
                    TodoPlanSource::NativeTool,
                    None,
                )],
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
        )
        .expect_err("stale revision must fail");
    assert!(matches!(
        conflict,
        DbError::Conflict {
            code: ERR_TODO_REVISION_CONFLICT,
            ..
        }
    ));

    let missing_parent = db
        .apply_session_todo_change(
            &make_env(
                "s-atomic",
                "op-bad-split",
                1,
                TodoPlanChangeSemantics::Split,
                TodoPlanSource::NativeTool,
                vec![
                    entry(
                        "e9a",
                        1,
                        "Child A",
                        TodoStepStatus::Pending,
                        TodoPlanSource::NativeTool,
                        Some("e9"),
                    ),
                    entry(
                        "e9b",
                        2,
                        "Child B",
                        TodoStepStatus::Pending,
                        TodoPlanSource::NativeTool,
                        Some("e9"),
                    ),
                ],
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
        )
        .expect_err("missing split parent must fail");
    assert!(matches!(
        missing_parent,
        DbError::NotFound {
            code: ERR_TODO_PARENT_NOT_FOUND,
            ..
        }
    ));

    let state = db
        .get_session_todos("s-atomic")
        .expect("read")
        .expect("state");
    assert_eq!(state.snapshot.plan_revision, 1);
    assert_eq!(state.snapshot.entries.len(), 1);
    assert_eq!(state.snapshot.entries[0].entry_id, "e1");
    assert_eq!(table_count(&db, "session_todo_history", "s-atomic"), 1);
}

#[test]
fn session_todos_idempotency_and_single_writer_invariants_hold() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-idem");

    let env = make_env(
        "s-idem",
        "op-same",
        0,
        TodoPlanChangeSemantics::ReplaceComplete,
        TodoPlanSource::NativeTool,
        vec![entry(
            "e1",
            0,
            "Step one",
            TodoStepStatus::Pending,
            TodoPlanSource::NativeTool,
            None,
        )],
    );
    let first = db
        .apply_session_todo_change(&env, TodoTrackingMode::NativeStructuredPlanTool)
        .expect("first write");
    let replay = db
        .apply_session_todo_change(&env, TodoTrackingMode::NativeStructuredPlanTool)
        .expect("idempotent replay");
    assert!(replay.deduplicated);
    assert_eq!(
        replay.state.snapshot.plan_revision,
        first.state.snapshot.plan_revision
    );
    assert_eq!(table_count(&db, "session_todo_history", "s-idem"), 1);

    let mut mutated = env.clone();
    mutated.entries[0].text = "Different payload".to_string();
    let mismatch = db
        .apply_session_todo_change(&mutated, TodoTrackingMode::NativeStructuredPlanTool)
        .expect_err("idempotency mismatch must fail");
    assert!(matches!(
        mismatch,
        DbError::Conflict {
            code: ERR_TODO_IDEMPOTENCY_MISMATCH,
            ..
        }
    ));

    let disabled = db
        .apply_session_todo_change(
            &make_env(
                "s-idem",
                "op-disabled",
                1,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::ObserveOnly,
        )
        .expect_err("observe_only must reject writes");
    assert!(matches!(
        disabled,
        DbError::Forbidden {
            code: ERR_TODO_WRITE_DISABLED,
            ..
        }
    ));

    let switched_writer = db
        .apply_session_todo_change(
            &make_env(
                "s-idem",
                "op-switch",
                1,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("switching writer mode within same attempt must fail");
    assert!(matches!(
        switched_writer,
        DbError::Conflict {
            code: ERR_TODO_SINGLE_WRITER_CONFLICT,
            ..
        }
    ));

    let mismatched_source = db
        .apply_session_todo_change(
            &make_env(
                "s-idem",
                "op-bad-src",
                1,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
        )
        .expect_err("mismatched source must fail");
    assert!(matches!(
        mismatched_source,
        DbError::Conflict {
            code: ERR_TODO_SINGLE_WRITER_CONFLICT,
            ..
        }
    ));
}

#[test]
fn session_todos_enforces_entry_cap_and_payload_limits() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-cap");

    let too_long = "x".repeat(SESSION_TODO_MAX_TEXT_CHARS + 1);
    let long_err = db
        .apply_session_todo_change(
            &make_env(
                "s-cap",
                "op-long",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::FallbackMcp,
                vec![entry(
                    "e1",
                    0,
                    &too_long,
                    TodoStepStatus::Pending,
                    TodoPlanSource::FallbackMcp,
                    None,
                )],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("overlong text must fail");
    assert!(matches!(
        long_err,
        DbError::InvalidInput {
            code: "entry_text_too_long",
            ..
        }
    ));

    let full_entries: Vec<TodoPlanEntry> = (0..SESSION_TODO_MAX_ENTRIES)
        .map(|i| {
            entry(
                &format!("e-{i}"),
                i as u32,
                "Step",
                TodoStepStatus::Pending,
                TodoPlanSource::FallbackMcp,
                None,
            )
        })
        .collect();
    db.apply_session_todo_change(
        &make_env(
            "s-cap",
            "op-full",
            0,
            TodoPlanChangeSemantics::ReplaceComplete,
            TodoPlanSource::FallbackMcp,
            full_entries,
        ),
        TodoTrackingMode::FallbackMcpTodoTool,
    )
    .expect("exact cap succeeds");

    let overflow_err = db
        .apply_session_todo_change(
            &make_env(
                "s-cap",
                "op-overflow",
                1,
                TodoPlanChangeSemantics::Patch,
                TodoPlanSource::FallbackMcp,
                vec![entry(
                    "e-overflow",
                    256,
                    "Over cap",
                    TodoStepStatus::Pending,
                    TodoPlanSource::FallbackMcp,
                    None,
                )],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("patch past cap must roll back");
    assert!(matches!(
        overflow_err,
        DbError::InvalidInput {
            code: ERR_TODO_TOO_MANY_ENTRIES,
            ..
        }
    ));
    let state = db.get_session_todos("s-cap").expect("get").expect("state");
    assert_eq!(state.snapshot.plan_revision, 1);
    assert_eq!(state.snapshot.entries.len(), SESSION_TODO_MAX_ENTRIES);
}

#[test]
fn session_todos_isolates_sessions_rejects_archived_and_cleans_on_purge() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-a");
    seed_session(&db, "s-b");

    db.apply_session_todo_change(
        &make_env(
            "s-a",
            "op-a1",
            0,
            TodoPlanChangeSemantics::ReplaceComplete,
            TodoPlanSource::NativeTool,
            vec![entry(
                "shared-id",
                0,
                "Session A step",
                TodoStepStatus::InProgress,
                TodoPlanSource::NativeTool,
                None,
            )],
        ),
        TodoTrackingMode::NativeStructuredPlanTool,
    )
    .expect("seed s-a");
    db.apply_session_todo_change(
        &make_env(
            "s-b",
            "op-b1",
            0,
            TodoPlanChangeSemantics::ReplaceComplete,
            TodoPlanSource::FallbackMcp,
            vec![entry(
                "shared-id",
                0,
                "Session B step",
                TodoStepStatus::Pending,
                TodoPlanSource::FallbackMcp,
                None,
            )],
        ),
        TodoTrackingMode::FallbackMcpTodoTool,
    )
    .expect("seed s-b");

    let state_a = db.get_session_todos("s-a").expect("get a").expect("a");
    let state_b = db.get_session_todos("s-b").expect("get b").expect("b");
    assert_eq!(state_a.snapshot.entries[0].text, "Session A step");
    assert_eq!(state_b.snapshot.entries[0].text, "Session B step");

    db.delete_session("s-a", |_| None).expect("delete s-a");
    for table in [
        "session_todos",
        "session_todo_plans",
        "session_todo_history",
    ] {
        assert_eq!(table_count(&db, table, "s-a"), 0, "orphan in {table}");
        assert_eq!(table_count(&db, table, "s-b"), 1, "s-b intact in {table}");
    }

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET archived_at = '2026-12-26T01:00:00Z' WHERE id = 's-b'",
            [],
        )?;
        Ok(())
    })
    .expect("archive s-b");
    let archived_err = db
        .apply_session_todo_change(
            &make_env(
                "s-b",
                "op-b-archived",
                1,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("archived session must reject todo writes");
    assert!(matches!(
        archived_err,
        DbError::Conflict {
            code: ERR_TODO_SESSION_ARCHIVED,
            ..
        }
    ));
}
