#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::migrate::{DbError, find_migrations_dir, refuse_unknown_migrations};
use af_desk_db::storage_maintenance::apply_migrations_to_staged_db_path;
use af_desk_db::test_support::{
    FUTURE_MIGRATION, db_file_bytes, future_rows, migrations_dir, seed_crashed_newer_db,
};

#[test]
fn migrations_live_in_af_desk_db_crate_and_resolve_without_legacy_ts_folder() {
    let dir = migrations_dir();
    assert!(dir.is_dir(), "missing migrations dir: {}", dir.display());
    assert!(dir.ends_with("af-desk-db/migrations"));
    assert!(dir.join("20261107084614_init/migration.sql").is_file());
    assert!(
        dir.join("20261107130416_factory_loop/migration.sql")
            .is_file()
    );

    let resolved = find_migrations_dir(None).expect("default migrations dir");
    assert_eq!(
        fs::canonicalize(&resolved).expect("canonical resolved"),
        fs::canonicalize(&dir).expect("canonical crate migrations")
    );

    let db =
        DeskDb::open_in_memory_without_template(None).expect("open with default migrations dir");
    db.with_conn(|conn| {
        let applied: i64 =
            conn.query_row("SELECT COUNT(*) FROM __drizzle_migrations", [], |r| {
                r.get(0)
            })?;
        let folders = fs::read_dir(&dir)
            .expect("read migrations dir")
            .filter_map(Result::ok)
            .filter(|e| e.path().join("migration.sql").is_file())
            .count();
        assert_eq!(applied, i64::try_from(folders).expect("folder count"));
        Ok(())
    })
    .expect("count applied migrations");
}

type AppliedRow = (i64, String, Option<String>, Option<String>);

fn applied_rows(db: &DeskDb) -> Vec<AppliedRow> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare("SELECT id, hash, name, applied_at FROM __drizzle_migrations ORDER BY id")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("read applied rows")
}

#[test]
fn reopening_a_db_with_applied_migration_rows_does_not_reapply_moved_folders() {
    let dir = migrations_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-desk-db-migrations-reopen-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("create temp dir");
    let db_path = root.join("agentflow.db");

    let first = DeskDb::open(&db_path, Some(&dir)).expect("first open");
    let before = applied_rows(&first);
    first.close().expect("close first");
    drop(first);

    let second = DeskDb::open(&db_path, Some(&dir)).expect("reopen");
    let after = applied_rows(&second);
    assert_eq!(before, after);
    for (_, _, name, _) in &after {
        let name = name.as_deref().expect("migration name");
        assert!(dir.join(name).join("migration.sql").is_file(), "{name}");
    }
    drop(second);
    let _ = fs::remove_dir_all(&root);
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unknown_names(err: DbError) -> Vec<String> {
    match err {
        DbError::UnknownMigrations { unknown, .. } => unknown,
        other => panic!("expected the unknown migration refusal, got {other}"),
    }
}

#[test]
fn unknown_migration_refusal_leaves_wal_database_files_and_rows_unchanged() {
    let root = TestDir::new("unknown-migration-newer");
    let crashed = root.join("crashed.sqlite");
    let newer = seed_crashed_newer_db(&root.0, &crashed);
    let clean = root.join("clean.sqlite");
    for suffix in ["", "-wal"] {
        fs::copy(
            format!("{}{suffix}", crashed.display()),
            format!("{}{suffix}", clean.display()),
        )
        .expect("copy");
    }
    assert_eq!(future_rows(&clean, &newer), 3);

    let (crashed_main, crashed_wal) = db_file_bytes(&crashed);
    assert!(!crashed_main.windows(5).any(|bytes| bytes == b"wal-3"));
    assert!(crashed_wal.is_some_and(|wal| wal.windows(5).any(|bytes| bytes == b"wal-3")));
    assert_eq!(db_file_bytes(&clean).1, None);

    let older = migrations_dir();
    for db_path in [&crashed, &clean] {
        let before = db_file_bytes(db_path);
        for refusal in [
            refuse_unknown_migrations(db_path, Some(&older)).err(),
            DeskDb::open(db_path, Some(&older)).err(),
            apply_migrations_to_staged_db_path(db_path, Some(&older)).err(),
        ] {
            let err = refusal.expect("older server must refuse");
            let message = err.to_string();
            assert!(message.contains(FUTURE_MIGRATION), "{message}");
            assert!(message.contains("restore a backup"), "{message}");
            assert_eq!(unknown_names(err), [FUTURE_MIGRATION]);
            assert!(
                before == db_file_bytes(db_path),
                "{} changed",
                db_path.display()
            );
        }
        assert_eq!(future_rows(db_path, &newer), 3);
    }
}

#[test]
fn unknown_migration_check_keeps_accepted_databases_open_and_checkpointed() {
    let root = TestDir::new("unknown-migration-accepted");
    let db_path = root.join("desk.sqlite");
    let older = migrations_dir();
    fs::File::create(&db_path).expect("empty file");
    refuse_unknown_migrations(&db_path, Some(&older)).expect("empty database is accepted");
    for _ in 0..2 {
        drop(DeskDb::open(&db_path, Some(&older)).expect("current database opens"));
        refuse_unknown_migrations(&db_path, Some(&older)).expect("current database is accepted");
        assert_eq!(db_file_bytes(&db_path).1, None);
    }
}

#[test]
fn unknown_migration_accepts_renamed_retired_and_unnamed_history() {
    let root = TestDir::new("unknown-migration-history");
    let db_path = root.join("desk.sqlite");
    let older = migrations_dir();
    let db = DeskDb::open(&db_path, Some(&older)).expect("first open");
    db.with_conn(|conn| {
        conn.execute_batch(
            "UPDATE __drizzle_migrations SET name = 'renamed_later' WHERE id = 1;
             UPDATE __drizzle_migrations SET name = NULL WHERE id = 2;
             INSERT INTO __drizzle_migrations (hash, created_at, name)
             VALUES ('retired', 1, '20261122163108_af_project_bindings'),
                    ('unnamed', 1, NULL);",
        )?;
        Ok(())
    })
    .expect("rewrite history");
    drop(db);
    let db = DeskDb::open(&db_path, Some(&older)).expect("known history reopens");
    db.with_conn(|conn| {
        conn.execute_batch(
            "ALTER TABLE __drizzle_migrations DROP COLUMN name;
             ALTER TABLE __drizzle_migrations DROP COLUMN applied_at;",
        )?;
        Ok(())
    })
    .expect("drop the name column");
    drop(db);
    DeskDb::open(&db_path, Some(&older)).expect("history without names reopens");
}

#[test]
fn unknown_migration_is_not_hidden_by_the_hash_of_a_renamed_one() {
    let root = TestDir::new("unknown-migration-hash");
    let db_path = root.join("desk.sqlite");
    let older = migrations_dir();
    let db = DeskDb::open(&db_path, Some(&older)).expect("first open");
    db.with_conn(|conn| {
        conn.execute_batch(
            "UPDATE __drizzle_migrations SET name = 'renamed_later' WHERE id = 1;
             INSERT INTO __drizzle_migrations (hash, created_at, name)
             SELECT hash, 1, 'copies_renamed' FROM __drizzle_migrations WHERE id = 1;
             INSERT INTO __drizzle_migrations (hash, created_at, name)
             SELECT hash, 1, 'copies_known' FROM __drizzle_migrations WHERE id = 2;
             INSERT INTO __drizzle_migrations (hash, created_at, name)
             VALUES ('new', 1, 'really_unknown');",
        )?;
        Ok(())
    })
    .expect("rewrite history");
    drop(db);
    let err = DeskDb::open(&db_path, Some(&older))
        .err()
        .expect("unknown migrations must be refused");
    assert_eq!(
        unknown_names(err),
        ["copies_renamed", "copies_known", "really_unknown"]
    );
}
