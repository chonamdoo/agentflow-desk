use af_desk_db::session_todos::{
    ERR_TODO_IDEMPOTENCY_MISMATCH, ERR_TODO_PARENT_NOT_FOUND, ERR_TODO_REVISION_CONFLICT,
    ERR_TODO_SESSION_ARCHIVED, ERR_TODO_SINGLE_WRITER_CONFLICT,
    ERR_TODO_SPLIT_PARENT_CHILD_OVERLAP, ERR_TODO_TOO_MANY_ENTRIES, ERR_TODO_WRITE_DISABLED,
    SessionTodosStore,
};
use af_desk_db::test_support::migrations_dir;
use af_desk_db::{
    DbError, DeskDb, UpsertSessionWorkItemInput, WORK_ITEM_STATUS_OPEN, WorkItemActor,
};
use af_protocol::session_todos::{
    SESSION_TODO_MAX_ENTRIES, SESSION_TODO_MAX_TEXT_CHARS, TodoPlanChangeEnvelope,
    TodoPlanChangeSemantics, TodoPlanEntry, TodoPlanSource, TodoStepStatus, TodoTrackingMode,
};
use serde_json::Value;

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

fn todo_events(db: &DeskDb, session_id: &str) -> Vec<(i64, Value)> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT seq, payload FROM events
             WHERE session_id = ?1 AND type = 'session.todo_plan.changed'
             ORDER BY seq ASC",
        )?;
        let rows = stmt
            .query_map([session_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (seq, raw) in rows {
            out.push((seq, serde_json::from_str(&raw)?));
        }
        Ok(out)
    })
    .expect("query todo events")
}

fn seed_session_with_project(
    db: &DeskDb,
    session_id: &str,
    project_id: &str,
    archived_at: Option<&str>,
) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at, archived_at)
             VALUES (?1, 'repo', ?2, ?3, ?4, '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z', ?5)",
            rusqlite::params![
                project_id,
                format!("proj-{project_id}"),
                format!("slug-{project_id}"),
                format!("/tmp/proj-{project_id}"),
                archived_at
            ],
        )?;
        conn.execute(
            "INSERT INTO sessions
                 (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy,
                  status, cwd, created_at, updated_at)
             VALUES (?1, ?2, 'worker', 'user', 'todo test', ?3, 'write',
                     'provider-alpha', 'standard', 'idle', '/tmp/todo-test',
                     '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
            rusqlite::params![session_id, project_id, format!("wk-{session_id}")],
        )?;
        Ok(())
    })
    .expect("seed session with project");
}

#[test]
fn session_todos_rejects_split_parent_child_overlap_and_mixed_entry_sources() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-r2-guards");

    let mixed_source_err = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-guards",
                "op-mixed-src",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::FallbackMcp,
                vec![
                    entry(
                        "e1",
                        0,
                        "Valid source",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        None,
                    ),
                    entry(
                        "e2",
                        1,
                        "Mismatched source",
                        TodoStepStatus::Pending,
                        TodoPlanSource::NativeTool,
                        None,
                    ),
                ],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("mixed entry source must fail");
    assert!(matches!(
        mixed_source_err,
        DbError::Conflict {
            code: ERR_TODO_SINGLE_WRITER_CONFLICT,
            ..
        }
    ));

    let provisional_err = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-guards",
                "op-provisional-src",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::FallbackMcp,
                vec![entry(
                    "e1",
                    0,
                    "Provisional entry",
                    TodoStepStatus::Pending,
                    TodoPlanSource::ObservedProvisional,
                    None,
                )],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("observed_provisional entry must fail");
    assert!(matches!(
        provisional_err,
        DbError::Conflict {
            code: ERR_TODO_SINGLE_WRITER_CONFLICT,
            ..
        }
    ));
    assert!(todo_events(&db, "s-r2-guards").is_empty());

    let seeded = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-guards",
                "op-seed",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::FallbackMcp,
                vec![
                    entry(
                        "p1",
                        0,
                        "Parent 1",
                        TodoStepStatus::InProgress,
                        TodoPlanSource::FallbackMcp,
                        None,
                    ),
                    entry(
                        "p2",
                        1,
                        "Parent 2",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        None,
                    ),
                ],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("seed parents");
    assert_eq!(todo_events(&db, "s-r2-guards").len(), 1);

    let overlap_err = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-guards",
                "op-split-overlap",
                1,
                TodoPlanChangeSemantics::Split,
                TodoPlanSource::FallbackMcp,
                vec![
                    entry(
                        "p2",
                        0,
                        "Overlaps parent p2",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("p1"),
                    ),
                    entry(
                        "c1b",
                        1,
                        "Second child of p1",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("p1"),
                    ),
                    entry(
                        "c2a",
                        2,
                        "First child of p2",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("p2"),
                    ),
                    entry(
                        "c2b",
                        3,
                        "Second child of p2",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("p2"),
                    ),
                ],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("split parent/child overlap must fail");
    assert!(matches!(
        overlap_err,
        DbError::InvalidInput {
            code: ERR_TODO_SPLIT_PARENT_CHILD_OVERLAP,
            ..
        }
    ));

    let after = db
        .get_session_todos("s-r2-guards")
        .expect("read")
        .expect("state");
    assert_eq!(
        after.snapshot.plan_revision,
        seeded.state.snapshot.plan_revision
    );
    let ids: Vec<&str> = after
        .snapshot
        .entries
        .iter()
        .map(|e| e.entry_id.as_str())
        .collect();
    assert_eq!(ids, vec!["p1", "p2"]);
    assert_eq!(todo_events(&db, "s-r2-guards").len(), 1);
    assert_eq!(table_count(&db, "session_todo_history", "s-r2-guards"), 1);
}

#[test]
fn session_todos_replay_after_subsequent_write_matches_latest_state_and_emits_no_events() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-r2-replay");

    let op1 = make_env(
        "s-r2-replay",
        "op-1",
        0,
        TodoPlanChangeSemantics::ReplaceComplete,
        TodoPlanSource::NativeTool,
        vec![entry(
            "e1",
            0,
            "First step",
            TodoStepStatus::InProgress,
            TodoPlanSource::NativeTool,
            None,
        )],
    );
    let first = db
        .apply_session_todo_change(&op1, TodoTrackingMode::NativeStructuredPlanTool)
        .expect("op-1");
    assert_eq!(first.active_count, 1);

    let op2 = make_env(
        "s-r2-replay",
        "op-2",
        1,
        TodoPlanChangeSemantics::ReplaceComplete,
        TodoPlanSource::NativeTool,
        vec![
            entry(
                "e1",
                0,
                "First step",
                TodoStepStatus::Completed,
                TodoPlanSource::NativeTool,
                None,
            ),
            entry(
                "e2",
                1,
                "Second step",
                TodoStepStatus::Pending,
                TodoPlanSource::NativeTool,
                None,
            ),
        ],
    );
    let second = db
        .apply_session_todo_change(&op2, TodoTrackingMode::NativeStructuredPlanTool)
        .expect("op-2");
    assert_eq!(second.active_count, 2);
    assert_eq!(second.state.snapshot.plan_revision, 2);

    let events_before = todo_events(&db, "s-r2-replay");
    assert_eq!(events_before.len(), 2);

    let replay = db
        .apply_session_todo_change(&op1, TodoTrackingMode::NativeStructuredPlanTool)
        .expect("replay op-1");
    assert!(replay.deduplicated);
    assert_eq!(replay.state.snapshot.plan_revision, 2);
    assert_eq!(replay.state.snapshot.entries.len(), 2);
    assert_eq!(
        replay.active_count,
        u32::try_from(replay.state.snapshot.entries.len()).expect("len")
    );
    assert_eq!(todo_events(&db, "s-r2-replay").len(), 2);
    assert_eq!(table_count(&db, "session_todo_history", "s-r2-replay"), 2);
}

#[test]
fn session_todos_emits_matching_events_and_leaves_work_items_untouched() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-r2-events");

    let work_item = db
        .upsert_session_work_item(
            "s-r2-events",
            UpsertSessionWorkItemInput {
                id: Some("wi-human-1".to_string()),
                title: "Human checklist item".to_string(),
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(0),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("seed work item")
        .item;
    let work_history_before = db
        .list_session_work_item_history("s-r2-events", Some("wi-human-1"))
        .expect("work item history before");

    let rep = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-events",
                "op-ev-1",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::FallbackMcp,
                vec![entry(
                    "e1",
                    0,
                    "AI step",
                    TodoStepStatus::InProgress,
                    TodoPlanSource::FallbackMcp,
                    None,
                )],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("replace");
    let created_ts = rep.state.entry_timestamps[0].created_at.clone();
    let updated_ts = rep.state.entry_timestamps[0].updated_at.clone();

    let mut same_entry_new_plan = make_env(
        "s-r2-events",
        "op-ev-2",
        1,
        TodoPlanChangeSemantics::Patch,
        TodoPlanSource::FallbackMcp,
        vec![entry(
            "e1",
            0,
            "AI step",
            TodoStepStatus::InProgress,
            TodoPlanSource::FallbackMcp,
            None,
        )],
    );
    same_entry_new_plan.plan_id = "plan-moved".to_string();
    let moved = db
        .apply_session_todo_change(&same_entry_new_plan, TodoTrackingMode::FallbackMcpTodoTool)
        .expect("plan_id only update");
    assert_eq!(moved.state.entry_timestamps[0].created_at, created_ts);
    assert_eq!(moved.state.entry_timestamps[0].updated_at, updated_ts);

    let split = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-events",
                "op-ev-3",
                2,
                TodoPlanChangeSemantics::Split,
                TodoPlanSource::FallbackMcp,
                vec![
                    entry(
                        "e1a",
                        0,
                        "Sub step A",
                        TodoStepStatus::Completed,
                        TodoPlanSource::FallbackMcp,
                        Some("e1"),
                    ),
                    entry(
                        "e1b",
                        1,
                        "Sub step B",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("e1"),
                    ),
                ],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("split");

    let cleared = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-events",
                "op-ev-4",
                3,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect("clear");

    let events = todo_events(&db, "s-r2-events");
    assert_eq!(events.len(), 4);
    assert_eq!(rep.state.snapshot.last_seq, events[0].0 as u64);
    assert_eq!(moved.state.snapshot.last_seq, events[1].0 as u64);
    assert_eq!(split.state.snapshot.last_seq, events[2].0 as u64);
    assert_eq!(cleared.state.snapshot.last_seq, events[3].0 as u64);
    assert_eq!(events[0].1["sessionId"], "s-r2-events");
    assert_eq!(events[0].1["planId"], "plan-s-r2-events");
    assert_eq!(events[0].1["planRevision"], 1);
    assert_eq!(events[0].1["semantics"], "replace_complete");
    assert_eq!(events[0].1["active"], true);
    assert_eq!(events[0].1["activeCount"], 1);
    assert_eq!(events[0].1["trackingMode"], "fallback_mcp_todo_tool");
    assert_eq!(events[0].1["source"], "fallback_mcp");
    assert_eq!(events[0].1["turnId"], "turn-1");
    assert_eq!(events[0].1["correlationId"], "corr-op-ev-1");
    assert_eq!(events[3].1["active"], false);
    assert_eq!(events[3].1["activeCount"], 0);

    let failed = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-events",
                "op-ev-stale",
                0,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("stale revision must fail");
    assert!(matches!(
        failed,
        DbError::Conflict {
            code: ERR_TODO_REVISION_CONFLICT,
            ..
        }
    ));
    let missing_parent = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-events",
                "op-ev-missing",
                4,
                TodoPlanChangeSemantics::Split,
                TodoPlanSource::FallbackMcp,
                vec![
                    entry(
                        "x1",
                        0,
                        "Child 1",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("nope"),
                    ),
                    entry(
                        "x2",
                        1,
                        "Child 2",
                        TodoStepStatus::Pending,
                        TodoPlanSource::FallbackMcp,
                        Some("nope"),
                    ),
                ],
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("missing parent must fail");
    assert!(matches!(
        missing_parent,
        DbError::NotFound {
            code: ERR_TODO_PARENT_NOT_FOUND,
            ..
        }
    ));
    assert_eq!(todo_events(&db, "s-r2-events").len(), 4);

    let (work_item_after, _, work_history_after) = db
        .get_session_work_item_detail_with_history("s-r2-events", "wi-human-1")
        .expect("work item after");
    assert_eq!(work_item_after, work_item);
    assert_eq!(work_history_after, work_history_before);
}

#[test]
fn session_todos_fences_prior_turn_attempts_and_archived_projects() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-r2-fence");

    let t1 = make_env(
        "s-r2-fence",
        "op-t1",
        0,
        TodoPlanChangeSemantics::ReplaceComplete,
        TodoPlanSource::NativeTool,
        vec![entry(
            "e1",
            0,
            "Turn 1 step",
            TodoStepStatus::InProgress,
            TodoPlanSource::NativeTool,
            None,
        )],
    );
    db.apply_session_todo_change(&t1, TodoTrackingMode::NativeStructuredPlanTool)
        .expect("turn-1 native write");

    let mut t2 = make_env(
        "s-r2-fence",
        "op-t2",
        1,
        TodoPlanChangeSemantics::ReplaceComplete,
        TodoPlanSource::FallbackMcp,
        vec![entry(
            "e2",
            0,
            "Turn 2 step",
            TodoStepStatus::Pending,
            TodoPlanSource::FallbackMcp,
            None,
        )],
    );
    t2.turn_id = "turn-2".to_string();
    t2.attempt_id = "att-2".to_string();
    db.apply_session_todo_change(&t2, TodoTrackingMode::FallbackMcpTodoTool)
        .expect("turn-2 fallback write");

    let delayed_t1 = make_env(
        "s-r2-fence",
        "op-t1-delayed",
        2,
        TodoPlanChangeSemantics::Clear,
        TodoPlanSource::FallbackMcp,
        Vec::new(),
    );
    let fence_err = db
        .apply_session_todo_change(&delayed_t1, TodoTrackingMode::FallbackMcpTodoTool)
        .expect_err("delayed turn-1 attempt switching writer must fail");
    assert!(matches!(
        fence_err,
        DbError::Conflict {
            code: ERR_TODO_SINGLE_WRITER_CONFLICT,
            ..
        }
    ));
    assert_eq!(todo_events(&db, "s-r2-fence").len(), 2);

    seed_session_with_project(
        &db,
        "s-r2-proj-arch",
        "p-arch",
        Some("2026-12-26T00:30:00Z"),
    );
    let proj_err = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-proj-arch",
                "op-proj-arch",
                0,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("archived parent project must reject todo writes");
    assert!(matches!(
        proj_err,
        DbError::Conflict {
            code: ERR_TODO_SESSION_ARCHIVED,
            ..
        }
    ));
    assert!(todo_events(&db, "s-r2-proj-arch").is_empty());

    seed_session(&db, "s-r2-case-arch");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'ARCHIVED' WHERE id = 's-r2-case-arch'",
            [],
        )?;
        Ok(())
    })
    .expect("set uppercase ARCHIVED status");
    let case_err = db
        .apply_session_todo_change(
            &make_env(
                "s-r2-case-arch",
                "op-case-arch",
                0,
                TodoPlanChangeSemantics::Clear,
                TodoPlanSource::FallbackMcp,
                Vec::new(),
            ),
            TodoTrackingMode::FallbackMcpTodoTool,
        )
        .expect_err("case-insensitive ARCHIVED status must reject todo writes");
    assert!(matches!(
        case_err,
        DbError::Conflict {
            code: ERR_TODO_SESSION_ARCHIVED,
            ..
        }
    ));
    assert!(todo_events(&db, "s-r2-case-arch").is_empty());
}

fn seed_root_transcript_with_todo_list(db: &DeskDb, session_id: &str) {
    let root_thread_id = format!("thr-{session_id}");
    let todo_item = serde_json::json!({
        "id": format!("item-todo-{session_id}"),
        "kind": "todo_list",
        "status": "completed",
        "items": [{ "text": "Read copy item", "completed": false }],
    });
    let msg1 = serde_json::json!({
        "id": format!("item-msg1-{session_id}"),
        "kind": "message",
        "status": "completed",
        "role": "assistant",
        "text": "Earlier turn message",
    });
    let msg2 = serde_json::json!({
        "id": format!("item-msg2-{session_id}"),
        "kind": "message",
        "status": "completed",
        "role": "assistant",
        "text": "Latest turn message",
    });
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET root_thread_id = ?2 WHERE id = ?1",
            [session_id, &root_thread_id],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, parent_thread_id, title, created_at)
             VALUES (?1, ?2, NULL, 'root', '2026-12-26T00:00:00Z')",
            [session_id, &root_thread_id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
             VALUES (?1, 'turn-1', ?2, 'completed', '2026-12-26T00:00:01Z', '2026-12-26T00:00:02Z'),
                    (?1, 'turn-2', ?2, 'completed', '2026-12-26T00:00:03Z', '2026-12-26T00:00:04Z')",
            [session_id, &root_thread_id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, ?3, ?2, 'turn-1', 0, 'todo_list', 'completed', ?6, '2026-12-26T00:00:01Z', '2026-12-26T00:00:01Z'),
                    (?1, ?4, ?2, 'turn-1', 1, 'message', 'completed', ?7, '2026-12-26T00:00:02Z', '2026-12-26T00:00:02Z'),
                    (?1, ?5, ?2, 'turn-2', 0, 'message', 'completed', ?8, '2026-12-26T00:00:03Z', '2026-12-26T00:00:03Z')",
            rusqlite::params![
                session_id,
                root_thread_id,
                format!("item-todo-{session_id}"),
                format!("item-msg1-{session_id}"),
                format!("item-msg2-{session_id}"),
                serde_json::to_string(&todo_item)?,
                serde_json::to_string(&msg1)?,
                serde_json::to_string(&msg2)?,
            ],
        )?;
        Ok(())
    })
    .expect("seed transcript with todo_list");
}

fn has_todo_list_item(items: &[af_desk_db::ItemRecord]) -> bool {
    items
        .iter()
        .any(|rec| rec.item.get("kind").and_then(Value::as_str) == Some("todo_list"))
}

#[test]
fn session_snapshot_projects_active_todo_plan_and_hides_blocked_reads() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let sid = "s-snap-todo";
    seed_session(&db, sid);
    seed_root_transcript_with_todo_list(&db, sid);
    let todo_item_id = format!("item-todo-{sid}");
    fn paged_query(turns: usize, item: Option<&str>) -> af_desk_db::read::SnapshotQuery<'_> {
        af_desk_db::read::SnapshotQuery {
            turns,
            before: None,
            item,
            count_earlier: true,
        }
    }

    let initial = db
        .session_snapshot(sid, None)
        .expect("initial snapshot before plan");
    assert!(initial.active_todo_plan.is_none());
    assert!(has_todo_list_item(&initial.items));

    let initial_focused = db
        .session_snapshot(sid, Some(paged_query(1, Some(&todo_item_id))))
        .expect("initial focused snapshot before plan");
    assert!(initial_focused.active_todo_plan.is_none());
    assert!(has_todo_list_item(
        &initial_focused.focused.as_ref().expect("focused").items
    ));

    db.apply_session_todo_change(
        &make_env(
            sid,
            "op-snap-1",
            0,
            TodoPlanChangeSemantics::ReplaceComplete,
            TodoPlanSource::NativeTool,
            vec![entry(
                "e1",
                0,
                "Active snapshot step",
                TodoStepStatus::InProgress,
                TodoPlanSource::NativeTool,
                None,
            )],
        ),
        TodoTrackingMode::NativeStructuredPlanTool,
    )
    .expect("apply active plan");

    let active_full = db
        .session_snapshot(sid, None)
        .expect("active full snapshot");
    let active_plan = active_full
        .active_todo_plan
        .as_ref()
        .expect("active plan present");
    assert_eq!(active_plan.entries.len(), 1);
    assert_eq!(active_plan.entries[0].text, "Active snapshot step");
    assert!(has_todo_list_item(&active_full.items));

    let active_paged = db
        .session_snapshot(sid, Some(paged_query(1, Some(&todo_item_id))))
        .expect("active paged snapshot");
    assert_eq!(
        active_paged
            .active_todo_plan
            .as_ref()
            .expect("active plan in paged")
            .entries
            .len(),
        1
    );
    assert!(has_todo_list_item(
        &active_paged.focused.as_ref().expect("focused").items
    ));
    let active_paged_both = db
        .session_snapshot(sid, Some(paged_query(2, None)))
        .expect("active paged two-turn snapshot");
    assert!(has_todo_list_item(&active_paged_both.items));

    db.apply_session_todo_change(
        &make_env(
            sid,
            "op-snap-clear",
            1,
            TodoPlanChangeSemantics::Clear,
            TodoPlanSource::NativeTool,
            Vec::new(),
        ),
        TodoTrackingMode::NativeStructuredPlanTool,
    )
    .expect("clear plan");
    let cleared = db
        .session_snapshot(sid, None)
        .expect("cleared full snapshot");
    assert!(
        cleared
            .active_todo_plan
            .as_ref()
            .expect("cleared plan retains snapshot")
            .entries
            .is_empty()
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO automation_runs
                 (id, automation_id, project_id, status, triggered_by, started_by,
                  purpose, work_key, scope, session_id, started_at)
             VALUES ('ar-snap-1', 'auto-1', NULL, 'running', 'schedule', 'automation',
                     'auto run', 'wk-auto', 'write', ?1, '2026-12-26T00:00:05Z')",
            [sid],
        )?;
        Ok(())
    })
    .expect("link automation_runs");

    let auto_full = db
        .session_snapshot(sid, None)
        .expect("automation linked full snapshot");
    assert!(auto_full.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&auto_full.items));
    assert_eq!(auto_full.items.len(), 2);

    let auto_paged = db
        .session_snapshot(sid, Some(paged_query(1, Some(&todo_item_id))))
        .expect("automation linked paged snapshot");
    assert!(auto_paged.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&auto_paged.items));
    assert!(!has_todo_list_item(
        &auto_paged.focused.as_ref().expect("focused").items
    ));
    let auto_paged_both = db
        .session_snapshot(sid, Some(paged_query(2, None)))
        .expect("automation linked paged two-turn snapshot");
    assert!(!has_todo_list_item(&auto_paged_both.items));
    assert_eq!(auto_paged_both.items.len(), 2);

    db.with_conn(|conn| {
        conn.execute("DELETE FROM automation_runs WHERE id = 'ar-snap-1'", [])?;
        conn.execute(
            "UPDATE sessions SET archived_at = '2026-12-26T01:00:00Z' WHERE id = ?1",
            [sid],
        )?;
        Ok(())
    })
    .expect("archive session");

    let arch_full = db
        .session_snapshot(sid, None)
        .expect("archived full snapshot");
    assert!(arch_full.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&arch_full.items));
    assert_eq!(arch_full.items.len(), 2);

    let arch_paged = db
        .session_snapshot(sid, Some(paged_query(1, Some(&todo_item_id))))
        .expect("archived paged snapshot");
    assert!(arch_paged.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&arch_paged.items));
    assert!(!has_todo_list_item(
        &arch_paged.focused.as_ref().expect("focused").items
    ));
    let arch_paged_both = db
        .session_snapshot(sid, Some(paged_query(2, None)))
        .expect("archived paged two-turn snapshot");
    assert!(!has_todo_list_item(&arch_paged_both.items));
    assert_eq!(arch_paged_both.items.len(), 2);

    let bsid = "s-snap-bot-plan";
    seed_session(&db, bsid);
    seed_root_transcript_with_todo_list(&db, bsid);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET started_by = ?2, autonomy = 'full', plan_mode = 1 WHERE id = ?1",
            rusqlite::params![bsid, r#"{"kind":"user","botId":"b1"}"#],
        )?;
        Ok(())
    })
    .expect("set botId + full + plan_mode");
    let bot_plan_full = db
        .session_snapshot(bsid, None)
        .expect("bot plan_mode full snapshot");
    assert!(bot_plan_full.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&bot_plan_full.items));
    let bot_plan_paged = db
        .session_snapshot(bsid, Some(paged_query(2, None)))
        .expect("bot plan_mode paged snapshot");
    assert!(bot_plan_paged.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&bot_plan_paged.items));

    let psid = "s-snap-proj-arch";
    seed_session_with_project(&db, psid, "p-snap-arch", Some("2026-12-26T02:00:00Z"));
    seed_root_transcript_with_todo_list(&db, psid);
    let proj_arch_full = db
        .session_snapshot(psid, None)
        .expect("project archived snapshot");
    assert!(proj_arch_full.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&proj_arch_full.items));

    let pesid = "s-snap-proj-empty-arch";
    seed_session_with_project(&db, pesid, "p-snap-empty-arch", Some(""));
    seed_root_transcript_with_todo_list(&db, pesid);
    let proj_empty_arch = db
        .session_snapshot(pesid, None)
        .expect("project empty-string archived snapshot");
    assert!(proj_empty_arch.project_archived);
    assert!(proj_empty_arch.active_todo_plan.is_none());
    assert!(!has_todo_list_item(&proj_empty_arch.items));
}

#[test]
fn create_session_rejects_malformed_started_by_and_is_non_user_fails_closed() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    for malformed in [
        serde_json::json!({ "kind": 123 }),
        serde_json::json!({ "kind": true }),
        serde_json::json!({ "type": 456 }),
        serde_json::json!({ "kind": null, "type": 123 }),
        serde_json::json!({ "kind": "user", "type": 123 }),
        serde_json::json!([1, 2]),
        serde_json::json!(42),
        serde_json::json!(true),
    ] {
        let err = db
            .create_session(
                &serde_json::json!({
                    "role": "worker",
                    "provider": "provider-alpha",
                    "cwd": "/tmp/todo-test",
                    "startedBy": malformed,
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect_err("malformed startedBy must be rejected");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_started_by",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        assert!(af_desk_db::is_non_user_started_by(&malformed));
    }
    assert!(af_desk_db::is_non_user_started_by(&serde_json::json!({
        "kind": "user",
        "botId": "b1"
    })));
    assert!(af_desk_db::is_non_user_started_by(&serde_json::json!({
        "kind": null,
        "type": "automation"
    })));
    assert!(af_desk_db::is_non_user_started_by(&serde_json::json!({
        "kind": "user",
        "type": "automation"
    })));
    assert!(!af_desk_db::is_non_user_started_by(&serde_json::json!({
        "kind": "user"
    })));
    assert!(!af_desk_db::is_non_user_started_by(&serde_json::json!({
        "kind": null
    })));
    assert!(!af_desk_db::is_non_user_started_by(&serde_json::json!({
        "kind": null,
        "type": null
    })));
    assert!(!af_desk_db::is_non_user_started_by(&Value::Null));
}

#[test]
fn session_todos_write_with_recheck_aborts_atomically_on_permission_change() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-toctou");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET plan_mode = 1 WHERE id = 's-toctou'",
            [],
        )?;
        Ok(())
    })
    .expect("flip plan_mode before write tx");

    let err = db
        .apply_session_todo_change_with_recheck(
            &make_env(
                "s-toctou",
                "op-toctou-1",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::NativeTool,
                vec![entry(
                    "e1",
                    0,
                    "Should not commit",
                    TodoStepStatus::Pending,
                    TodoPlanSource::NativeTool,
                    None,
                )],
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
            |_tx, current| {
                if current.plan_mode {
                    return Err(DbError::Conflict {
                        code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
                        message: "plan_mode changed before todo write".to_string(),
                    });
                }
                Ok(())
            },
        )
        .expect_err("recheck must reject concurrent permission change");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
            ..
        }
    ));
    assert_eq!(table_count(&db, "session_todos", "s-toctou"), 0);
    assert_eq!(table_count(&db, "session_todo_plans", "s-toctou"), 0);
    assert!(todo_events(&db, "s-toctou").is_empty());
}

#[test]
fn session_todos_write_with_recheck_observes_external_tables_in_same_write_tx() {
    let setup = |sid: &str, with_project: bool| {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        seed_session(&db, sid);
        if with_project {
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO projects (id, kind, name, slug, path, autonomy, autonomy_mode, created_at, updated_at)
                     VALUES ('p-toctou', 'local', 'Toctou', 'toctou', '/tmp/toctou', 'auto', 'auto', '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                    [],
                )?;
                conn.execute(
                    "UPDATE sessions SET project_id = 'p-toctou' WHERE id = ?1",
                    [sid],
                )?;
                Ok(())
            })
            .expect("seed project");
        }
        db
    };

    let db_proj = setup("s-ext-proj", true);
    db_proj
        .with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET autonomy = 'read_only' WHERE id = 'p-toctou'",
                [],
            )?;
            Ok(())
        })
        .expect("downgrade project autonomy");
    let err_proj = db_proj
        .apply_session_todo_change_with_recheck(
            &make_env(
                "s-ext-proj",
                "op-project-autonomy",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::NativeTool,
                vec![entry(
                    "e1",
                    0,
                    "Should not commit",
                    TodoStepStatus::Pending,
                    TodoPlanSource::NativeTool,
                    None,
                )],
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
            |tx, current| {
                let autonomy: Option<String> = tx.query_row(
                    "SELECT autonomy FROM projects WHERE id = ?1",
                    [current.project_id.as_deref().unwrap_or("")],
                    |r| r.get(0),
                )?;
                if autonomy.as_deref() == Some("read_only") {
                    return Err(DbError::Conflict {
                        code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
                        message: "project autonomy changed".to_string(),
                    });
                }
                Ok(())
            },
        )
        .expect_err("project autonomy change must abort");
    assert!(matches!(
        err_proj,
        DbError::Conflict {
            code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
            ..
        }
    ));
    assert_eq!(table_count(&db_proj, "session_todos", "s-ext-proj"), 0);

    let db_auto = setup("s-ext-auto", false);
    db_auto
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO automations (id, name, enabled, source, trigger, action, target, guards, created_at, updated_at)
                 VALUES ('auto-ext', 'Auto', 1, 'manual', '{}', '{}', '{}', '{}', '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO automation_runs (id, automation_id, status, triggered_by, started_by, purpose, work_key, scope, session_id, started_at)
                 VALUES ('ar-ext', 'auto-ext', 'running', 'schedule', '{\"kind\":\"automation\"}', 'p', 'wk-ext', 'write', 's-ext-auto', '2026-12-26T00:01:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("attach automation_run");
    let err_auto = db_auto
        .apply_session_todo_change_with_recheck(
            &make_env(
                "s-ext-auto",
                "op-automation-run",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::NativeTool,
                vec![entry(
                    "e1",
                    0,
                    "Should not commit",
                    TodoStepStatus::Pending,
                    TodoPlanSource::NativeTool,
                    None,
                )],
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
            |tx, current| {
                let run_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM automation_runs WHERE session_id = ?1",
                    [current.id.as_str()],
                    |r| r.get(0),
                )?;
                if run_count > 0 {
                    return Err(DbError::Conflict {
                        code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
                        message: "automation run attached".to_string(),
                    });
                }
                Ok(())
            },
        )
        .expect_err("automation run attachment must abort");
    assert!(matches!(
        err_auto,
        DbError::Conflict {
            code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
            ..
        }
    ));
    assert_eq!(table_count(&db_auto, "session_todos", "s-ext-auto"), 0);

    let db_wt = setup("s-ext-wt", true);
    db_wt
        .with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO pm_swarm_notes
                     (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at, consumed_at,
                      created_at, updated_at)
                     VALUES ('note-ext', 'p-toctou', 'plan', '{}', 'plan-ext', 'sha-ext',
                             '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
                 INSERT INTO pm_swarm_slices
                     (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id,
                      plan_sha, authorized_estop_epoch, request_id, pinned_provider, pinned_model,
                      executor, completion_kind, parent_session_id, session_id, stopped_at, stop_reason,
                      created_at, updated_at)
                     VALUES ('slice-ext', 'p-toctou', 'single', 'approved', 'user', '[]', 'plan-ext',
                             'sha-ext', 999, 'plan-ext:a', 'claude', 'm', 'desk_session', 'human_approval',
                             's-ext-wt', 's-ext-wt', NULL, NULL, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');"
            )?;
            Ok(())
        })
        .expect("attach pm_swarm_slice");
    let err_wt = db_wt
        .apply_session_todo_change_with_recheck(
            &make_env(
                "s-ext-wt",
                "op-pm-swarm-slice",
                0,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::NativeTool,
                vec![entry(
                    "e1",
                    0,
                    "Should not commit",
                    TodoStepStatus::Pending,
                    TodoPlanSource::NativeTool,
                    None,
                )],
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
            |tx, current| {
                let slice_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM pm_swarm_slices WHERE session_id = ?1",
                    [current.id.as_str()],
                    |r| r.get(0),
                )?;
                if slice_count > 0 {
                    return Err(DbError::Conflict {
                        code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
                        message: "work task attached".to_string(),
                    });
                }
                Ok(())
            },
        )
        .expect_err("pm_swarm_slice attachment must abort");
    assert!(matches!(
        err_wt,
        DbError::Conflict {
            code: af_desk_db::session_todos::ERR_TODO_PERMISSION_CHANGED,
            ..
        }
    ));
    assert_eq!(table_count(&db_wt, "session_todos", "s-ext-wt"), 0);
}

#[test]
fn session_todos_single_tx_reads_history_limits_and_permission_cap_lookup() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    seed_session(&db, "s-read");
    seed_session(&db, "s-other-plan");
    seed_session(&db, "s-archived-read");
    seed_session(&db, "s-deleted-cap");

    assert_eq!(af_desk_db::SESSION_TODO_HISTORY_DEFAULT_LIMIT, 100);
    assert_eq!(af_desk_db::SESSION_TODO_HISTORY_MAX_LIMIT, 500);
    assert!(af_protocol::session_todos::is_valid_id("valid-id_1", 32));
    assert!(!af_protocol::session_todos::is_valid_id(" bad ", 32));

    let apply_step = |sid: &str, op: &str, base: u64, text: &str| {
        db.apply_session_todo_change(
            &make_env(
                sid,
                op,
                base,
                TodoPlanChangeSemantics::ReplaceComplete,
                TodoPlanSource::NativeTool,
                vec![entry(
                    "e1",
                    0,
                    text,
                    TodoStepStatus::Pending,
                    TodoPlanSource::NativeTool,
                    None,
                )],
            ),
            TodoTrackingMode::NativeStructuredPlanTool,
        )
        .expect("apply step")
    };
    apply_step("s-read", "op-r1", 0, "Step 1");
    apply_step("s-read", "op-r2", 1, "Step 2");
    apply_step("s-read", "op-r3", 2, "Step 3");
    apply_step("s-other-plan", "op-o1", 0, "Other session step");
    apply_step("s-archived-read", "op-a1", 0, "Archived session step");

    let checked = db
        .get_session_todos_checked("s-read")
        .expect("checked read")
        .expect("state present");
    assert_eq!(checked.snapshot.plan_revision, 3);

    let limited = db
        .list_session_todo_history_limited("s-read", Some("plan-s-read"), 2)
        .expect("limited history");
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].plan_revision, 1);
    assert_eq!(limited[1].plan_revision, 2);

    let isolated = db
        .list_session_todo_history_limited("s-read", Some("plan-s-other-plan"), 10)
        .expect("isolated plan history");
    assert!(isolated.is_empty());

    let clamped = db
        .list_session_todo_history_limited(
            "s-read",
            None,
            af_desk_db::SESSION_TODO_HISTORY_MAX_LIMIT + 50,
        )
        .expect("clamped history");
    assert_eq!(clamped.len(), 3);

    let err_read = db
        .read_session_todos_with_conn("s-read", |_conn, _session| {
            Err(DbError::Conflict {
                code: af_desk_db::ERR_TODO_READ_DISABLED,
                message: "read blocked".to_string(),
            })
        })
        .expect_err("auth failure must block read");
    assert!(matches!(
        err_read,
        DbError::Conflict {
            code: af_desk_db::ERR_TODO_READ_DISABLED,
            ..
        }
    ));

    let err_hist = db
        .read_session_todo_history_with_conn("s-read", None, 10, |_conn, _session| {
            Err(DbError::Conflict {
                code: af_desk_db::ERR_TODO_READ_DISABLED,
                message: "history blocked".to_string(),
            })
        })
        .expect_err("auth failure must block history read");
    assert!(matches!(
        err_hist,
        DbError::Conflict {
            code: af_desk_db::ERR_TODO_READ_DISABLED,
            ..
        }
    ));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET archived_at = '2026-12-27T00:00:00Z' WHERE id = 's-archived-read'",
            [],
        )?;
        conn.execute(
            "UPDATE sessions SET deleted_at = '2026-12-27T00:00:00Z' WHERE id = 's-deleted-cap'",
            [],
        )?;
        Ok(())
    })
    .expect("archive and soft-delete sessions");

    let archived_read_err = db
        .get_session_todos_checked("s-archived-read")
        .expect_err("archived session read must fail");
    assert!(matches!(
        archived_read_err,
        DbError::Conflict {
            code: ERR_TODO_SESSION_ARCHIVED,
            ..
        }
    ));
    let archived_hist_err = db
        .list_session_todo_history_limited("s-archived-read", None, 10)
        .expect_err("archived session history must fail");
    assert!(matches!(
        archived_hist_err,
        DbError::Conflict {
            code: ERR_TODO_SESSION_ARCHIVED,
            ..
        }
    ));

    db.with_conn(|conn| {
        let missing = af_desk_db::session_todos::get_session_on_conn(conn, "s-deleted-cap")
            .expect_err("soft-deleted session must be hidden from normal lookup");
        assert!(matches!(
            missing,
            DbError::NotFound {
                code: "session_not_found",
                ..
            }
        ));
        let found = af_desk_db::session_todos::get_session_for_permission_cap_on_conn(
            conn,
            "s-deleted-cap",
        )
        .expect("permission cap lookup must still see soft-deleted session");
        assert_eq!(found.id, "s-deleted-cap");
        Ok(())
    })
    .expect("permission cap lookup check");
}
