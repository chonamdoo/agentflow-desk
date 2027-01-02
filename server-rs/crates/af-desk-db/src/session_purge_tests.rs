use crate::migrate::{DbError, DeskDb};
use crate::session_purge::{hide_deleted_session_on_conn, purge_session_batch_on_conn};
use crate::test_support::migrations_dir;
use crate::write_sessions::TurnOrigin;
use crate::write_usage::{CodexCumulativeContext, RecordTurnUsageInput};
use serde_json::json;

#[test]
fn worktree_sweep_leaves_deleted_conversations_alone() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO sessions
                 (id, project_id, role, started_by, purpose, work_key, scope, provider,
                  autonomy, status, cwd, worktree_path, worktree_origin, archived_at,
                  created_at, updated_at)
             VALUES ('s-gone', 'p-1', 'worker', 'user', 'purpose', 'key', 'write',
                     'never-seen-provider', 'standard', 'archived', '/tmp/wt-gone',
                     '/tmp/wt-gone', 'desk_created', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )?;
        Ok(())
    })
    .expect("seed archived conversation");

    db.delete_session("s-gone", |_| None)
        .expect("delete conversation");

    assert!(
        !db.begin_worktree_retirement_sweep("9999-01-01T00:00:00Z")
            .expect("sweep")
    );
    assert!(
        db.list_pending_worktree_retirements(10)
            .expect("pending")
            .is_empty()
    );
}

#[test]
fn deleted_conversation_leaves_no_usage_limit_resume_behind() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO sessions
                 (id, project_id, role, started_by, purpose, work_key, scope, provider,
                  autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-gone', 'p-1', 'worker', 'user', 'purpose', 'key', 'write',
                     'never-seen-provider', 'standard', 'idle', '/tmp/s-gone',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO session_limit_resumes
                 (session_id, failed_turn_id, resume_at, estop_epoch, provider, model,
                  resolved_account_id, auth_generation, provenance)
             VALUES ('s-gone', 't-1', '2026-01-01T00:00:00Z', 0, 'never-seen-provider',
                     'model', 'account', 0, 'provenance');",
        )?;
        Ok(())
    })
    .expect("seed scheduled resume");
    let refused = db
        .delete_session("s-gone", |_| None)
        .expect_err("a scheduled resume holds the delete");
    assert!(matches!(
        refused,
        DbError::Conflict {
            code: "session_has_scheduled_resume",
            ..
        }
    ));
    assert!(
        db.next_limit_resume_except(&[])
            .expect("scheduled")
            .is_some()
    );

    db.with_conn(|conn| hide_deleted_session_on_conn(conn, "s-gone", 1_767_225_600_000))
        .expect("hide a restored conversation again");

    assert_eq!(db.next_limit_resume_except(&[]).expect("next resume"), None);
    db.set_estop(true).expect("emergency stop");
}

#[test]
fn deleted_conversation_leaves_no_usage_limit_notification_behind() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO sessions
                 (id, project_id, role, started_by, purpose, work_key, scope, provider,
                  autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-notify-gone', 'p-1', 'worker', 'user', 'purpose', 'key', 'write',
                     'never-seen-provider', 'standard', 'idle', '/tmp/s-notify-gone',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO session_limit_notifications
                 (session_id, failed_turn_id, notify_at, estop_epoch, provider, model,
                  resolved_account_id, auth_generation, provenance, revision, single_notify_grant)
             VALUES ('s-notify-gone', 't-1', '2026-01-01T00:00:00Z', 0, 'never-seen-provider',
                     'model', 'account', 0, 'owner:1', 'rev-1', 1);
             INSERT INTO desk_flags (key, value, updated_at)
             VALUES ('limit_resume_started:s-notify-gone', 't-0', 1);",
        )?;
        Ok(())
    })
    .expect("seed scheduled notification");
    let refused = db
        .delete_session("s-notify-gone", |_| None)
        .expect_err("a scheduled notification holds the delete");
    assert!(matches!(
        refused,
        DbError::Conflict {
            code: "session_has_scheduled_resume",
            ..
        }
    ));
    assert!(
        db.next_limit_notification_except(&[])
            .expect("scheduled")
            .is_some()
    );

    db.with_conn(|conn| hide_deleted_session_on_conn(conn, "s-notify-gone", 1_767_225_600_000))
        .expect("hide a restored conversation again");

    assert_eq!(
        db.next_limit_notification_except(&[])
            .expect("next notification"),
        None
    );
    let flag_left: bool = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = 'limit_resume_started:s-notify-gone')",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("flag check");
    assert!(!flag_left);
    db.set_estop(true).expect("emergency stop");
}

#[test]
fn deleted_work_conversation_leaves_nothing_in_the_task_view() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO sessions
                 (id, project_id, role, parent_session_id, started_by, purpose, work_key,
                  scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES
                 ('s-pm', 'p-1', 'pm', NULL, 'user', 'purpose', 'key-pm', 'write',
                  'never-seen-provider', 'standard', 'idle', '/tmp/s-pm',
                  '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                 ('s-task', 'p-1', 'worker', 's-pm', 'user', 'work_task', 'key-task', 'write',
                  'never-seen-provider', 'standard', 'idle', '/tmp/s-task',
                  '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO threads (session_id, id, created_at)
                 VALUES ('s-task', 'main', '2026-01-01T00:00:00Z');
             INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-task', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z');
             INSERT INTO items
                 (session_id, id, thread_id, turn_id, position, kind, status, data, created_at,
                  updated_at)
             VALUES
                 ('s-task', 'ask', 'main', 'turn-1', 0, 'user_message', 'completed',
                  '{\"input\":{\"origin\":\"owner\",\"text\":\"SAID\"}}',
                  '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                 ('s-task', 'reply', 'main', 'turn-1', 1, 'assistant_message', 'completed',
                  '{\"text\":\"REPLIED\"}',
                  '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO pm_swarm_notes
                 (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at,
                  created_at, updated_at)
             VALUES ('note-1', 'p-1', 'plan', '{}', 'plan-1', 'sha', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO pm_swarm_slices
                 (slice_id, project_id, mode, state, provenance, declared_owned_paths_json,
                  plan_id, plan_sha, authorized_estop_epoch, request_id, pinned_provider,
                  pinned_model, executor, completion_kind, parent_session_id, session_id,
                  outbox_json, created_at, updated_at)
             VALUES ('task-1', 'p-1', 'single', 'withdrawn', 'user', '[]', 'plan-1', 'sha', 0,
                     'plan-1:a', 'claude', 'm', 'desk_session', 'human_approval', 's-pm',
                     's-task', '[{\"key\":\"k-1\",\"text\":\"WAITING\"}]', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z');",
        )?;
        Ok(())
    })
    .expect("seed finished work task");
    let before = db.pm_work_session_notes("s-task").expect("notes before");
    assert_eq!(before.last_text.as_deref(), Some("REPLIED"));
    let shown = db.list_pm_work_tasks("s-pm").expect("tasks before");
    assert!(shown[0].turn.is_some() && shown[0].owner_message.is_some());
    assert_eq!(shown[0].outbox.len(), 1);

    db.delete_session("s-task", |_| None)
        .expect("delete work conversation");

    let late = json!({ "text": "late" });
    let writes = [
        db.enqueue_session_message_with_sender("s-task", &late, None, &[], None, None)
            .map(drop),
        db.update_session("s-task", &json!({ "title": "late" }))
            .map(drop),
        db.append_session_turn_message("s-task", "interrupt", &late, TurnOrigin::Owner)
            .map(drop),
    ];
    for write in writes {
        assert!(
            matches!(
                write,
                Err(DbError::NotFound {
                    code: "session_not_found",
                    ..
                })
            ),
            "{write:?}"
        );
    }
    assert!(
        db.session_owner_messages("s-task")
            .expect("owner messages")
            .is_empty()
    );
    assert_eq!(
        db.pm_work_session_notes("s-task").expect("notes after"),
        Default::default()
    );
    let shown = db.list_pm_work_tasks("s-pm").expect("tasks after");
    assert!(shown[0].turn.is_none() && shown[0].owner_message.is_none());
    let waiting: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM pm_swarm_slices \
                 WHERE outbox_json IS NOT NULL OR request_json IS NOT NULL",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count waiting messages");
    assert_eq!(waiting, 0);
    assert_eq!(db.list_pm_work_parents().expect("parents"), ["s-pm"]);

    db.delete_session("s-pm", |_| None)
        .expect("delete the PM conversation");

    assert!(db.list_pm_work_parents().expect("parents").is_empty());
}

#[test]
fn accepted_delete_leaves_the_search_index_to_bounded_background_batches() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO sessions
                 (id, role, started_by, purpose, work_key, scope, provider, autonomy, status,
                  cwd, created_at, updated_at)
             VALUES ('s-long', 'worker', 'user', 'purpose', 'key', 'write',
                     'never-seen-provider', 'standard', 'idle', '/tmp',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO threads (session_id, id, created_at)
             VALUES ('s-long', 'main', '2026-01-01T00:00:00Z');
             INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES ('s-long', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z');
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 120)
             INSERT INTO items
                 (session_id, id, thread_id, turn_id, position, kind, status, data,
                  created_at, updated_at)
             SELECT 's-long', 'item-' || i, 'main', 'turn-1', i, 'message', 'completed',
                    '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n;
             INSERT INTO item_search (session_id, item_id, text)
             SELECT session_id, id, 'BODY' FROM items WHERE session_id = 's-long';",
        )?;
        Ok(())
    })
    .expect("seed long conversation");
    db.delete_session("s-long", |_| None)
        .expect("delete conversation");

    let remaining = |table: &str| -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE session_id = 's-long'"),
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count rows")
    };
    assert_eq!(remaining("item_search"), 120);
    let mut left = remaining("item_search") + remaining("items");
    for _ in 0..20 {
        let (_, finished) = db
            .try_run_session_purge_batch("s-long", 50)
            .expect("purge batch")
            .expect("database free");
        let now = remaining("item_search") + remaining("items");
        assert!(left - now <= 50, "{left} -> {now}");
        left = now;
        if finished {
            break;
        }
    }
    assert_eq!(left, 0);
    assert!(db.pending_session_purges().expect("pending").is_empty());
}

#[test]
fn deleted_conversation_leaves_none_of_its_flags_behind() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO completion_check_chains
                 (id, project_id, session_id, origin_turn_id, state, commands_hash,
                  estop_epoch, origin_elevation_grant, origin_autonomy, created_at,
                  updated_at)
             VALUES
                 ('chain-gone', 'p-1', 's-gone', 't-1', 'check_pending', 'hash', 0, 'owner',
                  'full', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                 ('chain-kept', 'p-1', 's-gone2', 't-1', 'check_pending', 'hash', 0, 'owner',
                  'full', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )?;
        Ok(())
    })
    .expect("seed completion checks");
    let gone = [
        "session_resume_account:s-gone",
        "session_resume_anchor:s-gone",
        "session_account_reseed:s-gone",
        "session_compact_counts:s-gone",
        "session_material_started:s-gone",
        "last_turn_prov:s-gone",
        "work_items_compact_pending:s-gone",
        "agy_session_identity:s-gone",
        "pm_pending_wake_keys:s-gone",
        "session_login:s-gone:never-seen-provider",
        "home_bound_turn:s-gone:turn-1",
        "queued_turn_prov:s-gone:turn-1",
        "turn_sender:s-gone:turn-1",
        "bot_turn_login:s-gone:turn-1",
        "completion_check_meta:chain-gone",
    ];
    let until_purge = ["codex_cum:s-gone:thread-1"];
    let kept = [
        "estop",
        "session_worktree_identity:s-gone",
        "session_resume_account:s-gone2",
        "agy_session_identity:s-gone2",
        "pm_pending_wake_keys:s-gone2",
        "session_login:s-gone2:never-seen-provider",
        "session_login:s-gone:kept:never-seen-provider",
        "turn_sender:s-gone:kept:turn-1",
        "completion_check_meta:chain-kept",
    ];
    let write = |keys: &[&str]| {
        db.with_conn(|conn| {
            for key in keys {
                conn.execute(
                    "INSERT OR REPLACE INTO desk_flags (key, value, updated_at)
                     VALUES (?1, '1', 1)",
                    [key],
                )?;
            }
            Ok(())
        })
        .expect("write flags");
    };
    let present = |key: &str| {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1)",
                [key],
                |row| row.get::<_, bool>(0),
            )?)
        })
        .expect("read flag")
    };
    let seed_claims = || {
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT OR IGNORE INTO pm_board_wake_claims VALUES
        ('s-gone','t','p','a','board:a:blocked:r'),
        ('s-gone2','t','p','b','board:b:blocked:r')",
            )?;
            Ok(())
        })
        .expect("seed claims")
    };
    let check_claims = || {
        let remaining: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT group_concat(session_id) FROM pm_board_wake_claims",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("remaining claims");
        assert_eq!(remaining, "s-gone2");
    };
    seed_claims();
    write(&gone);
    write(&until_purge);
    write(&kept);

    db.with_conn(|conn| hide_deleted_session_on_conn(conn, "s-gone", 1_767_225_600_000))
        .expect("delete conversation");

    check_claims();
    for key in gone {
        assert!(!present(key), "{key} outlived the delete");
    }
    for key in until_purge.into_iter().chain(kept) {
        assert!(present(key), "{key} did not survive the delete");
    }

    seed_claims();
    write(&gone);
    db.with_conn(|conn| purge_session_batch_on_conn(conn, "s-gone", 10, 1))
        .expect("finish the background purge");

    check_claims();
    for key in gone.into_iter().chain(until_purge) {
        assert!(!present(key), "{key} outlived the purge");
    }
    for key in kept {
        assert!(present(key), "{key} was taken by the purge");
    }
}

#[test]
fn turn_stopped_before_the_delete_is_not_counted_twice() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    let record = |turn_id: &str, input_tokens, output_tokens, ts: &str, is_resumed| {
        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-gone".to_string(),
                turn_id: turn_id.to_string(),
                thread_id: "main".to_string(),
                provider: "never-seen-provider".to_string(),
                model: "model".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                input_tokens,
                output_tokens,
                ts: Some(ts.to_string()),
                ..Default::default()
            }),
            Some(CodexCumulativeContext {
                codex_thread_id: "thread-1".to_string(),
                is_resumed,
                is_cumulative: true,
            }),
            Vec::new(),
        )
        .expect("record usage");
    };
    record("t-1", 100, 20, "2026-01-01T00:00:00Z", false);
    record("t-2", 160, 45, "2026-01-01T00:01:00Z", true);

    db.with_conn(|conn| hide_deleted_session_on_conn(conn, "s-gone", 1_767_225_600_000))
        .expect("delete conversation");
    record("t-3", 200, 60, "2026-01-01T00:02:00Z", true);

    let totals = db.usage_session("s-gone").expect("usage").totals;
    assert_eq!((totals.input_tokens, totals.output_tokens), (200, 60));
}

#[test]
fn purging_session_deletes_owned_item_tool_output_blobs_and_preserves_shared_or_other_owners() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    let (gone_blob_id, shared_blob_id, keep_blob_id) = db
        .with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy, status,
                      cwd, created_at, updated_at)
                 VALUES
                     ('s-blob-gone', 'worker', 'user', 'purpose', 'key-1', 'write',
                      'never-seen-provider', 'standard', 'idle', '/tmp',
                      '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('s-blob-keep', 'worker', 'user', 'purpose', 'key-2', 'write',
                      'never-seen-provider', 'standard', 'idle', '/tmp',
                      '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO threads (session_id, id, created_at)
                 VALUES
                     ('s-blob-gone', 'main', '2026-01-01T00:00:00Z'),
                     ('s-blob-keep', 'main', '2026-01-01T00:00:00Z');
                 INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES
                     ('s-blob-gone', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z'),
                     ('s-blob-keep', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z');
                 INSERT INTO items
                     (session_id, id, thread_id, turn_id, position, kind, status, data,
                      created_at, updated_at)
                 VALUES
                     ('s-blob-gone', 'item-only', 'main', 'turn-1', 1, 'tool_call', 'completed',
                      '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('s-blob-gone', 'item-shared', 'main', 'turn-1', 2, 'tool_call', 'completed',
                      '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('s-blob-keep', 'item-shared', 'main', 'turn-1', 1, 'tool_call', 'completed',
                      '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('s-blob-keep', 'item-keep', 'main', 'turn-1', 2, 'tool_call', 'completed',
                      '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )?;
            let gone = crate::history_paging::store_tool_output_blob_on_conn(
                conn,
                "item",
                "item-only",
                "only output",
            )?;
            let shared = crate::history_paging::store_tool_output_blob_on_conn(
                conn,
                "item",
                "item-shared",
                "shared output",
            )?;
            let keep = crate::history_paging::store_tool_output_blob_on_conn(
                conn,
                "item",
                "item-keep",
                "keep output",
            )?;
            Ok((gone.blob_id, shared.blob_id, keep.blob_id))
        })
        .expect("seed item blobs");

    db.delete_session("s-blob-gone", |_| None)
        .expect("delete session");
    let (_, finished) = db
        .try_run_session_purge_batch("s-blob-gone", 50)
        .expect("purge batch")
        .expect("database free");
    assert!(finished);

    assert!(db.get_tool_output_blob(&gone_blob_id).is_err());
    assert!(db.get_tool_output_blob(&shared_blob_id).is_ok());
    assert!(db.get_tool_output_blob(&keep_blob_id).is_ok());
}

#[test]
fn agy_session_identity_rejects_missing_or_unknown_source_and_clears_with_resume_token() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO sessions
                 (id, project_id, role, started_by, purpose, work_key, scope, provider,
                  autonomy, status, cwd, resume_token, created_at, updated_at)
             VALUES ('s-agy-id', 'p-1', 'agent', 'user', 'purpose', 'key', 'write',
                     'agy', 'standard', 'idle', '/tmp/p-agy-id', 'conv-1',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )?;
        Ok(())
    })
    .expect("seed session");

    db.set_agy_session_identity("s-agy-id", "conv-1", "acct-alpha", Some("org-one"), "none")
        .expect("none source ignored");
    assert_eq!(
        db.get_agy_session_identity("s-agy-id", "conv-1")
            .expect("read none"),
        None
    );

    db.set_agy_session_identity(
        "s-agy-id",
        "conv-1",
        "acct-alpha",
        Some("org-one"),
        "unknown",
    )
    .expect("unknown source ignored");
    assert_eq!(
        db.get_agy_session_identity("s-agy-id", "conv-1")
            .expect("read unknown"),
        None
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
            [
                "agy_session_identity:s-agy-id",
                r#"{"resumeToken":"conv-1","subject":"acct-alpha","organization":"org-one"}"#,
                "2026-01-01T00:00:00Z",
            ],
        )?;
        Ok(())
    })
    .expect("seed missing source");
    assert_eq!(
        db.get_agy_session_identity("s-agy-id", "conv-1")
            .expect("read missing source"),
        None
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
            [
                "agy_session_identity:s-agy-id",
                r#"{"resumeToken":"conv-1","subject":"acct-alpha","source":"forged"}"#,
                "2026-01-01T00:00:00Z",
            ],
        )?;
        Ok(())
    })
    .expect("seed invalid source");
    assert_eq!(
        db.get_agy_session_identity("s-agy-id", "conv-1")
            .expect("read invalid source"),
        None
    );

    db.set_agy_session_identity(
        "s-agy-id",
        "conv-1",
        "acct-alpha",
        Some("org-one"),
        "acp_session",
    )
    .expect("store valid identity");
    assert_eq!(
        db.get_agy_session_identity("s-agy-id", "conv-1")
            .expect("read valid identity"),
        Some((
            "acct-alpha".to_string(),
            Some("org-one".to_string()),
            "acp_session".to_string(),
        ))
    );

    db.clear_session_resume_token("s-agy-id")
        .expect("clear resume token");
    assert_eq!(
        db.get_agy_session_identity("s-agy-id", "conv-1")
            .expect("read cleared identity"),
        None
    );
    let remaining: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = 'agy_session_identity:s-agy-id'",
                [],
                |row| row.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count flag");
    assert_eq!(remaining, 0);
}
