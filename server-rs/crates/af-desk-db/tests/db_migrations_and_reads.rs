#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use rusqlite::params;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("af-desk-db-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn legacy_project_events_replay_the_snapshot_slug_without_rewriting_history() {
    let dir = unique_temp_dir("project-replay");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).unwrap();
    let legacy = "very-long-name".repeat(4);
    let payload = serde_json::json!({ "project": { "id": "p1", "slug": legacy } }).to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p1', 'local', 'Alpha', ?1, '/tmp/alpha', '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
            [&legacy],
        )?;
        for kind in ["project.created", "project.updated", "session.updated"] {
            conn.execute(
                "INSERT INTO events (type, payload, ts) VALUES (?1, ?2, '2026-11-28T00:00:00Z')",
                params![kind, payload],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let snapshot = serde_json::to_value(db.get_project("p1").unwrap()).unwrap();
    let events = db.list_events_after(0, 3).unwrap();
    let update = db
        .list_events_in_range(events[0].seq, events[1].seq, 3)
        .unwrap();
    assert_eq!(update.len(), 1);
    assert_eq!(events[0].payload["project"]["slug"], snapshot["slug"]);
    assert_eq!(update[0].payload["project"]["slug"], snapshot["slug"]);
    assert_ne!(snapshot["slug"], legacy);
    assert_eq!(events[2].payload["project"]["slug"], legacy);
    db.with_conn(|conn| {
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM events WHERE payload = ?1",
            [&payload],
            |row| row.get(0),
        )?;
        assert_eq!(count, 3);
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn applies_all_drizzle_migrations_idempotently_and_reads_core_tables() {
    let mig_dir = migrations_dir();
    assert!(
        mig_dir.is_dir(),
        "missing drizzle dir: {}",
        mig_dir.display()
    );

    let dir = unique_temp_dir("migrations");
    let db_path = dir.join("agentflow.db");

    {
        let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("initial migrate");
        db.with_conn(|conn| {
            let count: i64 =
                conn.query_row("SELECT COUNT(*) FROM __drizzle_migrations", [], |r| {
                    r.get(0)
                })?;
            assert!(count >= 50, "expected >= 50 migrations, got {count}");
            Ok(())
        })
        .expect("check migration count");
        db.close().expect("close initial db");
    }

    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("re-open idempotently");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'project.created', '{}', '2026-11-28T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p1', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s1', 'p1', 'agent', '{\"kind\":\"human\"}', 'Build', 'wk1', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', '/tmp/alpha', '2026-11-28T00:01:00Z', '2026-11-28T00:01:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-11-28T00:01:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 'tu1', 'th1', 'completed', '2026-11-28T00:01:01Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES ('s1', 'it1', 'th1', 'tu1', 0, 'tool_call', 'completed', '{\"id\":\"it1\",\"kind\":\"tool_call\",\"toolKind\":\"bash\",\"output\":{\"text\":\"hello needle\",\"truncated\":false}}', '2026-11-28T00:01:02Z', '2026-11-28T00:01:02Z')",
            [],
        )?;
        af_desk_db::write_sessions::sync_item_search_by_id_on_conn(conn, "s1", "it1")?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, title, project_id, session_id, created_at, updated_at)
             VALUES ('in1', 'question', 'open', 'Need confirm', 'p1', 's1', '2026-11-28T00:01:03Z', '2026-11-28T00:01:03Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
             VALUES ('art1', 'image', 'shot.png', 'image/png', 'artifacts/s1/art1.png', 4, 'p1', 's1', '2026-11-28T00:01:04Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, model, role, source, input_tokens, output_tokens, reported_cost_usd, ts, updated_at)
             VALUES ('s1', 'tu1', 'th1', 'p1', 'claude', 'claude-sonnet-5-5', 'agent', 'turn', 100, 50, 0.25, '2026-11-28T00:01:05Z', '2026-11-28T00:01:05Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO runners (id, backend, is_home, state, created_at) VALUES ('r1', 'local', 1, 'connected', '2026-11-28T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO provider_accounts (
                id, provider_kind, label, auth_mode, profile_isolation,
                enabled, priority, created_at, updated_at, auth_generation
            ) VALUES ('acc1', 'claude', 'Account 1', 'subscription_cli', 'host_default', 1, 0, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z', 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO rate_limit_windows (
                account_id, provider, auth_generation, window_id, status,
                used_percent, observed_at, observation_source
            ) VALUES ('acc1', 'claude', 1, '5h', 'ok', 12.5, '2026-11-28T00:01:06Z', 'rate_limit_header')",
            [],
        )?;
        conn.execute(
            "INSERT INTO automations (id, name, enabled, source, trigger, action, target, guards, created_at, updated_at)
             VALUES ('au1', 'Nightly', 1, 'user', '{}', '{}', '{}', '{}', '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed sample rows");

    assert_eq!(db.head_seq().expect("head_seq"), 1);
    assert_eq!(db.list_projects(false).expect("projects").len(), 1);
    assert_eq!(db.get_project("p1").expect("project").slug, "alpha");
    assert_eq!(db.snapshot_sessions().expect("snapshot_sessions").len(), 1);

    let snap = db
        .session_snapshot(
            "s1",
            Some(af_desk_db::read::SnapshotQuery {
                turns: 1,
                before: None,
                item: None,
                count_earlier: true,
            }),
        )
        .expect("session_snapshot");
    assert_eq!(snap.threads.len(), 1);
    assert_eq!(snap.turns.len(), 1);
    assert_eq!(snap.items.len(), 1);

    let activity = db.activity_summary().expect("activity");
    assert_eq!(activity.running, 1);
    assert_eq!(activity.inbox, 1);

    assert_eq!(db.inbox_counts().expect("inbox_counts").open, 1);
    assert_eq!(
        db.list_inbox(Some("open"), Some("p1"), 50)
            .expect("inbox")
            .len(),
        1
    );
    assert_eq!(db.list_automations().expect("automations").len(), 1);
    assert_eq!(
        db.list_artifacts(Some("s1"), None)
            .expect("artifacts")
            .len(),
        1
    );
    assert_eq!(db.list_runners().expect("runners").len(), 1);

    let search = db
        .search_transcripts(
            "needle",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p1"),
                ..Default::default()
            },
            20,
            None,
        )
        .expect("search");
    assert_eq!(search.hits.len(), 1);
    assert_eq!(search.hits[0].item_id, "it1");

    let usage = db
        .usage_report("2026-11-28", "2026-11-28", Some("p1"))
        .expect("usage_report");
    assert_eq!(usage.totals.input_tokens, 100);
    assert_eq!(usage.totals.output_tokens, 50);
    assert_eq!(usage.totals.turns, 1);
    assert!(
        db.usage_csv("2026-11-28", "2026-11-28", None)
            .expect("csv")
            .contains("claude-sonnet-5-5")
    );
    assert_eq!(db.usage_limits().expect("limits").windows.len(), 1);

    let mem = DeskDb::open_in_memory(Some(&mig_dir)).expect("in-memory migrate");
    assert_eq!(mem.head_seq().expect("empty seq"), 0);
    mem.with_conn(|conn| {
        let shim_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'shim_firings'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(
            shim_count, 0,
            "shim_firings must be dropped by forward migration"
        );
        let fk_errors: i64 = conn
            .prepare("PRAGMA foreign_key_check")?
            .query_map([], |_| Ok(()))?
            .count() as i64;
        assert_eq!(fk_errors, 0, "PRAGMA foreign_key_check must be empty");
        Ok(())
    })
    .expect("verify shim_firings dropped");
    let _ = params![1];

    db.close().expect("close");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rate_limit_window_auth_scope_migration_preserves_legacy_rows_and_epochs() {
    let all_mig_dir = migrations_dir();
    let temp = unique_temp_dir("rate-limit-upgrade");
    let pre_mig_dir = temp.join("pre_migrations");
    fs::create_dir_all(&pre_mig_dir).expect("create pre_migrations");

    let target_mig = "20261222020000_rate_limit_window_auth_scope";
    for entry in fs::read_dir(&all_mig_dir).expect("read migrations dir") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target_mig {
            continue;
        }
        let dst = pre_mig_dir.join(&name);
        fs::create_dir_all(&dst).expect("dst dir");
        fs::copy(
            entry.path().join("migration.sql"),
            dst.join("migration.sql"),
        )
        .expect("copy migration.sql");
    }

    let db_path = temp.join("agentflow.db");
    let backup_path = temp.join("agentflow.backup.db");
    {
        let pre_db = DeskDb::open(&db_path, Some(&pre_mig_dir)).expect("open pre-migration db");
        pre_db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO provider_accounts (
                        id, provider_kind, label, auth_mode, profile_isolation,
                        enabled, priority, created_at, updated_at, auth_generation
                    ) VALUES ('acc-mig', 'codex', 'Legacy Codex', 'subscription_cli', 'host_default', 1, 0, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z', 2)",
                    [],
                )?;
                conn.execute(
                    "INSERT INTO usage_ledger (
                        session_id, turn_id, thread_id, provider, account_id, model, role, source,
                        input_tokens, output_tokens, ts, updated_at
                    ) VALUES ('s-mig', 't-mig', 'th-mig', 'codex', 'acc-mig', 'gpt-5.4', 'agent', 'user', 42, 18, '2026-12-20T00:01:00Z', '2026-12-20T00:01:00Z')",
                    [],
                )?;
                conn.execute(
                    "INSERT INTO rate_limit_windows (
                        account_id, provider, window_id, status, used_percent, used_percent_at,
                        resets_at, observed_at, session_id
                    ) VALUES ('acc-mig', 'codex', 'weekly', 'warning', 55.0, '2026-12-20T00:02:00Z', '2026-12-27T00:00:00Z', '2026-12-20T00:02:00Z', 's-mig')",
                    [],
                )?;
                Ok(())
            })
            .expect("seed legacy rows");
        let pre_target_count: i64 = pre_db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM __drizzle_migrations WHERE name = ?1",
                    [target_mig],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("pre target count");
        assert_eq!(pre_target_count, 0);
        pre_db
            .with_conn(|conn| {
                conn.execute(
                    "VACUUM INTO ?1",
                    [backup_path.to_str().expect("backup path")],
                )
                .map(|_| ())
                .map_err(Into::into)
            })
            .expect("backup db");
        pre_db.close().expect("close pre db");
    }

    {
        let upgraded = DeskDb::open(&db_path, Some(&all_mig_dir)).expect("upgrade db");
        assert!(upgraded.usage_limits().expect("limits").windows.is_empty());
        upgraded
            .with_conn(|conn| {
                let fk_errors: i64 = conn
                    .prepare("PRAGMA foreign_key_check")?
                    .query_map([], |_| Ok(()))?
                    .count() as i64;
                assert_eq!(fk_errors, 0);

                let hist: (String, String, Option<i64>, String, Option<f64>, String, String) = conn
                    .query_row(
                        "SELECT account_id, provider, auth_generation, window_id, used_percent, observation_source, retired_reason
                         FROM rate_limit_window_history",
                        [],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                            ))
                        },
                    )?;
                assert_eq!(
                    hist,
                    (
                        "acc-mig".to_string(),
                        "codex".to_string(),
                        None,
                        "weekly".to_string(),
                        Some(55.0),
                        "legacy_unverified".to_string(),
                        "migration".to_string(),
                    )
                );

                let ledger_count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM usage_ledger WHERE account_id = 'acc-mig'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(ledger_count, 1);

                let epoch: i64 = conn.query_row(
                    "SELECT last_generation FROM provider_account_auth_epochs WHERE account_id = 'acc-mig'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(epoch, 2);
                Ok(())
            })
            .expect("verify upgraded state");
        let post_target_count: i64 = upgraded
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM __drizzle_migrations WHERE name = ?1",
                    [target_mig],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("post target count");
        assert_eq!(post_target_count, 1);
        upgraded.close().expect("close upgraded");
    }

    {
        let reopened = DeskDb::open(&db_path, Some(&all_mig_dir)).expect("reopen upgraded db");
        let reopened_target_count: i64 = reopened
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM __drizzle_migrations WHERE name = ?1",
                    [target_mig],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("reopened target count");
        assert_eq!(reopened_target_count, 1);
        reopened.close().expect("close reopened");
    }

    {
        let restored = DeskDb::open(&backup_path, Some(&pre_mig_dir)).expect("open backup");
        let restored_row: (String, Option<f64>) = restored
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT window_id, used_percent FROM rate_limit_windows WHERE account_id = 'acc-mig'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(Into::into)
            })
            .expect("read restored legacy window");
        assert_eq!(restored_row, ("weekly".to_string(), Some(55.0)));
        restored.close().expect("close backup");
    }

    let _ = fs::remove_dir_all(&temp);
}

#[test]
fn drop_redundant_indexes_migration_removes_duplicates_and_keeps_covering_indexes() {
    let all_mig_dir = migrations_dir();
    let temp = unique_temp_dir("drop-redundant-indexes");
    let pre_mig_dir = temp.join("pre_migrations");
    fs::create_dir_all(&pre_mig_dir).expect("create pre_migrations");

    let target_mig = "20261223070000_drop_redundant_indexes";
    for entry in fs::read_dir(&all_mig_dir).expect("read migrations dir") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target_mig {
            continue;
        }
        let dst = pre_mig_dir.join(&name);
        fs::create_dir_all(&dst).expect("dst dir");
        fs::copy(
            entry.path().join("migration.sql"),
            dst.join("migration.sql"),
        )
        .expect("copy migration.sql");
    }

    let dropped = [
        "bot_external_effects_run_idx",
        "idx_qa_artifacts_attempt",
        "session_pr_feedback_pr_idx",
        "sessions_project",
        "personal_action_approval_idx",
    ];
    let kept = [
        "sessions_work_key",
        "idx_bot_chat_messages_open_phase",
        "qa_requests_oncall_plan_uniq",
        "workflow_handoffs_binding",
        "idx_subagent_stop_requests_item",
    ];

    let db_path = temp.join("agentflow.db");
    {
        let pre_db = DeskDb::open(&db_path, Some(&pre_mig_dir)).expect("open pre-migration db");
        pre_db
            .with_conn(|conn| {
                conn.execute_batch(
                    "CREATE TABLE IF NOT EXISTS personal_action_approvals (
                        action_id TEXT PRIMARY KEY NOT NULL,
                        approval_id TEXT UNIQUE
                    );
                    CREATE INDEX IF NOT EXISTS personal_action_approval_idx
                        ON personal_action_approvals(approval_id);",
                )?;
                for name in dropped {
                    let count: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                        [name],
                        |r| r.get(0),
                    )?;
                    assert_eq!(count, 1, "expected pre-migration index {name}");
                }
                Ok(())
            })
            .expect("verify pre-migration indexes");
        pre_db.close().expect("close pre db");
    }

    let upgraded = DeskDb::open(&db_path, Some(&all_mig_dir)).expect("upgrade db");
    upgraded
        .with_conn(|conn| {
            for name in dropped {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    [name],
                    |r| r.get(0),
                )?;
                assert_eq!(count, 0, "expected redundant index {name} to be dropped");
            }
            for name in kept {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    [name],
                    |r| r.get(0),
                )?;
                assert_eq!(count, 1, "expected preserved index {name} to remain");
            }
            let fk_errors: i64 = conn
                .prepare("PRAGMA foreign_key_check")?
                .query_map([], |_| Ok(()))?
                .count() as i64;
            assert_eq!(fk_errors, 0);

            let plans = [
                (
                    "SELECT * FROM bot_external_effects WHERE run_id = 'r1'",
                    "sqlite_autoindex_bot_external_effects_2",
                ),
                (
                    "SELECT artifact_id FROM qa_artifacts WHERE request_id = 'q1' AND platform = 'android' AND attempt = 1",
                    "sqlite_autoindex_qa_artifacts_1",
                ),
                (
                    "SELECT inbox_item_id FROM session_pr_feedback_deliveries WHERE session_id = 's1' AND repository = 'o/r' AND pr_number = 1",
                    "sqlite_autoindex_session_pr_feedback_deliveries_1",
                ),
                (
                    "SELECT COUNT(*) FROM sessions WHERE project_id = 'p1'",
                    "sessions_work_key",
                ),
                (
                    "SELECT COUNT(*) FROM bot_chat_messages WHERE phase NOT IN ('done', 'failed')",
                    "idx_bot_chat_messages_open_phase",
                ),
                (
                    "SELECT state FROM subagent_stop_requests WHERE session_id = 's1' AND item_id = 'i1' ORDER BY rowid DESC LIMIT 1",
                    "idx_subagent_stop_requests_item",
                ),
            ];
            for (sql, expected_index) in plans {
                let details: Vec<String> = conn
                    .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                    .query_map([], |r| r.get(3))?
                    .collect::<Result<Vec<_>, _>>()?;
                let joined = details.join(" | ");
                assert!(
                    joined.contains(expected_index),
                    "expected {expected_index} for `{sql}`, got `{joined}`"
                );
                assert!(
                    !joined.contains("USE TEMP B-TREE FOR ORDER BY"),
                    "unexpected temp b-tree sort for `{sql}`: `{joined}`"
                );
            }
            Ok(())
        })
        .expect("verify upgraded indexes and query plans");
    upgraded.close().expect("close upgraded db");

    let _ = fs::remove_dir_all(&temp);
}

#[test]
fn assistant_and_room_message_events_omit_body_at_rest_and_hydrate_identically() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let answer_text = "assistant-answer-unique-body-71b";
    let room_text = "room-message-unique-body-71c";
    let file_evidence = serde_json::json!({
        "files": [{ "path": "src/lib.rs", "action": "edit", "state": "applied" }],
        "truncated": false
    });

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p-hyd', 'local', 'Hydrate', 'hydrate', '/tmp/hydrate', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-hyd', 'p-hyd', 'agent', '{\"kind\":\"user\"}', 'Hydrate', 'wk-hyd', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', '/tmp/hydrate', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('s-hyd', 'th-hyd', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s-hyd', 'tu-hyd', 'th-hyd', 'running', '2026-12-01T00:00:01Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s-hyd', 'tu-int', 'th-hyd', 'interrupted', '2026-12-01T00:00:01Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed session");

    let completed = db
        .complete_session_turn(
            "s-hyd",
            "th-hyd",
            "tu-hyd",
            answer_text,
            None,
            Some(file_evidence.clone()),
        )
        .expect("complete turn");
    let item_id = completed["itemId"]
        .as_str()
        .expect("assistant itemId")
        .to_string();

    db.record_interrupted_turn_files("s-hyd", "th-hyd", "tu-int", file_evidence.clone())
        .expect("record interrupted files");

    af_desk_db::test_support::seed_room_bots(&db, &["bot-hyd"]);
    db.create_or_upsert_p4_room(&serde_json::json!({
        "roomId": "room-hyd",
        "name": "Hydrate Room",
        "mode": "coordinator",
        "memberBotIds": ["bot-hyd"]
    }))
    .expect("create room");
    let sent = db
        .send_p4_room_message("room-hyd", &serde_json::json!({ "content": room_text }))
        .expect("send room message");
    let msg_id = sent["message"]["messageId"]
        .as_str()
        .expect("room messageId")
        .to_string();

    let legacy_assistant_payload = serde_json::json!({
        "type": "item.completed",
        "sessionId": "s-hyd",
        "threadId": "th-hyd",
        "turnId": "tu-legacy",
        "item": {
            "id": "legacy-item-1",
            "kind": "assistant_message",
            "status": "completed",
            "text": "legacy-inline-answer"
        }
    });
    let legacy_room_payload = serde_json::json!({
        "roomId": "room-legacy",
        "chainId": "chain-legacy",
        "state": "IDLE",
        "turnSeq": 1,
        "message": {
            "messageId": "rmsg_legacy_1",
            "msgId": "rmsg_legacy_1",
            "roomId": "room-legacy",
            "content": "legacy-inline-room-body",
            "bodyText": "legacy-inline-room-body"
        }
    });
    let empty_sid_col_payload = serde_json::json!({
        "type": "item.completed",
        "sessionId": "s-hyd",
        "threadId": "th-hyd",
        "turnId": "tu-hyd",
        "itemId": item_id,
        "bodyOmitted": true
    });
    let orphan_room_payload = serde_json::json!({
        "roomId": "room-missing",
        "chainId": "chain-missing",
        "state": "IDLE",
        "turnSeq": 1,
        "messageId": "rmsg_missing_1",
        "bodyOmitted": true
    });
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES ('s-hyd', 'agent.item.completed', ?1, '2026-12-01T00:00:02Z')",
            [legacy_assistant_payload.to_string()],
        )?;
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'room.message', ?1, '2026-12-01T00:00:03Z')",
            [legacy_room_payload.to_string()],
        )?;
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES ('', 'agent.item.completed', ?1, '2026-12-01T00:00:04Z')",
            [empty_sid_col_payload.to_string()],
        )?;
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'room.message', ?1, '2026-12-01T00:00:05Z')",
            [orphan_room_payload.to_string()],
        )?;
        Ok(())
    })
    .expect("insert legacy and edge rows");

    let (raw_assistant, raw_interrupted, raw_room): (String, String, String) = db
        .with_conn(|conn| {
            let assistant: String = conn.query_row(
                "SELECT payload FROM events WHERE type = 'agent.item.completed' AND json_extract(payload, '$.itemId') = ?1",
                [&item_id],
                |r| r.get(0),
            )?;
            let interrupted: String = conn.query_row(
                "SELECT payload FROM events WHERE type = 'agent.item.completed' AND json_extract(payload, '$.itemId') = 'interrupted-files:tu-int'",
                [],
                |r| r.get(0),
            )?;
            let room: String = conn.query_row(
                "SELECT payload FROM events WHERE type = 'room.message' AND json_extract(payload, '$.messageId') = ?1",
                [&msg_id],
                |r| r.get(0),
            )?;
            Ok((assistant, interrupted, room))
        })
        .expect("read raw events");

    assert!(!raw_assistant.contains(answer_text));
    assert!(!raw_room.contains(room_text));
    let raw_assistant_val: serde_json::Value =
        serde_json::from_str(&raw_assistant).expect("parse raw assistant");
    assert_eq!(raw_assistant_val["bodyOmitted"], true);
    assert_eq!(raw_assistant_val["itemId"], item_id);
    assert!(raw_assistant_val.get("item").is_none());
    let raw_interrupted_val: serde_json::Value =
        serde_json::from_str(&raw_interrupted).expect("parse raw interrupted");
    assert_eq!(raw_interrupted_val["bodyOmitted"], true);
    assert_eq!(raw_interrupted_val["itemId"], "interrupted-files:tu-int");
    assert!(raw_interrupted_val.get("item").is_none());
    let raw_room_val: serde_json::Value = serde_json::from_str(&raw_room).expect("parse raw room");
    assert_eq!(raw_room_val["bodyOmitted"], true);
    assert_eq!(raw_room_val["messageId"], msg_id);
    assert!(raw_room_val.get("message").is_none());

    let events = db.list_events_after(0, 100).expect("list hydrated events");
    let hydrated_assistant = events
        .iter()
        .find(|ev| {
            ev.event_type == "agent.item.completed"
                && ev
                    .payload
                    .pointer("/item/id")
                    .and_then(serde_json::Value::as_str)
                    == Some(item_id.as_str())
        })
        .expect("hydrated assistant event");
    let expected_assistant = serde_json::json!({
        "type": "item.completed",
        "sessionId": "s-hyd",
        "threadId": "th-hyd",
        "turnId": "tu-hyd",
        "item": {
            "id": item_id,
            "kind": "assistant_message",
            "status": "completed",
            "text": answer_text,
            "fileEvidence": file_evidence
        }
    });
    assert_eq!(
        serde_json::to_string(&hydrated_assistant.payload).expect("serialize hydrated assistant"),
        serde_json::to_string(&expected_assistant).expect("serialize expected assistant"),
    );

    let fallback_sid_events = events
        .iter()
        .filter(|ev| {
            ev.event_type == "agent.item.completed"
                && ev.session_id.as_deref() == Some("")
                && ev
                    .payload
                    .pointer("/item/id")
                    .and_then(serde_json::Value::as_str)
                    == Some(item_id.as_str())
        })
        .count();
    assert_eq!(fallback_sid_events, 1);

    let hydrated_interrupted = events
        .iter()
        .find(|ev| {
            ev.event_type == "agent.item.completed"
                && ev
                    .payload
                    .pointer("/item/id")
                    .and_then(serde_json::Value::as_str)
                    == Some("interrupted-files:tu-int")
        })
        .expect("hydrated interrupted event");
    assert_eq!(
        hydrated_interrupted.payload.pointer("/item/fileEvidence"),
        Some(&file_evidence)
    );
    assert!(hydrated_interrupted.payload.get("bodyOmitted").is_none());

    assert!(
        !events
            .iter()
            .any(|ev| ev.event_type == "room.message" && ev.payload["roomId"] == "room-missing")
    );

    let hydrated_room = events
        .iter()
        .find(|ev| {
            ev.event_type == "room.message"
                && ev
                    .payload
                    .pointer("/message/messageId")
                    .and_then(serde_json::Value::as_str)
                    == Some(msg_id.as_str())
        })
        .expect("hydrated room event");
    let expected_room = serde_json::json!({
        "roomId": "room-hyd",
        "chainId": sent["activeChainId"],
        "state": sent["state"],
        "turnSeq": sent["turnSeq"],
        "message": sent["message"]
    });
    assert_eq!(
        serde_json::to_string(&hydrated_room.payload).expect("serialize hydrated room"),
        serde_json::to_string(&expected_room).expect("serialize expected room"),
    );

    let legacy_assistant = events
        .iter()
        .find(|ev| {
            ev.event_type == "agent.item.completed"
                && ev
                    .payload
                    .pointer("/item/id")
                    .and_then(serde_json::Value::as_str)
                    == Some("legacy-item-1")
        })
        .expect("legacy assistant event");
    assert_eq!(
        serde_json::to_string(&legacy_assistant.payload).expect("serialize legacy assistant"),
        serde_json::to_string(&legacy_assistant_payload)
            .expect("serialize expected legacy assistant"),
    );

    let legacy_room = events
        .iter()
        .find(|ev| {
            ev.event_type == "room.message"
                && ev
                    .payload
                    .pointer("/message/messageId")
                    .and_then(serde_json::Value::as_str)
                    == Some("rmsg_legacy_1")
        })
        .expect("legacy room event");
    assert_eq!(
        serde_json::to_string(&legacy_room.payload).expect("serialize legacy room"),
        serde_json::to_string(&legacy_room_payload).expect("serialize expected legacy room"),
    );
}

#[test]
fn deleted_room_and_session_events_never_resurrect_body_on_replay_and_page_past_gaps() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let secret_body = "deleted-room-never-resurrect-71c";
    let session_secret = "deleted-session-never-resurrect-71d";
    af_desk_db::test_support::seed_room_bots(&db, &["bot-del"]);
    db.create_or_upsert_p4_room(&serde_json::json!({
        "roomId": "room-del",
        "name": "Delete Room",
        "mode": "coordinator",
        "memberBotIds": ["bot-del"]
    }))
    .expect("create room");
    db.send_p4_room_message("room-del", &serde_json::json!({ "content": secret_body }))
        .expect("send room message");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p-del', 'local', 'Del', 'del', '/tmp/del', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-del', 'p-del', 'agent', '{\"kind\":\"user\"}', 'Del', 'wk-del', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', '/tmp/del', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('s-del', 'th-del', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s-del', 'tu-del', 'th-del', 'running', '2026-12-01T00:00:01Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed session for purge");
    db.complete_session_turn("s-del", "th-del", "tu-del", session_secret, None, None)
        .expect("complete purged turn");

    let before = db.list_events_after(0, 100).expect("events before delete");
    assert!(before.iter().any(|ev| {
        ev.event_type == "room.message"
            && ev
                .payload
                .pointer("/message/content")
                .and_then(serde_json::Value::as_str)
                == Some(secret_body)
    }));
    assert!(before.iter().any(|ev| {
        ev.event_type == "agent.item.completed"
            && ev
                .payload
                .pointer("/item/text")
                .and_then(serde_json::Value::as_str)
                == Some(session_secret)
    }));

    let raw_session_payload: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT payload FROM events WHERE type = 'agent.item.completed' AND session_id = 's-del'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("raw session event exists before delete");
    assert!(!raw_session_payload.contains(session_secret));

    db.enqueue_history_purge("room", "room-del")
        .expect("enqueue room purge");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO history_purge (kind, owner_id, cursor_seq, requested_ms, done, finished_ms)
             VALUES ('session', 's-del', -1, 0, 0, NULL)",
            [],
        )?;
        Ok(())
    })
    .expect("seed pending session purge marker");
    let while_purging = db.list_events_after(0, 100).expect("events while purging");
    assert!(
        !while_purging
            .iter()
            .any(|ev| ev.event_type == "room.message" && ev.payload["roomId"] == "room-del")
    );
    assert!(
        !while_purging
            .iter()
            .any(|ev| ev.event_type == "agent.item.completed"
                && ev.session_id.as_deref() == Some("s-del"))
    );
    let while_purging_json =
        serde_json::to_string(&while_purging).expect("serialize while purging");
    assert!(!while_purging_json.contains(secret_body));
    assert!(!while_purging_json.contains(session_secret));

    db.delete_session("s-del", |_| None)
        .expect("delete session");
    let mut session_done = false;
    for _ in 0..5 {
        let (_session_deleted, done) = db
            .try_run_session_purge_batch("s-del", 50)
            .expect("try session purge")
            .expect("session purge lock acquired");
        if done {
            session_done = true;
            break;
        }
    }
    assert!(session_done);
    let purge = db.run_history_purge_batch(50).expect("run room purge");
    assert_eq!(purge.deleted_rows, 1);
    assert_eq!(purge.jobs_completed, 1);

    let after_seq = db
        .append_event(
            None,
            "project.created",
            &serde_json::json!({ "project": { "id": "p-after", "slug": "after" } }),
        )
        .expect("append trailing event");

    let room_event_seq: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT seq FROM events WHERE type = 'room.message' AND json_extract(payload, '$.roomId') = 'room-del'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("room event seq");
    let paged = db
        .list_events_in_range(room_event_seq - 1, i64::MAX, 1)
        .expect("page past purged row");
    assert_eq!(paged.len(), 1);
    assert!(paged[0].seq > room_event_seq);

    let after = db.list_events_after(0, 100).expect("events after purge");
    assert!(
        !after
            .iter()
            .any(|ev| ev.event_type == "room.message" && ev.payload["roomId"] == "room-del")
    );
    let after_json = serde_json::to_string(&after).expect("serialize after purge");
    assert!(!after_json.contains(secret_body));
    assert!(!after_json.contains(session_secret));
    assert!(
        after
            .iter()
            .any(|ev| ev.seq == after_seq && ev.event_type == "project.created")
    );

    let raw_room_payload: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT payload FROM events WHERE type = 'room.message' AND json_extract(payload, '$.roomId') = 'room-del'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("raw room event retained");
    assert!(!raw_room_payload.contains(secret_body));

    let remaining_session_events: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'agent.item.completed' AND session_id = 's-del'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count remaining session events");
    assert_eq!(remaining_session_events, 0);
}

#[test]
fn mobile_push_quiet_hours_migration_upgrades_legacy_rows_and_survives_restart() {
    let all_mig_dir = migrations_dir();
    let temp = unique_temp_dir("mobile-push-quiet-hours");
    let pre_mig_dir = temp.join("pre_migrations");
    fs::create_dir_all(&pre_mig_dir).expect("create pre_migrations");

    let target_mig = "20261227020000_mobile_push_quiet_hours";
    for entry in fs::read_dir(&all_mig_dir).expect("read migrations dir") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target_mig {
            continue;
        }
        let dst = pre_mig_dir.join(&name);
        fs::create_dir_all(&dst).expect("dst dir");
        fs::copy(
            entry.path().join("migration.sql"),
            dst.join("migration.sql"),
        )
        .expect("copy migration.sql");
    }

    let db_path = temp.join("agentflow.db");
    {
        let pre_db = DeskDb::open(&db_path, Some(&pre_mig_dir)).expect("open pre-migration db");
        pre_db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO mobile_push_tokens (device_id, platform, token, created_at, updated_at)
                     VALUES ('dev-legacy', 'apns', 'tok-legacy', 100, 100)",
                    [],
                )?;
                Ok(())
            })
            .expect("seed legacy token");
    }

    let quiet = af_desk_db::mobile_push::MobilePushQuietHours {
        enabled: true,
        start: "22:00".to_string(),
        end: "07:00".to_string(),
        timezone: "Asia/Seoul".to_string(),
    };
    {
        let upgraded = DeskDb::open(&db_path, Some(&all_mig_dir)).expect("upgrade db");
        let rows = upgraded.list_mobile_push_tokens().expect("list upgraded");
        let legacy = rows
            .iter()
            .find(|r| r.device_id == "dev-legacy")
            .expect("legacy row preserved");
        assert_eq!(legacy.token, "tok-legacy");
        assert!(legacy.quiet_hours.is_none());

        upgraded
            .upsert_mobile_push_token_with_quiet_hours(
                "dev-quiet",
                "fcm",
                "tok-quiet",
                Some(quiet.clone()),
            )
            .expect("insert quiet row");
    }

    let reopened = DeskDb::open(&db_path, Some(&all_mig_dir)).expect("reopen upgraded db");
    let rows = reopened.list_mobile_push_tokens().expect("list reopened");
    assert_eq!(
        rows.iter()
            .find(|r| r.device_id == "dev-legacy")
            .expect("legacy after restart")
            .quiet_hours,
        None
    );
    assert_eq!(
        rows.iter()
            .find(|r| r.device_id == "dev-quiet")
            .expect("quiet after restart")
            .quiet_hours,
        Some(quiet)
    );

    reopened
        .upsert_mobile_push_token_with_quiet_hours("dev-quiet", "fcm", "tok-quiet", None)
        .expect("clear quiet hours");
    assert!(
        reopened
            .list_mobile_push_tokens()
            .expect("list after clear")
            .iter()
            .find(|r| r.device_id == "dev-quiet")
            .expect("cleared row")
            .quiet_hours
            .is_none()
    );

    let _ = fs::remove_dir_all(&temp);
}

#[test]
fn mobile_push_quiet_hours_isolates_corrupt_rows_and_accepts_only_bool_flags() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let good_quiet = af_desk_db::mobile_push::MobilePushQuietHours {
        enabled: true,
        start: "22:00".to_string(),
        end: "07:00".to_string(),
        timezone: "Asia/Seoul".to_string(),
    };
    let off_quiet = af_desk_db::mobile_push::MobilePushQuietHours {
        enabled: false,
        start: "23:00".to_string(),
        end: "06:00".to_string(),
        timezone: "UTC".to_string(),
    };
    db.upsert_mobile_push_token_with_quiet_hours(
        "dev-good",
        "apns",
        "tok-good",
        Some(good_quiet.clone()),
    )
    .expect("seed good row");
    db.upsert_mobile_push_token_with_quiet_hours(
        "dev-off",
        "fcm",
        "tok-off",
        Some(off_quiet.clone()),
    )
    .expect("seed disabled row");
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO mobile_push_tokens (
                 device_id, platform, token, created_at, updated_at,
                 quiet_hours_enabled, quiet_hours_start, quiet_hours_end, quiet_hours_timezone
             ) VALUES
                 ('dev-bad-type', 'apns', 'tok-bad-type', 100, 100, 'bad', '22:00', '07:00', 'Asia/Seoul'),
                 ('dev-bad-two', 'fcm', 'tok-bad-two', 100, 100, 2, '22:00', '07:00', 'Asia/Seoul'),
                 ('dev-bad-neg', 'apns', 'tok-bad-neg', 100, 100, -1, '22:00', '07:00', 'Asia/Seoul'),
                 ('dev-bad-blob', 'fcm', 'tok-bad-blob', 100, 100, 1, X'FF', '07:00', 'Asia/Seoul');",
        )?;
        Ok(())
    })
    .expect("seed corrupt rows");

    let rows = db
        .list_mobile_push_tokens()
        .expect("corrupt row must not fail list_mobile_push_tokens");
    assert_eq!(rows.len(), 6);

    let find = |id: &str| {
        rows.iter()
            .find(|r| r.device_id == id)
            .unwrap_or_else(|| panic!("missing row {id}"))
    };
    assert_eq!(find("dev-good").quiet_hours, Some(good_quiet));
    assert_eq!(find("dev-off").quiet_hours, Some(off_quiet));
    for bad_id in ["dev-bad-type", "dev-bad-two", "dev-bad-neg", "dev-bad-blob"] {
        assert_eq!(find(bad_id).quiet_hours, None, "{bad_id}");
    }
}
