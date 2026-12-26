#[cfg(any(test, feature = "test-support"))]
mod template;

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::time::Duration;

use chrono::Utc;
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use thiserror::Error;

const AF_DELEGATION_APPROVALS_MIGRATION: &str = "20261126121645_af_delegation_approvals_run_step";
const RETIRED_MIGRATIONS: &[&str] = &[
    "20261122163108_af_project_bindings",
    "20261122163913_snapshot_pagination_indexes",
    "20261123005307_af_session_fields",
    "20261124183124_p4_p45_bot_platform",
    "20261217100000_provider_account_key_generations",
    "20261217110000_provider_account_key_registration_ids",
    "20261222060000_completion_check_chains",
];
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
    #[error(
        "database was created by a newer or different server version: this server knows \
         migrations up to {newest_known}, but the database also has {}; the database was not \
         changed; install that server version again or restore a backup made by this version",
        .unknown.join(", ")
    )]
    UnknownMigrations {
        newest_known: String,
        unknown: Vec<String>,
    },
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
    #[error("forbidden: {code}: {message}")]
    ForbiddenForBot {
        code: &'static str,
        message: String,
        bot_id: String,
    },
    #[error("gone: {code}: {message}")]
    Gone { code: &'static str, message: String },
    #[error("insufficient storage: {code}: {message}")]
    InsufficientStorage { code: &'static str, message: String },
    #[error("capability unavailable: {}: {message}", .capability.id())]
    CapabilityUnavailable {
        capability: af_protocol::capabilities::CapabilityId,
        reason: af_protocol::capabilities::CapabilityUnavailableReason,
        message: String,
    },
    #[error("database mutex poisoned")]
    Poisoned,
}

#[cfg(any(test, feature = "test-support"))]
impl DbError {
    pub fn forbidden_code(&self) -> Option<&'static str> {
        match self {
            Self::Forbidden { code, .. } | Self::ForbiddenForBot { code, .. } => Some(code),
            _ => None,
        }
    }
}

pub type ProtectedLoginDirs = fn(&Path, Option<&str>) -> Vec<String>;

#[derive(Clone)]
pub struct DeskDb {
    pub(crate) personal_assist_ready: bool,
    pub(crate) personal_boot_cleanup_done: bool,
    pub(crate) conn: Arc<Mutex<Connection>>,
    pub(crate) search_conn: Arc<Mutex<Option<Connection>>>,
    pub(crate) search_closed: Arc<AtomicBool>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) migrations_dir: Option<PathBuf>,
    pub(crate) last_access_ms: Arc<AtomicI64>,
    pub(crate) protected_login_dirs: Option<ProtectedLoginDirs>,
}

impl DeskDb {
    pub fn open(db_path: &Path, migrations_dir: Option<&Path>) -> Result<Self, DbError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let data_dir = db_path.parent().filter(|p| !p.as_os_str().is_empty());
        #[cfg(any(test, feature = "test-support"))]
        let (conn, personal_assist_ready) = {
            let (conn, seeded) = template::open(db_path, migrations_dir)?;
            let ready = if seeded {
                configure_connection(&conn)?;
                finish_connection(&conn, data_dir)?
            } else {
                init_connection(&conn, migrations_dir, data_dir)?
            };
            (conn, ready)
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let (conn, personal_assist_ready) = {
            let conn = Connection::open(db_path)?;
            let ready = init_connection(&conn, migrations_dir, data_dir)?;
            (conn, ready)
        };
        Ok(Self {
            personal_assist_ready,
            personal_boot_cleanup_done: false,
            conn: Arc::new(Mutex::new(conn)),
            search_conn: Arc::new(Mutex::new(None)),
            search_closed: Arc::new(AtomicBool::new(false)),
            path: Some(db_path.to_path_buf()),
            migrations_dir: migrations_dir.map(Path::to_path_buf),
            last_access_ms: Arc::new(AtomicI64::new(Utc::now().timestamp_millis())),
            protected_login_dirs: None,
        })
    }

    pub fn open_in_memory(migrations_dir: Option<&Path>) -> Result<Self, DbError> {
        #[cfg(any(test, feature = "test-support"))]
        let (conn, personal_assist_ready) = {
            let (conn, seeded) = template::open_in_memory(migrations_dir)?;
            let ready = if seeded {
                configure_connection(&conn)?;
                finish_connection(&conn, None)?
            } else {
                init_connection(&conn, migrations_dir, None)?
            };
            (conn, ready)
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let (conn, personal_assist_ready) = {
            let conn = Connection::open_in_memory()?;
            let ready = init_connection(&conn, migrations_dir, None)?;
            (conn, ready)
        };
        Ok(Self {
            personal_assist_ready,
            personal_boot_cleanup_done: false,
            conn: Arc::new(Mutex::new(conn)),
            search_conn: Arc::new(Mutex::new(None)),
            search_closed: Arc::new(AtomicBool::new(false)),
            path: None,
            migrations_dir: migrations_dir.map(Path::to_path_buf),
            last_access_ms: Arc::new(AtomicI64::new(Utc::now().timestamp_millis())),
            protected_login_dirs: None,
        })
    }

    pub fn set_protected_login_dirs(&mut self, resolve: ProtectedLoginDirs) {
        self.protected_login_dirs = Some(resolve);
    }

    pub fn data_dir(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }

    pub fn db_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn idle_millis(&self) -> i64 {
        let last = self.last_access_ms.load(Ordering::Acquire);
        Utc::now().timestamp_millis().saturating_sub(last).max(0)
    }

    pub fn touch_access_time(&self) {
        self.last_access_ms
            .store(Utc::now().timestamp_millis(), Ordering::Release);
    }

    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        f(&guard)
    }

    pub(crate) fn with_search_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let Some(path) = self.path.as_deref() else {
            return self.with_conn(f);
        };
        let mut slot = self
            .search_conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.search_closed.load(Ordering::Acquire) {
            return self.with_conn(f);
        }
        let conn = match slot.take() {
            Some(conn) => conn,
            None => match open_search_connection(path) {
                Ok(conn) => conn,
                Err(_) => return self.with_conn(f),
            },
        };
        self.touch_access_time();
        let tx = conn.unchecked_transaction()?;
        let found = f(&tx)?;
        if tx.finish().is_ok() {
            *slot = Some(conn);
        }
        Ok(found)
    }

    pub fn try_with_conn_maintenance<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<Option<T>, DbError> {
        match self.conn.try_lock() {
            Ok(guard) => f(&guard).map(Some),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Poisoned(_)) => Err(DbError::Poisoned),
        }
    }

    pub fn close(&self) -> Result<(), DbError> {
        if self.path.is_none() {
            return Ok(());
        }
        let mut slot = self
            .search_conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.search_closed.store(true, Ordering::Release);
        slot.take();
        drop(slot);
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
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("drizzle"));
        candidates.push(dir.join("../drizzle"));
    }
    if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
        let base = PathBuf::from(manifest);
        candidates.push(base.join("migrations"));
    }
    for cand in candidates {
        if cand.is_dir() {
            return Ok(cand);
        }
    }
    Err(DbError::MigrationsNotFound)
}

pub(crate) fn apply_migrations_to_staging_conn(
    conn: &Connection,
    migrations_dir: Option<&Path>,
) -> Result<(), DbError> {
    conn.execute_batch(
        "PRAGMA foreign_keys = OFF;
         PRAGMA busy_timeout = 5000;",
    )?;
    reject_unknown_migrations(conn, migrations_dir)?;
    migrate_directory(conn, migrations_dir)?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA wal_checkpoint(TRUNCATE);
         PRAGMA journal_mode = DELETE;",
    )?;
    Ok(())
}

pub(crate) fn init_connection(
    conn: &Connection,
    migrations_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<bool, DbError> {
    conn.busy_timeout(Duration::from_secs(5))?;
    reject_unknown_migrations(conn, migrations_dir)?;
    configure_connection(conn)?;
    migrate_directory(conn, migrations_dir)?;
    finish_connection(conn, data_dir)
}

fn open_search_connection(path: &Path) -> Result<Connection, rusqlite::Error> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -2000;
         PRAGMA mmap_size = 0;
         PRAGMA temp_store = FILE;",
    )?;
    Ok(conn)
}

fn configure_connection(conn: &Connection) -> Result<(), DbError> {
    let page_count: i64 = conn
        .query_row("PRAGMA page_count;", [], |r| r.get(0))
        .unwrap_or(1);
    if page_count == 0 {
        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
    }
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

    Ok(())
}

pub fn refuse_unknown_migrations(
    db_path: &Path,
    migrations_dir: Option<&Path>,
) -> Result<(), DbError> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    reject_unknown_migrations(&conn, migrations_dir)
}

fn reject_unknown_migrations(
    conn: &Connection,
    migrations_dir: Option<&Path>,
) -> Result<(), DbError> {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    let checked = check_unknown_migrations(conn, migrations_dir);
    if checked.is_ok() || wal_is_confirmed_empty(conn.path()) {
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    }
    checked
}

fn wal_is_confirmed_empty(db_path: Option<&str>) -> bool {
    db_path.filter(|path| !path.is_empty()).is_some_and(|path| {
        match fs::metadata(format!("{path}-wal")) {
            Ok(meta) => meta.len() == 0,
            Err(err) => err.kind() == ErrorKind::NotFound,
        }
    })
}

fn check_unknown_migrations(
    conn: &Connection,
    migrations_dir: Option<&Path>,
) -> Result<(), DbError> {
    if !has_table(conn, "__drizzle_migrations")? {
        return Ok(());
    }
    let dir = find_migrations_dir(migrations_dir)?;
    let unknown = unknown_migrations(conn, &dir)?;
    if unknown.is_empty() {
        return Ok(());
    }
    let newest_known = read_migrations(&dir)?
        .last()
        .transpose()?
        .map(|migration| migration.name)
        .unwrap_or_default();
    Err(DbError::UnknownMigrations {
        newest_known,
        unknown,
    })
}

pub(crate) fn unknown_migrations(conn: &Connection, dir: &Path) -> Result<Vec<String>, DbError> {
    if !table_columns(conn, "__drizzle_migrations")?.contains("name") {
        return Ok(Vec::new());
    }
    let applied: Vec<(String, String)> = conn
        .prepare("SELECT name, hash FROM __drizzle_migrations WHERE name IS NOT NULL ORDER BY id")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let (known, mut unknown): (Vec<_>, Vec<_>) = applied.into_iter().partition(|(name, _)| {
        RETIRED_MIGRATIONS.contains(&name.as_str())
            || dir.join(name).join("migration.sql").is_file()
    });
    if unknown.is_empty() {
        return Ok(Vec::new());
    }
    for migration in read_migrations(dir)? {
        let Migration { name, sql } = migration?;
        if known.iter().any(|(applied, _)| *applied == name) {
            continue;
        }
        let hash = sha256_hex(sql.as_bytes());
        if let Some(renamed) = unknown.iter().position(|(_, applied)| *applied == hash) {
            unknown.remove(renamed);
        }
    }
    Ok(unknown.into_iter().map(|(name, _)| name).collect())
}

fn migrate_directory(conn: &Connection, migrations_dir: Option<&Path>) -> Result<(), DbError> {
    let dir = find_migrations_dir(migrations_dir)?;
    reconcile_pre_applied_af_delegation_approval_columns(conn, &dir)?;
    migrate_schema(conn, || read_migrations(&dir))
}

fn finish_schema(conn: &Connection) -> Result<(), DbError> {
    ensure_qa_and_room_schema(conn)?;
    ensure_usage_ledger_schema(conn)?;
    ensure_session_initiator_schema(conn)?;
    ensure_items_in_progress_index(conn);
    crate::self_improvement::ensure_self_improvement_schema(conn)?;
    crate::work_items::ensure_work_items_schema(conn)?;
    crate::factory::ensure_factory_spot_check_schema(conn)?;
    crate::subagent_stop::ensure_subagent_stop_schema(conn)?;
    if has_table(conn, "external_connectors")? {
        crate::personal_connections::ensure_schema(conn)?;
        crate::personal_host::ensure_schema(conn)?;
    }
    crate::personal_web_sessions::ensure_schema(conn)?;

    let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check;")?;
    let mut fk_rows = fk_stmt.query([])?;
    while let Some(first) = fk_rows.next()? {
        let table: String = first.get(0)?;
        if table != "personal_assist_server_receipts" {
            return Err(DbError::ForeignKeyCheck(format!("table={table}")));
        }
    }
    Ok(())
}

fn finish_connection(conn: &Connection, data_dir: Option<&Path>) -> Result<bool, DbError> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    crate::subagent_stop::reconcile_subagent_stop_requests_on_boot(conn)?;
    crate::write_sessions::repair_empty_waiting_sessions_on_conn(conn)?;
    crate::write_sessions::repair_orphaned_running_turns_on_conn(conn)?;
    crate::write_sessions::repair_duplicate_empty_role_sessions_on_conn(conn)?;
    crate::write::ensure_policy_actor_tracking_since_on_conn(conn)?;
    let _ = crate::write::prune_orphaned_queued_turn_provenance_on_conn(conn)?;
    let _ = crate::write::prune_orphaned_home_bound_turns_on_conn(conn)?;
    crate::qa_nodes_leases::rearm_qa_leases_on_conn(conn)?;
    crate::write_bots::backfill_subscription_bot_channel_bindings_on_conn(conn, data_dir)?;
    crate::factory::migrate_legacy_project_autonomy_mode_on_conn(conn)?;
    crate::write::migrate_legacy_filesystem_mcp_risk_tier_on_conn(conn)?;
    match crate::personal_assist::ensure_personal_assist_schema(conn) {
        Ok(()) => Ok(true),
        Err(err) => {
            match err {
                DbError::Sqlite(err) => eprintln!(
                    "personal assist schema unavailable: sqlite code {:?}",
                    err.sqlite_error_code()
                ),
                DbError::ForeignKeyCheck(_) => {
                    eprintln!("personal assist schema unavailable: receipt integrity check failed")
                }
                _ => eprintln!("personal assist schema unavailable: initialization failed"),
            }
            Ok(false)
        }
    }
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

struct Migration {
    name: String,
    sql: String,
}

fn read_migrations(
    dir: &Path,
) -> Result<impl Iterator<Item = Result<Migration, DbError>>, DbError> {
    let mut folders = Vec::new();
    for entry in fs::read_dir(dir)? {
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

    Ok(folders.into_iter().map(|(name, path)| {
        Ok(Migration {
            name,
            sql: fs::read_to_string(path)?,
        })
    }))
}

fn migrate_schema<I>(
    conn: &Connection,
    migrations: impl FnOnce() -> Result<I, DbError>,
) -> Result<(), DbError>
where
    I: IntoIterator<Item = Result<Migration, DbError>>,
{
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

    for (idx, migration) in migrations()?.into_iter().enumerate() {
        let Migration {
            name,
            sql: sql_text,
        } = migration?;
        let hash = sha256_hex(sql_text.as_bytes());
        if applied_hashes.contains(&hash) || applied_names.contains(&name) {
            continue;
        }

        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let apply_res = (|| -> Result<(), DbError> {
            for stmt_sql in sql_text.split("--> statement-breakpoint") {
                let trimmed = stmt_sql.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some((tbl, col)) = parse_alter_table_add_column(trimmed)
                    && has_table(conn, &tbl)?
                    && table_columns(conn, &tbl)?.contains(&col)
                {
                    continue;
                }
                conn.execute_batch(trimmed)?;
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
    finish_schema(conn)
}

fn parse_alter_table_add_column(stmt: &str) -> Option<(String, String)> {
    let cleaned = stmt.trim().trim_end_matches(';').trim();
    if cleaned.contains(';') {
        return None;
    }
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    if tokens.len() < 6 {
        return None;
    }
    if !tokens[0].eq_ignore_ascii_case("ALTER")
        || !tokens[1].eq_ignore_ascii_case("TABLE")
        || !tokens[3].eq_ignore_ascii_case("ADD")
        || !tokens[4].eq_ignore_ascii_case("COLUMN")
    {
        return None;
    }
    let table = tokens[2].trim_matches(['`', '"', '[', ']']);
    let col = tokens[5].trim_matches(['`', '"', '[', ']']);
    if table.is_empty() || col.is_empty() {
        return None;
    }
    Some((table.to_string(), col.to_string()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn add_column_if_missing(
    conn: &Connection,
    cols: &mut HashSet<String>,
    table: &str,
    column: &str,
    ddl_type: &str,
) -> Result<(), DbError> {
    if cols.contains(column) {
        return Ok(());
    }
    conn.execute_batch(&format!(
        "ALTER TABLE \"{}\" ADD COLUMN \"{}\" {ddl_type};",
        table.replace('"', ""),
        column.replace('"', "")
    ))?;
    cols.insert(column.to_string());
    Ok(())
}

fn ensure_qa_and_room_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS qa_nodes (
            node_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            label TEXT NOT NULL,
            platforms_json TEXT NOT NULL,
            project_ids_json TEXT NOT NULL DEFAULT '[]',
            state TEXT NOT NULL DEFAULT 'active',
            last_seen_at TEXT,
            last_seen_mono_ms INTEGER,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK (state IN ('active', 'revoked')),
            CHECK (json_valid(platforms_json)),
            CHECK (json_valid(project_ids_json))
        );
        CREATE UNIQUE INDEX IF NOT EXISTS qa_nodes_session_id_uniq ON qa_nodes (session_id);
        CREATE TABLE IF NOT EXISTS qa_job_leases (
            lease_id TEXT PRIMARY KEY,
            request_id TEXT NOT NULL,
            platform TEXT NOT NULL,
            attempt INTEGER NOT NULL,
            node_id TEXT NOT NULL,
            granted_at TEXT NOT NULL,
            expires_mono_ms INTEGER NOT NULL,
            last_heartbeat_at TEXT NOT NULL,
            released_at TEXT,
            state TEXT NOT NULL,
            CHECK (platform IN ('android', 'ios')),
            CHECK (attempt >= 1),
            CHECK (state IN ('active', 'released', 'expired', 'completed'))
        );
        CREATE INDEX IF NOT EXISTS idx_qa_job_leases_attempt ON qa_job_leases (request_id, platform, attempt);
        CREATE INDEX IF NOT EXISTS idx_qa_job_leases_state_exp ON qa_job_leases (state, expires_mono_ms);",
    )?;

    let mut node_cols = table_columns(conn, "qa_nodes")?;
    add_column_if_missing(
        conn,
        &mut node_cols,
        "qa_nodes",
        "last_seen_mono_ms",
        "INTEGER",
    )?;
    add_column_if_missing(
        conn,
        &mut node_cols,
        "qa_nodes",
        "simulators_json",
        "TEXT NOT NULL DEFAULT '[]'",
    )?;

    if has_table(conn, "qa_requests")? {
        let mut req_cols = table_columns(conn, "qa_requests")?;
        add_column_if_missing(
            conn,
            &mut req_cols,
            "qa_requests",
            "participants_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        add_column_if_missing(
            conn,
            &mut req_cols,
            "qa_requests",
            "requested_by_bot_id",
            "TEXT",
        )?;
        add_column_if_missing(conn, &mut req_cols, "qa_requests", "bot_note", "TEXT")?;
        add_column_if_missing(conn, &mut req_cols, "qa_requests", "discarded_at", "TEXT")?;
        add_column_if_missing(conn, &mut req_cols, "qa_requests", "room_id", "TEXT")?;
        add_column_if_missing(
            conn,
            &mut req_cols,
            "qa_requests",
            "expected_artifacts_json",
            "TEXT NOT NULL DEFAULT '{}'",
        )?;
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_qa_requests_room ON qa_requests (room_id);",
        )?;
    }

    if has_table(conn, "qa_attempts")? {
        let mut att_cols = table_columns(conn, "qa_attempts")?;
        add_column_if_missing(conn, &mut att_cols, "qa_attempts", "reason_code", "TEXT")?;
        add_column_if_missing(conn, &mut att_cols, "qa_attempts", "checkout_sha", "TEXT")?;
        add_column_if_missing(
            conn,
            &mut att_cols,
            "qa_attempts",
            "binding_chain_json",
            "TEXT",
        )?;
    }

    ensure_p4_rooms_schema(conn)?;
    Ok(())
}

fn ensure_usage_ledger_schema(conn: &Connection) -> Result<(), DbError> {
    if !has_table(conn, "usage_ledger")? {
        return Ok(());
    }
    let mut cols = table_columns(conn, "usage_ledger")?;
    add_column_if_missing(conn, &mut cols, "usage_ledger", "prefix_sha256", "TEXT")?;
    add_column_if_missing(
        conn,
        &mut cols,
        "usage_ledger",
        "peak_context_tokens",
        "INTEGER",
    )?;
    add_column_if_missing(conn, &mut cols, "usage_ledger", "started_at", "INTEGER")?;
    add_column_if_missing(
        conn,
        &mut cols,
        "usage_ledger",
        "tokens_observed",
        "INTEGER NOT NULL DEFAULT 1",
    )?;
    add_column_if_missing(
        conn,
        &mut cols,
        "usage_ledger",
        "initiator_kind",
        "TEXT NOT NULL DEFAULT 'unknown'",
    )?;
    Ok(())
}

fn ensure_session_initiator_schema(conn: &Connection) -> Result<(), DbError> {
    if !has_table(conn, "sessions")? {
        return Ok(());
    }
    let mut cols = table_columns(conn, "sessions")?;
    add_column_if_missing(
        conn,
        &mut cols,
        "sessions",
        "initiator_kind",
        "TEXT NOT NULL DEFAULT 'unknown'",
    )?;
    Ok(())
}

fn ensure_items_in_progress_index(conn: &Connection) {
    let result: Result<(), DbError> = (|| {
        if has_table(conn, "items")? {
            conn.execute_batch(
                "CREATE INDEX IF NOT EXISTS items_in_progress ON items (session_id, turn_id) WHERE status = 'in_progress';",
            )?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        match err {
            DbError::Sqlite(err) => eprintln!(
                "items_in_progress index unavailable: sqlite code {:?}",
                err.sqlite_error_code()
            ),
            _ => eprintln!("items_in_progress index unavailable: initialization failed"),
        }
    }
}

fn ensure_p4_rooms_schema(conn: &Connection) -> Result<(), DbError> {
    if !has_table(conn, "p4_rooms")? {
        return Ok(());
    }
    let existing_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'p4_rooms' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let needs_check_upgrade = existing_sql
        .as_deref()
        .is_some_and(|sql| !sql.contains("'COMPLETED'") || !sql.contains("'ARCHIVED'"));

    if needs_check_upgrade {
        let existing_cols = table_columns(conn, "p4_rooms")?;
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> Result<(), DbError> {
            conn.execute_batch(
                "DROP TABLE IF EXISTS p4_rooms_migrated;
                CREATE TABLE p4_rooms_migrated (
                    room_id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    mode TEXT NOT NULL,
                    coordinator_bot_id TEXT,
                    state TEXT NOT NULL,
                    turn_owner TEXT,
                    turn_seq INTEGER NOT NULL,
                    turn_deadline INTEGER,
                    policy_epoch INTEGER NOT NULL,
                    max_hops INTEGER NOT NULL,
                    chain_token_budget INTEGER NOT NULL,
                    active_chain_id TEXT,
                    active_turn_body TEXT,
                    active_turn_envelope_xml TEXT,
                    pending_bot_id TEXT,
                    pending_from_bot_id TEXT,
                    pending_delivery_body TEXT,
                    pending_delivery_envelope_xml TEXT,
                    pending_is_lease_retry INTEGER NOT NULL,
                    pending_pipeline_targets_json TEXT NOT NULL,
                    pending_pipeline_index INTEGER NOT NULL,
                    standup_next_index INTEGER NOT NULL,
                    lease_retry_bot_id TEXT,
                    lease_retry_count INTEGER NOT NULL,
                    interrupt_requested INTEGER NOT NULL,
                    ingress_queue_json TEXT NOT NULL,
                    recent_route_timestamps_json TEXT NOT NULL,
                    hops INTEGER NOT NULL DEFAULT 0,
                    archived_at INTEGER,
                    created_at INTEGER NOT NULL DEFAULT 0,
                    updated_at INTEGER NOT NULL DEFAULT 0,
                    preset_id TEXT,
                    CONSTRAINT \"p4_rooms_mode_chk\" CHECK(\"mode\" IN ('pipeline','coordinator','standup')),
                    CONSTRAINT \"p4_rooms_state_chk\" CHECK(\"state\" IN ('IDLE','ROUTING','TURN_ACTIVE','AWAITING_OWNER','HALTED_LOOP','HALTED_BUDGET','ESTOPPED','COMPLETED','ARCHIVED'))
                );",
            )?;
            let target_cols = [
                "room_id",
                "name",
                "mode",
                "coordinator_bot_id",
                "state",
                "turn_owner",
                "turn_seq",
                "turn_deadline",
                "policy_epoch",
                "max_hops",
                "chain_token_budget",
                "active_chain_id",
                "active_turn_body",
                "active_turn_envelope_xml",
                "pending_bot_id",
                "pending_from_bot_id",
                "pending_delivery_body",
                "pending_delivery_envelope_xml",
                "pending_is_lease_retry",
                "pending_pipeline_targets_json",
                "pending_pipeline_index",
                "standup_next_index",
                "lease_retry_bot_id",
                "lease_retry_count",
                "interrupt_requested",
                "ingress_queue_json",
                "recent_route_timestamps_json",
                "hops",
                "archived_at",
                "created_at",
                "updated_at",
                "preset_id",
            ];
            let common: Vec<&str> = target_cols
                .into_iter()
                .filter(|col| existing_cols.contains(*col))
                .collect();
            if !common.is_empty() {
                let col_list = common.join(", ");
                conn.execute_batch(&format!(
                    "INSERT INTO p4_rooms_migrated ({col_list}) SELECT {col_list} FROM p4_rooms;"
                ))?;
            }
            conn.execute_batch(
                "DROP TABLE p4_rooms;
                 ALTER TABLE p4_rooms_migrated RENAME TO p4_rooms;
                 CREATE INDEX IF NOT EXISTS p4_rooms_archived_idx
                   ON p4_rooms (archived_at, room_id)
                   WHERE archived_at IS NOT NULL;",
            )?;
            Ok(())
        })();
        match res {
            Ok(()) => conn.execute_batch("COMMIT;")?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }
    } else {
        let mut room_cols = table_columns(conn, "p4_rooms")?;
        add_column_if_missing(
            conn,
            &mut room_cols,
            "p4_rooms",
            "hops",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        add_column_if_missing(conn, &mut room_cols, "p4_rooms", "archived_at", "INTEGER")?;
        add_column_if_missing(
            conn,
            &mut room_cols,
            "p4_rooms",
            "created_at",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        add_column_if_missing(
            conn,
            &mut room_cols,
            "p4_rooms",
            "updated_at",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        add_column_if_missing(conn, &mut room_cols, "p4_rooms", "preset_id", "TEXT")?;
    }
    if has_table(conn, "p4_room_owner_cards")? {
        let mut card_cols = table_columns(conn, "p4_room_owner_cards")?;
        add_column_if_missing(
            conn,
            &mut card_cols,
            "p4_room_owner_cards",
            "status",
            "TEXT NOT NULL DEFAULT 'pending'",
        )?;
        add_column_if_missing(
            conn,
            &mut card_cols,
            "p4_room_owner_cards",
            "options_json",
            "TEXT",
        )?;
        add_column_if_missing(
            conn,
            &mut card_cols,
            "p4_room_owner_cards",
            "expires_at",
            "INTEGER",
        )?;
        add_column_if_missing(
            conn,
            &mut card_cols,
            "p4_room_owner_cards",
            "committed_action",
            "TEXT",
        )?;
        add_column_if_missing(
            conn,
            &mut card_cols,
            "p4_room_owner_cards",
            "committed_ref",
            "TEXT",
        )?;
        add_column_if_missing(
            conn,
            &mut card_cols,
            "p4_room_owner_cards",
            "evidence_json",
            "TEXT",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("utf-8 git output")
    }

    #[test]
    fn unknown_migration_every_folder_in_git_history_is_still_known() {
        assert_eq!(
            git(&["rev-parse", "--is-shallow-repository"]).trim(),
            "false",
            "full git history is required to prove the retired list"
        );
        let history = git(&[
            "log",
            "-m",
            "--no-renames",
            "--diff-filter=A",
            "--name-only",
            "--format=",
            "HEAD",
            "--",
            ":(top)server-rs/crates/af-desk-db/migrations",
            ":(top)app/apps/server/drizzle",
        ]);
        let dir = crate::test_support::migrations_dir();
        let removed: std::collections::BTreeSet<&str> = history
            .lines()
            .filter_map(|path| path.strip_suffix("/migration.sql"))
            .filter_map(|folder| folder.rsplit('/').next())
            .filter(|name| !dir.join(name).join("migration.sql").is_file())
            .collect();
        assert!(!removed.is_empty(), "git history lists no removed folder");
        let missing: Vec<_> = removed
            .into_iter()
            .filter(|name| !RETIRED_MIGRATIONS.contains(name))
            .collect();
        assert!(
            missing.is_empty(),
            "removed or renamed migrations need a RETIRED_MIGRATIONS entry: {missing:?}"
        );
        for name in RETIRED_MIGRATIONS {
            assert!(
                !dir.join(name).exists(),
                "{name} is retired but still has a folder"
            );
        }
    }

    fn refused_with_checkpoint_disabled(conn: &Connection) -> bool {
        let err = reject_unknown_migrations(conn, Some(&crate::test_support::migrations_dir()))
            .expect_err("unknown migration must be refused");
        assert!(matches!(err, DbError::UnknownMigrations { .. }), "{err}");
        conn.db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
            .expect("read checkpoint setting")
    }

    #[test]
    fn unknown_migration_refusal_checkpoints_on_close_only_without_wal_frames() {
        let root = template::PrivateDir::new().expect("temp dir");
        let crashed = root.0.join("crashed.sqlite");
        crate::test_support::seed_crashed_newer_db(&root.0, &crashed);
        let empty_wal = root.0.join("empty-wal.sqlite");
        let no_wal = root.0.join("no-wal.sqlite");
        fs::copy(&crashed, &empty_wal).expect("copy database");
        fs::copy(&crashed, &no_wal).expect("copy database");
        Connection::open(&no_wal)
            .expect("open copy")
            .execute_batch("PRAGMA journal_mode = DELETE;")
            .expect("leave wal mode");

        for (db_path, wal_len, protected) in [
            (&crashed, None, true),
            (&empty_wal, Some(Some(0)), false),
            (&no_wal, Some(None), false),
        ] {
            let before = crate::test_support::db_file_bytes(db_path);
            let conn = Connection::open(db_path).expect("open database");
            assert_eq!(
                refused_with_checkpoint_disabled(&conn),
                protected,
                "{}",
                db_path.display()
            );
            let open_wal = crate::test_support::db_file_bytes(db_path).1;
            match wal_len {
                Some(expected) => assert_eq!(open_wal.map(|wal| wal.len()), expected),
                None => assert!(open_wal.is_some_and(|wal| !wal.is_empty())),
            }
            drop(conn);
            assert!(
                before == crate::test_support::db_file_bytes(db_path),
                "{} changed",
                db_path.display()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn unknown_migration_refusal_keeps_files_when_wal_metadata_is_unreadable() {
        let root = template::PrivateDir::new().expect("temp dir");
        let db_path = root.0.join("crashed.sqlite");
        crate::test_support::seed_crashed_newer_db(&root.0, &db_path);
        let conn = Connection::open(&db_path).expect("open database");
        assert!(has_table(&conn, "future_only").expect("read through the wal"));
        let wal = root.0.join("crashed.sqlite-wal");
        let held_wal = root.0.join("held-wal");
        fs::rename(&wal, &held_wal).expect("move the open wal");
        std::os::unix::fs::symlink(&wal, &wal).expect("create symlink loop");
        let err = fs::metadata(&wal).expect_err("symlink loop has no metadata");
        assert_ne!(err.kind(), ErrorKind::NotFound);
        let read = |path: &Path| fs::read(path).expect("read file");
        let before = (read(&db_path), read(&held_wal));

        let protected = refused_with_checkpoint_disabled(&conn);
        drop(conn);

        assert!(
            before == (read(&db_path), read(&held_wal)),
            "database files changed"
        );
        assert!(protected);
    }

    #[test]
    fn unknown_migration_refusal_disables_checkpoint_when_database_path_is_unknown() {
        let conn = Connection::open_in_memory().expect("open in memory");
        conn.execute_batch(
            "CREATE TABLE __drizzle_migrations (id INTEGER PRIMARY KEY, hash TEXT, name TEXT);
             INSERT INTO __drizzle_migrations (hash, name) VALUES ('new', 'really_unknown');",
        )
        .expect("seed unknown migration");
        assert!(conn.path().is_none_or(str::is_empty));
        assert!(refused_with_checkpoint_disabled(&conn));
    }

    #[test]
    fn unknown_migration_wal_is_confirmed_empty_only_for_a_known_database_path() {
        let root = template::PrivateDir::new().expect("temp dir");
        let db_path = root.0.join("no-wal.sqlite");
        assert!(wal_is_confirmed_empty(db_path.to_str()));
        assert!(!wal_is_confirmed_empty(None));
        assert!(!wal_is_confirmed_empty(Some("")));
    }
}
