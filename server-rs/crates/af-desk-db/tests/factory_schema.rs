#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::test_support::migrations_dir;
use af_desk_db::{DbError, DeskDb};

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

fn schema_sql(conn: &Connection, kind: &str, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type = ?1 AND name = ?2",
        params![kind, name],
        |r| r.get(0),
    )
    .optional()
    .expect("read sqlite_master")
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

fn assert_factory_schema(conn: &Connection) {
    let item_cols = columns(conn, "factory_items");
    assert!(item_cols.contains("rev"), "factory_items.rev missing");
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
    assert!(idx.contains("WHERE work_key LIKE 'issue:%'"), "{idx}");

    assert_eq!(
        columns(conn, "factory_item_events"),
        ["project_id", "item_id", "seq", "event", "at"]
            .into_iter()
            .map(String::from)
            .collect::<HashSet<_>>()
    );
    assert_eq!(
        columns(conn, "factory_review_gate_reports"),
        [
            "project_id",
            "item_id",
            "run_id",
            "head_sha",
            "round",
            "manifest_sha256",
            "report",
            "mode",
            "created_at",
        ]
        .into_iter()
        .map(String::from)
        .collect::<HashSet<_>>()
    );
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
            let dup = insert_item(conn, "e", "p1", "issue:12", "2026-12-02T00:00:00Z")
                .expect_err("same issue twice in one project must be rejected");
            assert!(dup.to_string().contains("UNIQUE"), "{dup}");

            let rev: i64 =
                conn.query_row("SELECT rev FROM factory_items WHERE id = 'c'", [], |r| {
                    r.get(0)
                })?;
            assert_eq!(rev, 0);

            conn.execute(
                "INSERT INTO factory_item_events (project_id, item_id, seq, event, at)
                 VALUES ('p1', 'c', 1, '{\"kind\":\"admitted\"}', '2026-12-01T00:00:00Z')",
                [],
            )?;
            let bad_event = conn.execute(
                "INSERT INTO factory_item_events (project_id, item_id, seq, event, at)
                 VALUES ('p1', 'c', 2, 'not json', '2026-12-01T00:00:01Z')",
                [],
            );
            assert!(bad_event.is_err(), "event must be JSON");
            let same_seq = conn.execute(
                "INSERT INTO factory_item_events (project_id, item_id, seq, event, at)
                 VALUES ('p1', 'c', 1, '{}', '2026-12-01T00:00:02Z')",
                [],
            );
            assert!(same_seq.is_err(), "seq must be unique per item");
            Ok::<_, DbError>(())
        })
        .expect("exercise fresh schema");
        db.close().expect("close");
    }

    let db = DeskDb::open(&db_path, Some(&mig)).expect("re-open idempotently");
    db.with_conn(|conn| {
        assert_factory_schema(conn);
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM factory_items", [], |r| r.get(0))?;
        assert_eq!(count, 4);
        let events: i64 =
            conn.query_row("SELECT COUNT(*) FROM factory_item_events", [], |r| r.get(0))?;
        assert_eq!(events, 1);
        Ok(())
    })
    .expect("check reopened schema");
    drop(db);
    let _ = fs::remove_dir_all(&dir);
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
            assert!(!columns(conn, "factory_items").contains("rev"));
            assert!(schema_sql(conn, "table", "factory_item_events").is_none());

            insert_item(conn, "w1", "p1", "work", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "w2", "p1", "work", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "old7", "p1", "issue:7", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "new7", "p1", "issue:7", "2026-12-03T00:00:00Z")?;
            insert_item(conn, "tie7a", "p3", "issue:7", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "tie7b", "p3", "issue:7", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "only8", "p1", "issue:8", "2026-12-01T00:00:00Z")?;
            insert_item(conn, "other7", "p2", "issue:7", "2026-12-01T00:00:00Z")?;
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

    let db = DeskDb::open(&db_path, Some(&mig)).expect("upgrade previous schema");
    db.with_conn(|conn| {
        assert_factory_schema(conn);

        let mut stmt = conn
            .prepare("SELECT id, project_id, work_key, rev, item FROM factory_items ORDER BY id")?;
        let rows: Vec<(String, String, String, i64, String)> = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        assert_eq!(rows.len(), 8);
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

        let dup = insert_item(conn, "again8", "p1", "issue:8", "2026-12-04T00:00:00Z");
        assert!(dup.is_err(), "upgraded db must reject a second issue:8");

        let loop_state: String = conn.query_row(
            "SELECT state FROM factory_loops WHERE project_id = 'p1'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(loop_state, "idle");
        Ok(())
    })
    .expect("check upgraded rows");
    drop(db);
    let _ = fs::remove_dir_all(&dir);
}
