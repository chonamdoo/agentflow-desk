use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use thiserror::Error;

const AF_DELEGATION_APPROVALS_MIGRATION: &str = "20261126121645_af_delegation_approvals_run_step";
const AF_DELEGATION_APPROVALS_MILLIS: i64 = 1_795_695_405_000;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("drizzle migrations directory not found")]
    MigrationsNotFound,
    #[error("foreign key check failed after migrations: {0}")]
    ForeignKeyCheck(String),
    #[error("not found: {code}: {message}")]
    NotFound { code: &'static str, message: String },
    #[error("invalid argument: {code}: {message}")]
    InvalidInput { code: &'static str, message: String },
    #[error("conflict: {code}: {message}")]
    Conflict { code: &'static str, message: String },
    #[error("forbidden: {code}: {message}")]
    Forbidden { code: &'static str, message: String },
    #[error("database mutex poisoned")]
    Poisoned,
}

#[derive(Clone)]
pub struct DeskDb {
    pub(crate) conn: Arc<Mutex<Connection>>,
    pub(crate) path: Option<PathBuf>,
}

impl DeskDb {
    pub fn open(db_path: &Path, migrations_dir: Option<&Path>) -> Result<Self, DbError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        init_connection(&conn, migrations_dir)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: Some(db_path.to_path_buf()),
        })
    }

    pub fn open_in_memory(migrations_dir: Option<&Path>) -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        init_connection(&conn, migrations_dir)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: None,
        })
    }

    pub fn data_dir(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }

    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        f(&guard)
    }

    pub fn close(&self) -> Result<(), DbError> {
        if self.path.is_none() {
            return Ok(());
        }
        let guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        let _ = guard.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok(())
    }
}

pub fn find_migrations_dir(explicit: Option<&Path>) -> Result<PathBuf, DbError> {
    if let Some(dir) = explicit
        && dir.is_dir()
    {
        return Ok(dir.to_path_buf());
    }
    if let Ok(env_dir) = std::env::var("AFDESK_MIGRATIONS_DIR") {
        let p = PathBuf::from(env_dir.trim());
        if !p.as_os_str().is_empty() && p.is_dir() {
            return Ok(p);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("drizzle"));
        candidates.push(cwd.join("apps/server/drizzle"));
        candidates.push(cwd.join("app/apps/server/drizzle"));
        candidates.push(cwd.join("../app/apps/server/drizzle"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("drizzle"));
        candidates.push(dir.join("../drizzle"));
        candidates.push(dir.join("../../app/apps/server/drizzle"));
        candidates.push(dir.join("../../../app/apps/server/drizzle"));
    }
    if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
        let base = PathBuf::from(manifest);
        candidates.push(base.join("../../../app/apps/server/drizzle"));
    }
    for cand in candidates {
        if cand.is_dir() {
            return Ok(cand);
        }
    }
    Err(DbError::MigrationsNotFound)
}

fn init_connection(conn: &Connection, migrations_dir: Option<&Path>) -> Result<(), DbError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = OFF;
         PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -2000;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA journal_size_limit = 33554432;
         PRAGMA mmap_size = 0;
         PRAGMA temp_store = FILE;",
    )?;

    let dir = find_migrations_dir(migrations_dir)?;
    reconcile_pre_applied_af_delegation_approval_columns(conn, &dir)?;
    apply_drizzle_migrations(conn, &dir)?;

    let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check;")?;
    let mut fk_rows = fk_stmt.query([])?;
    if let Some(first) = fk_rows.next()? {
        let table: String = first.get(0).unwrap_or_default();
        return Err(DbError::ForeignKeyCheck(format!("table={table}")));
    }
    drop(fk_rows);
    drop(fk_stmt);

    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    crate::write_sessions::repair_empty_waiting_sessions_on_conn(conn)?;
    crate::write_sessions::repair_duplicate_empty_role_sessions_on_conn(conn)?;
    Ok(())
}

fn has_table(conn: &Connection, name: &str) -> Result<bool, DbError> {
    let hit: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    Ok(hit.is_some())
}

fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "PRAGMA table_info(\"{}\")",
        table.replace('"', "")
    ))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut cols = HashSet::new();
    for r in rows {
        cols.insert(r?);
    }
    Ok(cols)
}

fn reconcile_pre_applied_af_delegation_approval_columns(
    conn: &Connection,
    migrations_dir: &Path,
) -> Result<(), DbError> {
    let sql_path = migrations_dir
        .join(AF_DELEGATION_APPROVALS_MIGRATION)
        .join("migration.sql");
    if !sql_path.is_file() {
        return Ok(());
    }
    if !has_table(conn, "af_delegation_approvals")? || !has_table(conn, "__drizzle_migrations")? {
        return Ok(());
    }
    let cols = table_columns(conn, "af_delegation_approvals")?;
    if !cols.contains("run_id") && !cols.contains("step_id") {
        return Ok(());
    }
    if !cols.contains("run_id") {
        conn.execute_batch("ALTER TABLE af_delegation_approvals ADD COLUMN run_id TEXT;")?;
    }
    if !cols.contains("step_id") {
        conn.execute_batch("ALTER TABLE af_delegation_approvals ADD COLUMN step_id TEXT;")?;
    }
    let sql_text = fs::read_to_string(&sql_path)?;
    let hash = sha256_hex(sql_text.as_bytes());
    let mig_cols = table_columns(conn, "__drizzle_migrations")?;
    if mig_cols.contains("name") {
        let existing: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM __drizzle_migrations WHERE name = ?1 OR hash = ?2 LIMIT 1",
                params![AF_DELEGATION_APPROVALS_MIGRATION, hash],
                |r| r.get(0),
            )
            .optional()?;
        if existing.is_none() {
            conn.execute(
                "INSERT INTO __drizzle_migrations (hash, created_at, name, applied_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    hash,
                    AF_DELEGATION_APPROVALS_MILLIS,
                    AF_DELEGATION_APPROVALS_MIGRATION,
                    Utc::now().to_rfc3339(),
                ],
            )?;
        }
    } else {
        let existing: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM __drizzle_migrations WHERE hash = ?1 LIMIT 1",
                params![hash],
                |r| r.get(0),
            )
            .optional()?;
        if existing.is_none() {
            conn.execute(
                "INSERT INTO __drizzle_migrations (hash, created_at) VALUES (?1, ?2)",
                params![hash, AF_DELEGATION_APPROVALS_MILLIS],
            )?;
        }
    }
    Ok(())
}

fn apply_drizzle_migrations(conn: &Connection, migrations_dir: &Path) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS __drizzle_migrations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            hash TEXT NOT NULL,
            created_at NUMERIC
        );",
    )?;
    let existing_cols = table_columns(conn, "__drizzle_migrations")?;
    if !existing_cols.contains("name") {
        conn.execute_batch("ALTER TABLE __drizzle_migrations ADD COLUMN name TEXT;")?;
    }
    if !existing_cols.contains("applied_at") {
        conn.execute_batch("ALTER TABLE __drizzle_migrations ADD COLUMN applied_at TEXT;")?;
    }

    let mut applied_hashes = HashSet::new();
    let mut applied_names = HashSet::new();
    {
        let mut stmt = conn.prepare("SELECT hash, name FROM __drizzle_migrations")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if let Ok(h) = row.get::<_, String>(0) {
                applied_hashes.insert(h);
            }
            if let Ok(Some(n)) = row.get::<_, Option<String>>(1) {
                applied_names.insert(n);
            }
        }
    }

    let mut folders = Vec::new();
    for entry in fs::read_dir(migrations_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == "meta" {
            continue;
        }
        let sql_path = path.join("migration.sql");
        if sql_path.is_file() {
            folders.push((name.to_string(), sql_path));
        }
    }
    folders.sort_by(|a, b| a.0.cmp(&b.0));

    for (idx, (name, sql_path)) in folders.into_iter().enumerate() {
        let sql_text = fs::read_to_string(&sql_path)?;
        let hash = sha256_hex(sql_text.as_bytes());
        if applied_hashes.contains(&hash) || applied_names.contains(&name) {
            continue;
        }

        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let apply_res = (|| -> Result<(), DbError> {
            for stmt_sql in sql_text.split("--> statement-breakpoint") {
                let trimmed = stmt_sql.trim();
                if !trimmed.is_empty() {
                    conn.execute_batch(trimmed)?;
                }
            }
            let created_at = (idx as i64) + 1;
            conn.execute(
                "INSERT INTO __drizzle_migrations (hash, created_at, name, applied_at) VALUES (?1, ?2, ?3, ?4)",
                params![hash, created_at, name, Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })();
        match apply_res {
            Ok(()) => conn.execute_batch("COMMIT;")?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}
