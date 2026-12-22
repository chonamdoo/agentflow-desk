#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::migrate::{DbError, find_migrations_dir};
use af_desk_db::test_support::migrations_dir;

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

    let db = DeskDb::open_in_memory(None).expect("open with default migrations dir");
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

fn copy_migrations(target: &Path) {
    for entry in fs::read_dir(migrations_dir()).expect("read migrations dir") {
        let entry = entry.expect("entry");
        let sql = entry.path().join("migration.sql");
        if sql.is_file() {
            let dir = target.join(entry.file_name());
            fs::create_dir_all(&dir).expect("mkdir");
            fs::copy(sql, dir.join("migration.sql")).expect("copy");
        }
    }
}

#[test]
fn unknown_migration_refuses_newer_database_without_touching_it() {
    let root = TestDir::new("unknown-migration-newer");
    let newer = root.join("newer");
    copy_migrations(&newer);
    let added = newer.join("29990101000000_future");
    fs::create_dir_all(&added).expect("mkdir future");
    fs::write(
        added.join("migration.sql"),
        "CREATE TABLE future_only (id INTEGER PRIMARY KEY);",
    )
    .expect("write future");
    let db_path = root.join("desk.sqlite");
    let db = DeskDb::open(&db_path, Some(&newer)).expect("newer server opens");
    db.close().expect("checkpoint");
    drop(db);
    rusqlite::Connection::open(&db_path)
        .expect("raw open")
        .execute_batch("PRAGMA journal_mode = DELETE;")
        .expect("rollback journal");
    let before = fs::read(&db_path).expect("read before");

    let err = DeskDb::open(&db_path, Some(&migrations_dir()))
        .err()
        .expect("older server must refuse");
    assert!(matches!(
        &err,
        DbError::UnknownMigrations(names) if names == "29990101000000_future"
    ));
    assert!(before == fs::read(&db_path).expect("read after"));

    DeskDb::open(&db_path, Some(&newer)).expect("newer server still opens");
}

#[test]
fn unknown_migration_accepts_renamed_retired_and_unnamed_history() {
    let root = TestDir::new("unknown-migration-history");
    let db_path = root.join("desk.sqlite");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("first open");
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
    DeskDb::open(&db_path, Some(&migrations_dir())).expect("known history reopens");
}
