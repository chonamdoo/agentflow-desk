use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::Connection;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::functions::FunctionFlags;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use sha2::{Digest, Sha256};

use super::{
    DbError, Migration, configure_connection, find_migrations_dir, migrate_schema, read_migrations,
};

#[cfg(all(unix, any(test, feature = "test-support")))]
mod shared;

pub(super) struct PrivateDir(pub(super) PathBuf);

impl PrivateDir {
    pub(super) fn new() -> io::Result<Self> {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn template_statement(ctx: AuthContext<'_>) -> Authorization {
    match ctx.action {
        AuthAction::Attach { .. }
        | AuthAction::Detach { .. }
        | AuthAction::CreateTempIndex { .. }
        | AuthAction::CreateTempTable { .. }
        | AuthAction::CreateTempTrigger { .. }
        | AuthAction::CreateTempView { .. } => Authorization::Deny,
        AuthAction::Pragma {
            pragma_name,
            pragma_value: Some(_),
        } if !["foreign_keys", "table_info", "quick_check"]
            .iter()
            .any(|name| pragma_name.eq_ignore_ascii_case(name)) =>
        {
            Authorization::Deny
        }
        _ => Authorization::Allow,
    }
}

struct Image {
    bytes: Box<[u8]>,
}

impl Image {
    fn source(&self) -> Result<Connection, DbError> {
        self.deserialize(true)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn writable(&self) -> Result<Connection, DbError> {
        self.deserialize(false)
    }

    fn deserialize(&self, read_only: bool) -> Result<Connection, DbError> {
        let mut conn = Connection::open_in_memory()?;
        conn.deserialize_read_exact("main", &*self.bytes, self.bytes.len(), read_only)?;
        Ok(conn)
    }
}

fn build(migrations: Vec<Migration>) -> Result<Arc<Image>, DbError> {
    let dir = PrivateDir::new()?;
    let conn = Connection::open(dir.0.join("migrated.db"))?;
    configure_connection(&conn)?;
    conn.pragma_update(None, "cache_size", -128)?;
    for (name, arity) in [
        ("random", 0),
        ("randomblob", 1),
        ("current_timestamp", 0),
        ("current_date", 0),
        ("current_time", 0),
        ("datetime", -1),
        ("time", -1),
        ("date", -1),
        ("strftime", -1),
        ("julianday", -1),
        ("unixepoch", -1),
        ("timediff", 2),
    ] {
        conn.create_scalar_function(
            name,
            arity,
            FunctionFlags::SQLITE_UTF8,
            |_| -> rusqlite::Result<i64> { Err(rusqlite::Error::InvalidQuery) },
        )?;
    }
    conn.authorizer(Some(template_statement))?;
    migrate_schema(&conn, || Ok(migrations.into_iter().map(Ok)))?;
    conn.authorizer(None::<fn(AuthContext) -> Authorization>)?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE;")?;
    let path = dir.0.join("template.db");
    let mut template = Connection::open(&path)?;
    if !copy_to_empty(&conn, &mut template, &path)? {
        return Err(io::Error::other("could not initialize private migration template").into());
    }
    template.close().map_err(|(_, err)| err)?;
    let bytes = fs::read(path)?.into_boxed_slice();
    Ok(Arc::new(Image { bytes }))
}

type Cache = HashMap<(PathBuf, [u8; 32]), Arc<Image>>;

fn digest(migrations: &[Migration]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for migration in migrations {
        for bytes in [migration.name.as_bytes(), migration.sql.as_bytes()] {
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
    }
    hash.finalize().into()
}

fn image(migrations_dir: Option<&Path>) -> Result<Arc<Image>, DbError> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let dir = find_migrations_dir(migrations_dir)?.canonicalize()?;
    let migrations = read_migrations(&dir)?.collect::<Result<Vec<_>, _>>()?;
    let key = (dir, digest(&migrations));
    let mut cache = CACHE
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| DbError::Poisoned)?;
    if let Some(image) = cache.get(&key) {
        return Ok(image.clone());
    }
    #[cfg(all(unix, any(test, feature = "test-support")))]
    let image = shared::from_environment(&key.1, migrations)?;
    #[cfg(not(all(unix, any(test, feature = "test-support"))))]
    let image = build(migrations)?;
    cache.insert(key, image.clone());
    Ok(image)
}

fn empty_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == 0)
}

fn sidecars_absent(path: &Path, suffixes: &[&str]) -> bool {
    suffixes.iter().all(|suffix| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        fs::symlink_metadata(name).is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
    })
}

pub(super) fn open(
    path: &Path,
    migrations_dir: Option<&Path>,
) -> Result<(Connection, bool), DbError> {
    let mut conn = Connection::open(path)?;
    match seed_if_fresh(&mut conn, path, migrations_dir) {
        Ok(seeded) => Ok((conn, seeded)),
        Err(_) => {
            drop(conn);
            Ok((Connection::open(path)?, false))
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn open_in_memory(migrations_dir: Option<&Path>) -> Result<(Connection, bool), DbError> {
    let Ok(image) = image(migrations_dir) else {
        return Ok((Connection::open_in_memory()?, false));
    };
    match image.writable() {
        Ok(conn) => Ok((conn, true)),
        Err(_) => Ok((Connection::open_in_memory()?, false)),
    }
}

fn seed_if_fresh(
    conn: &mut Connection,
    path: &Path,
    migrations_dir: Option<&Path>,
) -> Result<bool, DbError> {
    if !empty_file(path)
        || !sidecars_absent(path, &["-wal", "-shm", "-journal"])
        || path.as_os_str().as_encoded_bytes().starts_with(b"file:")
        || conn.path().is_none_or(str::is_empty)
    {
        return Ok(false);
    }
    let source = image(migrations_dir)?.source()?;
    copy_to_empty(&source, conn, path)
}

fn copy_to_empty(source: &Connection, conn: &mut Connection, path: &Path) -> Result<bool, DbError> {
    let schema_version: i64 = source.query_row("PRAGMA schema_version", [], |row| row.get(0))?;
    if !sidecars_absent(path, &["-wal", "-shm", "-journal"]) || !empty_file(path) {
        return Ok(false);
    }
    conn.pragma_update(None, "cache_size", -128)?;
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    let copied = {
        let backup = Backup::new(source, conn)?;
        matches!(backup.step(0)?, StepResult::More)
            && empty_file(path)
            && sidecars_absent(path, &["-wal", "-shm"])
            && matches!(backup.step(-1)?, StepResult::Done)
    };
    if copied {
        conn.pragma_update(None, "schema_version", schema_version)?;
    }
    conn.pragma_update(None, "locking_mode", "NORMAL")?;
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrate::{DeskDb, init_connection};

    #[test]
    fn cache_keys_include_directory_names_and_sql_bytes() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let first = root.0.join("first");
        let second = root.0.join("second");
        for dir in [&first, &second] {
            fs::create_dir_all(dir.join("01"))?;
            fs::write(dir.join("01/migration.sql"), "CREATE TABLE sample(id);")?;
        }
        let original = image(Some(&first))?;
        assert!(Arc::ptr_eq(&original, &image(Some(&first.join(".")))?));
        assert!(!Arc::ptr_eq(&original, &image(Some(&second))?));
        fs::rename(first.join("01"), first.join("02"))?;
        let renamed = image(Some(&first))?;
        assert!(!Arc::ptr_eq(&original, &renamed));
        let sql = first.join("02/migration.sql");
        fs::write(&sql, "CREATE TABLE seed AS SELECT randomblob(16) AS value;")?;
        assert!(image(Some(&first)).is_err());
        fs::write(&sql, "ATTACH DATABASE ':memory:' AS external;")?;
        assert!(image(Some(&first)).is_err());
        fs::write(&sql, "INVALID SQL")?;
        let db_path = root.0.join("broken.db");
        let err = DeskDb::open(&db_path, Some(&first)).err().unwrap();
        let baseline = Connection::open_in_memory()?;
        let expected = init_connection(&baseline, Some(&first), None).unwrap_err();
        assert_eq!(err.to_string(), expected.to_string());
        fs::write(sql, "CREATE TABLE sample(name);")?;
        assert!(!Arc::ptr_eq(&renamed, &image(Some(&first))?));
        Ok(())
    }

    #[test]
    fn sidecars_and_populated_files_bypass_template() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let path = root.0.join("target.db");
        let mut conn = Connection::open(&path)?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = root.0.join(format!("target.db{suffix}"));
            fs::write(&sidecar, b"")?;
            assert!(!seed_if_fresh(&mut conn, &path, None)?);
            fs::remove_file(sidecar)?;
        }
        conn.execute_batch("CREATE TABLE sentinel(id); INSERT INTO sentinel VALUES (42);")?;
        assert!(!seed_if_fresh(&mut conn, &path, None)?);
        assert_eq!(
            conn.query_row("SELECT id FROM sentinel", [], |r| r.get::<_, i64>(0))?,
            42
        );
        Ok(())
    }

    #[test]
    fn interrupted_copy_leaves_the_target_empty_for_incremental_vacuum() -> Result<(), DbError> {
        let dir = PrivateDir::new()?;
        let path = dir.0.join("limited.db");
        let mut conn = Connection::open(&path)?;
        conn.pragma_update(None, "max_page_count", 1)?;
        let err = seed_if_fresh(&mut conn, &path, None).unwrap_err();
        assert!(
            matches!(err, DbError::Sqlite(ref e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull))
        );
        drop(conn);
        assert!(empty_file(&path));
        let reopened = Connection::open(&path)?;
        init_connection(&reopened, None, Some(&dir.0))?;
        assert_eq!(
            reopened.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0))?,
            2
        );
        Ok(())
    }

    #[test]
    fn empty_file_receives_template_pages_and_migration_history() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let path = root.0.join("empty.db");
        fs::File::create(&path)?;
        let observer = Connection::open(&path)?;
        let before: i64 = observer.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        assert_eq!(before, 0);
        let mut conn = Connection::open(&path)?;
        assert!(seed_if_fresh(&mut conn, &path, None)?);
        let actual = conn.serialize("main")?;
        let expected_source = image(None)?.source()?;
        let expected = expected_source.serialize("main")?;
        assert_eq!(actual.len(), expected.len());
        assert!(actual.iter().eq(expected.iter()));
        let visible: i64 =
            observer.query_row("SELECT count(*) FROM __drizzle_migrations", [], |r| {
                r.get(0)
            })?;
        assert!(visible > 0);
        Ok(())
    }

    #[test]
    fn open_matches_incremental_schema_and_connection_settings() -> Result<(), DbError> {
        let dir = PrivateDir::new()?;
        let baseline = Connection::open(dir.0.join("normal.db"))?;
        init_connection(&baseline, None, Some(&dir.0))?;
        let actual = DeskDb::open(&dir.0.join("seeded.db"), None)?;
        actual.with_conn(|conn| {
            let schema = |db: &Connection| -> rusqlite::Result<Vec<(String, i64, Option<String>)>> {
                db.prepare("SELECT name, rootpage, sql FROM sqlite_schema ORDER BY rowid")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            };
            assert_eq!(schema(conn)?, schema(&baseline)?);
            for setting in [
                "foreign_keys",
                "auto_vacuum",
                "journal_mode",
                "locking_mode",
                "schema_version",
                "synchronous",
            ] {
                let value = |db: &Connection| {
                    db.pragma_query_value(None, setting, |r| r.get::<_, rusqlite::types::Value>(0))
                };
                assert_eq!(value(conn)?, value(&baseline)?, "{setting}");
            }
            Ok(())
        })
    }

    #[test]
    fn opens_100_fresh_databases_sequentially() -> Result<(), DbError> {
        let dir = PrivateDir::new()?;
        let start = std::time::Instant::now();
        for index in 0..100 {
            let path = dir.0.join(index.to_string());
            drop(DeskDb::open(&path, None)?);
            if index != 0 && index != 99 {
                fs::remove_file(path)?;
            }
        }
        eprintln!("100 sequential fresh opens: {:?}", start.elapsed());
        let applied_at = |index: u32| -> Result<String, DbError> {
            Ok(Connection::open(dir.0.join(index.to_string()))?.query_row(
                "SELECT applied_at FROM __drizzle_migrations WHERE id = 1",
                [],
                |row| row.get(0),
            )?)
        };
        assert_eq!(applied_at(0)?, applied_at(99)?);
        Ok(())
    }

    #[test]
    fn open_in_memory_matches_incremental_schema_and_isolates_connections() -> Result<(), DbError> {
        let baseline = Connection::open_in_memory()?;
        init_connection(&baseline, None, None)?;
        let first = DeskDb::open_in_memory(None)?;
        let second = DeskDb::open_in_memory(None)?;
        let applied_at = |db: &DeskDb| -> Result<String, DbError> {
            db.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT applied_at FROM __drizzle_migrations WHERE id = 1",
                    [],
                    |row| row.get(0),
                )?)
            })
        };
        assert_eq!(applied_at(&first)?, applied_at(&second)?);
        first.with_conn(|conn| {
            let schema =
                |db: &Connection| -> rusqlite::Result<Vec<(String, i64, Option<String>)>> {
                    db.prepare("SELECT name, rootpage, sql FROM sqlite_schema ORDER BY rowid")?
                        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                        .collect()
                };
            assert_eq!(schema(conn)?, schema(&baseline)?);
            for setting in [
                "foreign_keys",
                "auto_vacuum",
                "journal_mode",
                "locking_mode",
                "schema_version",
                "user_version",
                "busy_timeout",
                "synchronous",
            ] {
                let value = |db: &Connection| {
                    db.pragma_query_value(None, setting, |r| r.get::<_, rusqlite::types::Value>(0))
                };
                assert_eq!(value(conn)?, value(&baseline)?, "{setting}");
            }
            conn.execute_batch(
                "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 't', '{}', '2026-01-01T00:00:00Z');",
            )?;
            Ok(())
        })?;
        second.with_conn(|conn| {
            let count: i64 = conn.query_row("SELECT count(*) FROM events", [], |r| r.get(0))?;
            assert_eq!(count, 0);
            Ok(())
        })?;
        Ok(())
    }

    #[test]
    fn open_in_memory_falls_back_for_broken_migrations() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let broken = root.0.join("broken");
        fs::create_dir_all(broken.join("01"))?;
        fs::write(broken.join("01/migration.sql"), "INVALID SQL")?;
        let err = DeskDb::open_in_memory(Some(&broken)).err().unwrap();
        let baseline = Connection::open_in_memory()?;
        let expected = init_connection(&baseline, Some(&broken), None).unwrap_err();
        assert_eq!(err.to_string(), expected.to_string());
        Ok(())
    }
}
