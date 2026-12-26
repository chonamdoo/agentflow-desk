use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use af_desk_db_core::DbError;
use rusqlite::params;
use serde_json::json;

use af_desk_db::migrate::DeskDb;
use af_desk_db::work_board::{
    MAX_SERVED_ROWS, SEALED_SQL, SEARCH_WINDOW, WorkBoardQuery, open_counts_sql, page_sql,
};

fn insert_runs(db: &DeskDb, prefix: &str, bot_id: &str, count: i64, top: f64) {
    db.with_conn(|conn| {
        conn.execute(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i + 1 < ?3) \
             INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             SELECT ?1 || i, ?2, 'custom', ?1 || i, 'owner', 0, 1, 1, 'DONE', 1, 1, ?4 - i FROM n",
            params![prefix, bot_id, count, top],
        )?;
        Ok(())
    })
    .expect("insert runs");
}

fn board_query(params: &[(&str, &str)]) -> WorkBoardQuery {
    let params: BTreeMap<String, String> = params
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    WorkBoardQuery::from_params(&params).expect("query")
}

#[test]
fn board_queries_stay_on_indexes_so_history_does_not_hold_the_database_lock() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let plan = |sql: &str| {
        db.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let bound = vec!["run"; stmt.parameter_count()];
            let steps = stmt
                .query_map(rusqlite::params_from_iter(bound), |r| r.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(steps.join("; "))
        })
        .expect("query plan")
    };

    for (bucket, index) in [
        (None, "USING COVERING INDEX bot_runs_bot_updated (bot_id=?)"),
        (
            Some("closed"),
            "USING INDEX bot_runs_bot_updated (bot_id=?)",
        ),
        (
            Some("needs_you"),
            "USING INDEX bot_runs_state_bot (state=? AND bot_id=?)",
        ),
        (
            Some("in_progress"),
            "USING INDEX bot_runs_state_bot (state=? AND bot_id=?)",
        ),
        (
            Some("planned"),
            "USING INDEX bot_runs_state_bot (state=? AND bot_id=?)",
        ),
    ] {
        let page = plan(&page_sql(bucket));
        assert!(page.contains(index), "{bucket:?}: {page}");
        assert!(!page.contains("SCAN r"), "{bucket:?}: {page}");
        assert!(!page.contains("SCAN bot_runs"), "{bucket:?}: {page}");
    }
    let counts = plan(&open_counts_sql());
    assert!(
        counts.contains("SEARCH bot_runs USING COVERING INDEX bot_runs_state_bot"),
        "{counts}"
    );
    let sealed = plan(SEALED_SQL);
    assert!(sealed.contains("bot_deliverables_run"), "{sealed}");
}

#[test]
fn board_query_rejects_invalid_bucket_limit_and_cursor() {
    for (params, code) in [
        (vec![("bucket", "unknown")], "invalid_bucket"),
        (vec![("limit", "0")], "invalid_limit"),
        (vec![("limit", "201")], "invalid_limit"),
        (vec![("limit", "")], "invalid_limit"),
        (vec![("limit", "abc")], "invalid_limit"),
        (vec![("cursor", "bad")], "invalid_cursor"),
        (
            vec![("cursor", &format!("-1:1:{}:bot:a", "0".repeat(64)))],
            "invalid_cursor",
        ),
        (
            vec![("cursor", &format!("1:0:{}:bot:a", "0".repeat(64)))],
            "invalid_cursor",
        ),
        (
            vec![("cursor", &format!("1:1001:{}:bot:a", "0".repeat(64)))],
            "invalid_cursor",
        ),
        (
            vec![("cursor", &format!("1:1:{}:bot:a", "A".repeat(64)))],
            "invalid_cursor",
        ),
        (vec![("cursor", "1:1:short:bot:a")], "invalid_cursor"),
        (
            vec![("cursor", &format!("1:1:{}:", "0".repeat(64)))],
            "invalid_cursor",
        ),
    ] {
        let map: BTreeMap<String, String> = params
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let err = match WorkBoardQuery::from_params(&map) {
            Ok(_) => panic!("expected invalid query for {map:?}"),
            Err(err) => err,
        };
        assert!(
            matches!(err, DbError::InvalidInput { code: actual, .. } if actual == code),
            "expected {code}, got {err:?}"
        );
    }
}

#[test]
fn board_never_reads_runs_outside_the_requested_window() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    af_desk_db::test_support::seed_room_bots(&db, &["live", "old"]);
    let seq = AtomicI64::new(0);
    let read =
        |params: &[(&str, &str)]| db.work_board_snapshot(&board_query(params), 1, &seq, |_| true);
    insert_runs(&db, "live-", "live", 3, 5_000.0);
    insert_runs(&db, "unreadable-live-", "live", 1, 10.5);
    insert_runs(&db, "unreadable-old-", "old", 3, 9_000.5);
    assert!(read(&[("botId", "old")]).is_err());
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET state = 'archived' WHERE bot_id = 'old'",
            [],
        )?;
        conn.execute(
            "UPDATE bot_runs SET routine_id = 'daily' WHERE run_id = 'live-0'",
            [],
        )?;
        Ok(())
    })
    .expect("archive bot");

    let first = read(&[("limit", "1")]).expect("archived runs stay unread");
    assert_eq!(first["rows"][0]["rowId"], "bot:live-0");
    let forged = format!("0:1:{}:bot:z", "0".repeat(64));
    assert!(matches!(
        read(&[("limit", "1"), ("cursor", &forged)]),
        Err(DbError::Conflict {
            code: "cursor_stale",
            ..
        })
    ));

    db.with_conn(|conn| {
        conn.execute(
            "ALTER TABLE bot_watch_cursors RENAME TO unreadable_titles",
            [],
        )?;
        Ok(())
    })
    .expect("hide titles");
    assert!(read(&[("limit", "1")]).is_err());
    let cursor = first["nextCursor"].as_str().expect("cursor");
    let second = read(&[("limit", "1"), ("cursor", cursor)])
        .expect("titles of rows already sent stay unread");
    assert_eq!(second["rows"][0]["rowId"], "bot:live-1");
}

#[test]
fn board_search_and_paging_stop_at_their_documented_limits() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    af_desk_db::test_support::seed_room_bots(&db, &["live"]);
    let seq = AtomicI64::new(0);
    insert_runs(&db, "run-", "live", SEARCH_WINDOW as i64, 9_000.0);
    insert_runs(&db, "unreadable-", "live", 1, 10.5);
    let read = |params: &[(&str, &str)]| {
        db.work_board_snapshot(&board_query(params), 1, &seq, |_| true)
            .expect("snapshot")
    };
    let last = format!("run-{}", SEARCH_WINDOW - 1);
    assert_eq!(
        read(&[("search", &last)])["rows"][0]["rowId"],
        format!("bot:{last}")
    );
    assert_eq!(read(&[("search", "missing")])["rows"], json!([]));

    let mut served = BTreeSet::new();
    let mut cursor = String::new();
    loop {
        let page = read(&[("limit", "150"), ("cursor", &cursor)]);
        for row in page["rows"].as_array().expect("rows") {
            assert!(served.insert(row["rowId"].to_string()));
        }
        match page["nextCursor"].as_str() {
            Some(next) => cursor = next.to_string(),
            None => break,
        }
    }
    assert_eq!(served.len(), MAX_SERVED_ROWS);
}

#[test]
fn board_ignores_many_archived_bots_without_reading_their_runs() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let archived: Vec<String> = (0..50).map(|i| format!("archived-{i}")).collect();
    let mut ids: Vec<&str> = vec!["live"];
    ids.extend(archived.iter().map(String::as_str));
    af_desk_db::test_support::seed_room_bots(&db, &ids);
    insert_runs(&db, "live-", "live", 3, 5_000.0);
    for bot_id in &archived {
        insert_runs(&db, &format!("unreadable-{bot_id}-"), bot_id, 5, 9_000.5);
    }
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET state = 'archived' WHERE bot_id != 'live'",
            [],
        )?;
        Ok(())
    })
    .expect("archive bots");
    let seq = AtomicI64::new(0);
    let snap = db
        .work_board_snapshot(&board_query(&[("limit", "10")]), 1, &seq, |_| true)
        .expect("archived bot runs stay unread");
    assert_eq!(snap["rows"].as_array().map(Vec::len), Some(3));
    assert_eq!(snap["bots"].as_array().map(Vec::len), Some(1));
}

#[test]
fn hidden_projects_neither_appear_nor_use_up_the_page() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    af_desk_db::test_support::seed_room_bots(&db, &["mine", "theirs", "unbound"]);
    db.set_policy_flag("bot_project_id:mine", " proj-a ")
        .expect("bind mine");
    db.set_policy_flag("bot_project_id:theirs", "proj-b")
        .expect("bind theirs");
    insert_runs(&db, "mine-", "mine", 3, 1_000.0);
    insert_runs(&db, "unreadable-theirs-", "theirs", 5, 9_000.5);
    insert_runs(&db, "unreadable-unbound-", "unbound", 5, 8_000.5);
    let seq = AtomicI64::new(0);
    let read = |params: &[(&str, &str)]| {
        db.work_board_snapshot(&board_query(params), 1, &seq, |project| project == "proj-a")
            .expect("runs of hidden projects stay unread")
    };

    let first = read(&[("limit", "2")]);
    assert_eq!(first["bots"].as_array().map(Vec::len), Some(1));
    assert_eq!(first["rows"][0]["rowId"], "bot:mine-0");
    assert_eq!(first["rows"][1]["rowId"], "bot:mine-1");
    let cursor = first["nextCursor"].as_str().expect("cursor");
    let second = read(&[("limit", "2"), ("cursor", cursor)]);
    assert_eq!(second["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(second["rows"][0]["rowId"], "bot:mine-2");
    assert!(second["nextCursor"].is_null());
    for params in [[("botId", "theirs")], [("search", "unreadable")]] {
        assert_eq!(read(&params)["rows"], json!([]), "{params:?}");
    }
}

#[test]
fn index_migration_applies_once_to_an_existing_database_and_keeps_its_rows() {
    const NAME: &str = "20261226200000_work_board_indexes";
    let dir = std::env::temp_dir().join(format!("af-work-board-{}", af_desk_db::write::new_uuid()));
    let current = af_desk_db::test_support::migrations_dir();
    let before = dir.join("migrations-before");
    for entry in std::fs::read_dir(&current).expect("list migrations") {
        let name = entry.expect("migration entry").file_name();
        if name.to_str().is_some_and(|name| name < NAME) {
            std::fs::create_dir_all(before.join(&name)).expect("create migration folder");
            std::fs::copy(
                current.join(&name).join("migration.sql"),
                before.join(&name).join("migration.sql"),
            )
            .expect("copy migration");
        }
    }
    let path = dir.join("board.db");
    let read = |db: &DeskDb| {
        db.with_conn(|conn| {
            let list = |sql: &str| {
                conn.prepare(sql)?
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            };
            Ok((
                list(
                    "SELECT name FROM sqlite_master WHERE type = 'index' AND name IN \
                     ('bot_runs_bot_updated', 'bot_runs_state_bot', 'bot_deliverables_run') \
                     ORDER BY name",
                )?,
                list(&format!(
                    "SELECT applied_at FROM __drizzle_migrations WHERE name = '{NAME}'"
                ))?,
                list(
                    "SELECT json_array(bot_id, display_name, state) FROM bots UNION ALL \
                     SELECT json_array(run_id, bot_id, state, updated_at) FROM bot_runs \
                     ORDER BY 1",
                )?,
            ))
        })
        .expect("read database")
    };

    let old = DeskDb::open(&path, Some(&before)).expect("open old database");
    af_desk_db::test_support::seed_room_bots(&old, &["live", "old"]);
    insert_runs(&old, "live-", "live", 40, 5_000.0);
    insert_runs(&old, "old-", "old", 20, 4_000.0);
    let (indexes, applied, rows) = read(&old);
    assert_eq!((indexes.len(), applied.len(), rows.len()), (0, 0, 62));
    drop(old);

    let upgraded = DeskDb::open(&path, Some(&current)).expect("open with new migration");
    let (indexes, first_applied, upgraded_rows) = read(&upgraded);
    assert_eq!(
        indexes,
        [
            "bot_deliverables_run",
            "bot_runs_bot_updated",
            "bot_runs_state_bot"
        ]
    );
    assert_eq!(first_applied.len(), 1);
    assert_eq!(upgraded_rows, rows);
    drop(upgraded);

    let reopened = DeskDb::open(&path, Some(&current)).expect("reopen");
    assert_eq!(read(&reopened), (indexes, first_applied, rows));
    drop(reopened);
    std::fs::remove_dir_all(&dir).expect("remove temp dir");
}

#[test]
fn snapshot_reads_one_database_state_while_another_connection_writes() {
    let dir = std::env::temp_dir().join(format!("af-work-board-{}", af_desk_db::write::new_uuid()));
    let path = dir.join("board.db");
    let migrations = af_desk_db::test_support::migrations_dir();
    let reader = DeskDb::open(&path, Some(&migrations)).expect("open reader");
    let writer = DeskDb::open(&path, Some(&migrations)).expect("open writer");
    af_desk_db::test_support::seed_room_bots(&reader, &["bot"]);
    let set_state = |state: &str| {
        writer
            .with_conn(|conn| {
                conn.execute("UPDATE bot_runs SET state = ?1", [state])?;
                Ok(())
            })
            .expect("flip run state");
    };
    reader
        .with_write_tx(|tx| {
            for index in 0..20 {
                tx.execute(
                    "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                     VALUES (?1, 'bot', 'custom', ?1, 'owner', 0, 1, 1, 'RUNNING', 1, ?2, ?2)",
                    params![format!("run-{index}"), index],
                )?;
            }
            Ok(())
        })
        .expect("seed runs");
    let query = WorkBoardQuery::from_params(&BTreeMap::new()).expect("query");
    let seq = AtomicI64::new(0);
    let done = AtomicBool::new(false);
    let flips = AtomicI64::new(0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                set_state("DONE");
                set_state("RUNNING");
                flips.fetch_add(1, Ordering::SeqCst);
            }
        });
        let torn = (0..2_000)
            .map(|_| {
                reader
                    .work_board_snapshot(&query, 1, &seq, |_| true)
                    .unwrap_or_default()
            })
            .find(|snap| {
                let open = snap["rows"].as_array().map(|rows| {
                    rows.iter()
                        .filter(|row| row["bucket"] == "in_progress")
                        .count()
                });
                open.is_none() || snap["workingCount"] != json!(open)
            });
        done.store(true, Ordering::SeqCst);
        assert_eq!(torn, None);
    });
    drop((reader, writer));
    std::fs::remove_dir_all(&dir).expect("remove temp dir");
    assert!(flips.load(Ordering::SeqCst) > 0);
}

#[test]
fn cursor_rejects_epoch_or_filter_changes_even_when_served_rows_match() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    af_desk_db::test_support::seed_room_bots(&db, &["alpha"]);
    db.with_conn(|conn| {
        for (run_id, state, updated_at) in [
            ("run-3", "RUNNING", 300),
            ("run-2", "RUNNING", 200),
            ("run-1", "RUNNING", 100),
        ] {
            conn.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                 VALUES (?1, 'alpha', 'custom', ?1, 'owner', 0, 1, 1, ?2, 1, ?3, ?3)",
                params![run_id, state, updated_at],
            )?;
        }
        Ok(())
    })
    .expect("seed runs");
    let seq = AtomicI64::new(0);
    let read = |epoch: i64, params: &[(&str, &str)]| {
        db.work_board_snapshot(&board_query(params), epoch, &seq, |_| true)
    };

    let page1 = read(10, &[("bucket", "in_progress"), ("limit", "2")]).expect("page1");
    let cursor = page1["nextCursor"].as_str().expect("cursor");

    let same_next = read(
        10,
        &[
            ("bucket", "in_progress"),
            ("limit", "2"),
            ("cursor", cursor),
        ],
    )
    .expect("matching epoch and filter continues");
    assert_eq!(same_next["rows"][0]["rowId"], "bot:run-1");

    for (epoch, params) in [
        (
            11,
            vec![
                ("bucket", "in_progress"),
                ("limit", "2"),
                ("cursor", cursor),
            ],
        ),
        (10, vec![("limit", "2"), ("cursor", cursor)]),
        (
            10,
            vec![
                ("bucket", "in_progress"),
                ("search", "run-"),
                ("limit", "2"),
                ("cursor", cursor),
            ],
        ),
        (
            10,
            vec![
                ("bucket", "in_progress"),
                ("botId", "alpha"),
                ("limit", "2"),
                ("cursor", cursor),
            ],
        ),
    ] {
        let err = read(epoch, &params).expect_err("changed epoch or filter must reject cursor");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "cursor_stale",
                    ..
                }
            ),
            "epoch={epoch} params={params:?} got {err:?}"
        );
    }
}
