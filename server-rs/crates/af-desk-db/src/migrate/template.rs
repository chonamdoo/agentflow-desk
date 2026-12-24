use std::collections::HashMap;
use std::fs;
use std::io::{self, Seek};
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
    file: Mutex<fs::File>,
    len: usize,
}

impl Image {
    fn source(&self) -> Result<Connection, DbError> {
        let mut conn = Connection::open_in_memory()?;
        let mut file = self.file.lock().map_err(|_| DbError::Poisoned)?;
        file.rewind()?;
        conn.deserialize_read_exact("main", &mut *file, self.len, true)?;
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
    let file = fs::File::open(path)?;
    let len = usize::try_from(file.metadata()?.len()).map_err(io::Error::other)?;
    Ok(Arc::new(Image {
        file: Mutex::new(file),
        len,
    }))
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

#[cfg(all(unix, any(test, feature = "test-support")))]
pub(super) fn shared_folder_configured() -> bool {
    shared::configured()
}

#[cfg(all(unix, any(test, feature = "test-support")))]
pub(super) fn in_memory(migrations_dir: Option<&Path>) -> Result<Connection, DbError> {
    let source = image(migrations_dir)?.source()?;
    let schema_version: i64 = source.query_row("PRAGMA schema_version", [], |row| row.get(0))?;
    let mut conn = Connection::open_in_memory()?;
    if !matches!(Backup::new(&source, &mut conn)?.step(-1)?, StepResult::Done) {
        return Err(io::Error::other("could not copy the migration template").into());
    }
    conn.pragma_update(None, "schema_version", schema_version)?;
    Ok(conn)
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

    #[cfg(unix)]
    #[test]
    fn a_memory_database_from_the_template_matches_a_migrated_one() -> Result<(), DbError> {
        let dir = crate::test_support::migrations_dir();
        let migrated = DeskDb::open_in_memory_migrating(Some(&dir))?;
        let copied = DeskDb::open_in_memory_from_template(Some(&dir))?;
        assert_eq!(copied.personal_assist_ready, migrated.personal_assist_ready);
        let expected = migrated.with_conn(memory_snapshot)?;
        assert!(expected.iter().any(|line| line.starts_with("table|")));
        assert_eq!(copied.with_conn(memory_snapshot)?, expected);
        Ok(())
    }

    #[cfg(unix)]
    fn memory_snapshot(conn: &Connection) -> Result<Vec<String>, DbError> {
        let mut lines = Vec::new();
        for pragma in [
            "application_id",
            "auto_vacuum",
            "automatic_index",
            "busy_timeout",
            "cache_size",
            "cell_size_check",
            "encoding",
            "foreign_keys",
            "ignore_check_constraints",
            "journal_mode",
            "journal_size_limit",
            "legacy_alter_table",
            "locking_mode",
            "mmap_size",
            "page_size",
            "query_only",
            "recursive_triggers",
            "reverse_unordered_selects",
            "schema_version",
            "secure_delete",
            "synchronous",
            "temp_store",
            "trusted_schema",
            "user_version",
            "wal_autocheckpoint",
        ] {
            lines.extend(rows(conn, &format!("PRAGMA {pragma}"), pragma)?);
        }
        lines.extend(rows(
            conn,
            "SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name",
            "",
        )?);
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        for table in tables {
            let columns: Vec<String> = conn
                .prepare(&format!("PRAGMA table_info(\"{table}\")"))?
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<_, _>>()?;
            let selected: Vec<String> = columns
                .iter()
                .filter(|column| !differs_per_database(&table, column))
                .map(|column| format!("quote(\"{column}\")"))
                .collect();
            if selected.is_empty() {
                continue;
            }
            let mut content = rows(
                conn,
                &format!("SELECT {} FROM \"{table}\"", selected.join(", ")),
                &table,
            )?;
            content.sort();
            lines.extend(content);
        }
        Ok(lines)
    }

    #[cfg(unix)]
    fn differs_per_database(table: &str, column: &str) -> bool {
        match (table, column) {
            ("__drizzle_migrations", column) => column == "applied_at",
            ("desk_flags", "value") | ("personal_assist_install_owner", "binding_id") => true,
            (_, column) => column.ends_with("_at") || column.ends_with("_ms"),
        }
    }

    #[cfg(unix)]
    fn rows(conn: &Connection, sql: &str, label: &str) -> Result<Vec<String>, DbError> {
        let mut statement = conn.prepare(sql)?;
        let width = statement.column_count();
        let mut found = statement.query([])?;
        let mut lines = Vec::new();
        while let Some(row) = found.next()? {
            let mut line = label.to_string();
            for index in 0..width {
                let value: rusqlite::types::Value = row.get(index)?;
                let text = match value {
                    rusqlite::types::Value::Text(text) => text,
                    other => format!("{other:?}"),
                };
                if !line.is_empty() {
                    line.push('|');
                }
                line.push_str(&text);
            }
            lines.push(line);
        }
        Ok(lines)
    }
}
