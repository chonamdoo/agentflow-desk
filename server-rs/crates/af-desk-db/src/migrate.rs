#[cfg(any(test, feature = "test-support"))]
mod template;

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub use af_desk_db_core::DbError;
use af_desk_db_core::{DbHandle, add_column_if_missing, has_table, table_columns};
use chrono::Utc;
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};

const AF_DELEGATION_APPROVALS_MIGRATION: &str = "20261126121645_af_delegation_approvals_run_step";
const LIMIT_RESUME_NOTIFICATIONS_MIGRATION: &str = "20261231090000_session_limit_notifications";
const DB_SIDECAR_SUFFIXES: &[&str] = &["-wal", "-shm", "-journal"];
const RETIRED_MIGRATIONS: &[&str] = &[
    "20261122163108_af_project_bindings",
    "20261122163913_snapshot_pagination_indexes",
    "20261123005307_af_session_fields",
    "20261124183124_p4_p45_bot_platform",
    "20261217100000_provider_account_key_generations",
    "20261217110000_provider_account_key_registration_ids",
    "20261222060000_completion_check_chains",
    "20270102220000_turn_delivery_state",
];
const AF_DELEGATION_APPROVALS_MILLIS: i64 = 1_795_695_405_000;

pub use af_desk_db_core::ProtectedLoginDirs;

#[derive(Clone)]
pub struct DeskDb {
    pub(crate) personal_assist_ready: bool,
    pub(crate) personal_boot_cleanup_done: bool,
    pub(crate) handle: DbHandle,
    pub(crate) search_conn: Arc<Mutex<Option<Connection>>>,
    pub(crate) search_closed: Arc<AtomicBool>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) migrations_dir: Option<PathBuf>,
    pub(crate) protected_login_dirs: Option<ProtectedLoginDirs>,
}

impl DeskDb {
    pub fn handle(&self) -> &DbHandle {
        &self.handle
    }

    pub fn open(db_path: &Path, migrations_dir: Option<&Path>) -> Result<Self, DbError> {
        Self::open_inner(db_path, migrations_dir, true)
    }

    pub fn open_without_install_origin_init(
        db_path: &Path,
        migrations_dir: Option<&Path>,
    ) -> Result<Self, DbError> {
        Self::open_inner(db_path, migrations_dir, false)
    }

    fn open_inner(
        db_path: &Path,
        migrations_dir: Option<&Path>,
        init_install_origin: bool,
    ) -> Result<Self, DbError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let data_dir = db_path.parent().filter(|p| !p.as_os_str().is_empty());
        let (conn, personal_assist_ready) = if init_install_origin {
            open_connection_with_install_origin(db_path, migrations_dir, data_dir)?
        } else {
            open_connection_plain(db_path, migrations_dir, data_dir)?
        };
        let path = conn
            .path()
            .is_some_and(|file| !file.is_empty())
            .then(|| db_path.to_path_buf());
        Ok(Self {
            personal_assist_ready,
            personal_boot_cleanup_done: false,
            handle: DbHandle::new(conn, Some(db_path.to_path_buf())),
            search_conn: Arc::new(Mutex::new(None)),
            search_closed: Arc::new(AtomicBool::new(false)),
            path,
            migrations_dir: migrations_dir.map(Path::to_path_buf),
            protected_login_dirs: None,
        })
    }

    pub fn open_in_memory(migrations_dir: Option<&Path>) -> Result<Self, DbError> {
        #[cfg(any(test, feature = "test-support"))]
        let (conn, personal_assist_ready) = {
            let (conn, seeded) = template::open_in_memory(migrations_dir)?;
            let ready = if seeded {
                configure_connection(&conn)?;
                finish_connection(&conn, None, false)?
            } else {
                init_connection_with_origin(&conn, migrations_dir, None, None, false)?
            };
            (conn, ready)
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let (conn, personal_assist_ready) = {
            let conn = Connection::open_in_memory()?;
            let ready = init_connection_with_origin(&conn, migrations_dir, None, None, false)?;
            (conn, ready)
        };
        Ok(Self {
            personal_assist_ready,
            personal_boot_cleanup_done: false,
            handle: DbHandle::new(conn, None),
            search_conn: Arc::new(Mutex::new(None)),
            search_closed: Arc::new(AtomicBool::new(false)),
            path: None,
            migrations_dir: migrations_dir.map(Path::to_path_buf),
            protected_login_dirs: None,
        })
    }

    pub fn set_protected_login_dirs(&mut self, resolve: ProtectedLoginDirs) {
        self.protected_login_dirs = Some(resolve);
    }

    pub fn data_dir(&self) -> Option<&Path> {
        self.handle.data_dir()
    }

    pub fn notification_install_origin(&self) -> crate::settings::NotificationInstallOrigin {
        self.with_read_conn(|conn| Ok(crate::write::notification_install_origin_on_conn(conn)))
            .unwrap_or(crate::settings::NotificationInstallOrigin::ExistingOrUnknown)
    }

    pub fn try_read_settings_json_with_reply_style(
        &self,
        data_dir: &Path,
        reply_style_enabled: bool,
    ) -> Result<serde_json::Value, DbError> {
        let origin = self.notification_install_origin();
        crate::settings::try_read_settings_json_with_reply_style_for_origin(
            data_dir,
            reply_style_enabled,
            origin,
        )
    }

    pub fn db_path(&self) -> Option<&Path> {
        self.handle.db_path()
    }

    pub fn idle_millis(&self) -> i64 {
        self.handle.idle_millis()
    }

    pub fn touch_access_time(&self) {
        self.handle.touch_access_time();
    }

    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.handle.with_conn(f)
    }

    pub fn with_read_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.handle.with_read_conn(f)
    }

    #[cfg(feature = "test-support")]
    pub fn set_test_select_counter(
        &self,
        counter: Option<Arc<std::sync::atomic::AtomicU64>>,
    ) -> Result<(), DbError> {
        self.handle.set_select_counter(counter)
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
            drop(slot);
            return self.with_conn(f);
        }
        let conn = match slot.take() {
            Some(conn) => conn,
            None => match open_search_connection(path) {
                Ok(conn) => conn,
                Err(_) => {
                    drop(slot);
                    return self.with_conn(f);
                }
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
        self.handle.try_with_conn_maintenance(f)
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
        self.handle.close_read_pool();
        let guard = self.handle.lock_raw()?;
        let (busy, log, checkpointed): (i64, i64, i64) =
            guard.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        if busy != 0 {
            return Err(DbError::Conflict {
                code: "wal_checkpoint_incomplete",
                message: format!(
                    "WAL checkpoint TRUNCATE blocked on close (busy={busy}, log={log}, checkpointed={checkpointed})"
                ),
            });
        }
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
    let install_origin = if has_existing_schema_before_migration(conn)? {
        Some(af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedExistingInstall)
    } else {
        None
    };
    migrate_directory_with_origin(conn, migrations_dir, install_origin)?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA wal_checkpoint(TRUNCATE);
         PRAGMA journal_mode = DELETE;",
    )?;
    Ok(())
}

enum PreOpenDbState {
    BrandNew,
    Existing,
    Indeterminate,
}

struct StagedDbCleanup {
    path: PathBuf,
}

impl Drop for StagedDbCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        for suffix in DB_SIDECAR_SUFFIXES {
            let mut sidecar = self.path.as_os_str().to_owned();
            sidecar.push(suffix);
            let _ = fs::remove_file(sidecar);
        }
    }
}

fn open_connection_plain(
    db_path: &Path,
    migrations_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<(Connection, bool), DbError> {
    let is_verified_new_install = matches!(
        inspect_pre_open_db_state(db_path, data_dir),
        PreOpenDbState::BrandNew
    ) && are_existing_install_artifacts_absent(data_dir)
        && af_desk_db_base::settings::probe_limit_resume_install_origin(false, false, data_dir)
            == af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedNewInstall;
    if fs::symlink_metadata(db_path).is_ok() {
        let conn = Connection::open(db_path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        reject_unknown_migrations(&conn, migrations_dir)?;
        if has_existing_schema_before_migration(&conn)? {
            let origin_probe =
                af_desk_db_base::settings::probe_limit_resume_install_origin(true, true, data_dir);
            let ready = init_connection_with_origin(
                &conn,
                migrations_dir,
                data_dir,
                Some(origin_probe),
                false,
            )?;
            return Ok((conn, ready));
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        let (conn, seeded) = template::open(db_path, migrations_dir)?;
        let ready = if seeded {
            configure_connection(&conn)?;
            finish_connection(&conn, data_dir, is_verified_new_install)?
        } else {
            init_connection_with_origin(
                &conn,
                migrations_dir,
                data_dir,
                None,
                is_verified_new_install,
            )?
        };
        Ok((conn, ready))
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        let conn = Connection::open(db_path)?;
        let ready = init_connection_with_origin(
            &conn,
            migrations_dir,
            data_dir,
            None,
            is_verified_new_install,
        )?;
        Ok((conn, ready))
    }
}

fn all_sidecars_confirmed_absent(db_path: &Path) -> bool {
    DB_SIDECAR_SUFFIXES.iter().all(|suffix| {
        let mut name = db_path.as_os_str().to_owned();
        name.push(suffix);
        fs::symlink_metadata(name).is_err_and(|err| err.kind() == ErrorKind::NotFound)
    })
}

fn are_existing_install_artifacts_absent(data_dir: Option<&Path>) -> bool {
    let Some(dir) = data_dir else {
        return false;
    };
    ["settings.json", "desk.db", "codeden.db"]
        .iter()
        .all(|filename| {
            fs::symlink_metadata(dir.join(filename))
                .is_err_and(|err| err.kind() == ErrorKind::NotFound)
        })
}

fn inspect_pre_open_db_state(db_path: &Path, data_dir: Option<&Path>) -> PreOpenDbState {
    if data_dir.is_none()
        || db_path == Path::new(":memory:")
        || db_path.as_os_str().as_encoded_bytes().starts_with(b"file:")
    {
        return PreOpenDbState::Indeterminate;
    }
    match fs::symlink_metadata(db_path) {
        Ok(_) => PreOpenDbState::Existing,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if all_sidecars_confirmed_absent(db_path) {
                PreOpenDbState::BrandNew
            } else {
                PreOpenDbState::Indeterminate
            }
        }
        Err(_) => PreOpenDbState::Indeterminate,
    }
}

fn staged_init_path(db_path: &Path, data_dir: &Path) -> PathBuf {
    let stem = db_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("agentflow.db");
    data_dir.join(format!(".{stem}.init-{}.tmp", uuid::Uuid::new_v4()))
}

#[cfg(any(test, feature = "test-support"))]
fn record_seeded_install_origin(
    conn: &Connection,
    origin_probe: af_desk_db_base::settings::LimitResumeInstallOrigin,
) -> Result<(), DbError> {
    if !has_table(conn, "desk_flags")? || !has_table(conn, "session_limit_notifications")? {
        return Ok(());
    }
    let _ = af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(conn, origin_probe)?;
    Ok(())
}

fn verify_fresh_staged_install_origin(
    conn: &Connection,
    origin_probe: af_desk_db_base::settings::LimitResumeInstallOrigin,
) -> Result<(), DbError> {
    if origin_probe == af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        || !has_table(conn, "desk_flags")?
        || !has_table(conn, "session_limit_notifications")?
    {
        return Ok(());
    }
    let recorded = af_desk_db_base::write::read_limit_resume_install_origin_on_conn(conn)?;
    if recorded != origin_probe {
        return Err(DbError::Conflict {
            code: "install_origin_verification_failed",
            message: "Recorded installation origin could not be verified".into(),
        });
    }
    Ok(())
}

fn finalize_staged_connection(conn: Connection) -> Result<(), DbError> {
    let (busy, log, checkpointed): (i64, i64, i64) =
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    if busy != 0 {
        return Err(DbError::Conflict {
            code: "wal_checkpoint_incomplete",
            message: format!(
                "WAL checkpoint TRUNCATE blocked during database initialization (busy={busy}, log={log}, checkpointed={checkpointed})"
            ),
        });
    }
    conn.execute_batch("PRAGMA journal_mode = DELETE;")?;
    conn.close().map_err(|(_, err)| err)?;
    Ok(())
}

fn publish_staged_db_no_overwrite(staged_path: &Path, db_path: &Path) -> Result<bool, DbError> {
    #[cfg(unix)]
    match fs::hard_link(staged_path, db_path) {
        Ok(()) => return Ok(true),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => return Ok(false),
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::Unsupported | ErrorKind::PermissionDenied
            ) => {}
        Err(err) => return Err(err.into()),
    }
    if db_path.try_exists()? {
        return Ok(false);
    }
    fs::rename(staged_path, db_path)?;
    Ok(true)
}

fn open_fresh_staged(
    db_path: &Path,
    migrations_dir: Option<&Path>,
    data_dir: &Path,
    origin_probe: af_desk_db_base::settings::LimitResumeInstallOrigin,
    is_verified_new_install: bool,
) -> Result<Option<(Connection, bool)>, DbError> {
    let staged_path = staged_init_path(db_path, data_dir);
    let _cleanup = StagedDbCleanup {
        path: staged_path.clone(),
    };
    let origin_init = Some(origin_probe);
    #[cfg(any(test, feature = "test-support"))]
    let (staged_conn, personal_assist_ready) = {
        let (conn, seeded) = template::open(&staged_path, migrations_dir)?;
        let ready = if seeded {
            configure_connection(&conn)?;
            record_seeded_install_origin(&conn, origin_probe)?;
            finish_connection(&conn, Some(data_dir), is_verified_new_install)?
        } else {
            init_connection_with_origin(
                &conn,
                migrations_dir,
                Some(data_dir),
                origin_init,
                is_verified_new_install,
            )?
        };
        (conn, ready)
    };
    #[cfg(not(any(test, feature = "test-support")))]
    let (staged_conn, personal_assist_ready) = {
        let conn = Connection::open(&staged_path)?;
        let ready = init_connection_with_origin(
            &conn,
            migrations_dir,
            Some(data_dir),
            origin_init,
            is_verified_new_install,
        )?;
        (conn, ready)
    };
    verify_fresh_staged_install_origin(&staged_conn, origin_probe)?;
    finalize_staged_connection(staged_conn)?;
    #[cfg(not(any(test, feature = "test-support")))]
    fs::File::open(&staged_path)?.sync_all()?;
    if !publish_staged_db_no_overwrite(&staged_path, db_path)? {
        return Ok(None);
    }
    #[cfg(all(unix, not(any(test, feature = "test-support"))))]
    if let Ok(dir_file) = fs::File::open(data_dir) {
        let _ = dir_file.sync_all();
    }
    let conn = Connection::open(db_path)?;
    configure_connection(&conn)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(Some((conn, personal_assist_ready)))
}

fn has_existing_schema_before_migration(conn: &Connection) -> Result<bool, DbError> {
    let has_user_table: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master
             WHERE type = 'table'
               AND name NOT LIKE 'sqlite_%'
               AND name != '__drizzle_migrations'
             LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if has_user_table.is_some() {
        return Ok(true);
    }
    if has_table(conn, "__drizzle_migrations")? {
        let has_migration_row: Option<i64> = conn
            .query_row("SELECT 1 FROM __drizzle_migrations LIMIT 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        return Ok(has_migration_row.is_some());
    }
    Ok(false)
}

fn probe_other_existing_artifacts_for_empty_db(
    db_path: &Path,
    data_dir: Option<&Path>,
) -> af_desk_db_base::settings::LimitResumeInstallOrigin {
    let Some(dir) = data_dir else {
        return af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown;
    };
    let mut found_other_existing = false;
    for filename in ["settings.json", "desk.db", "codeden.db"] {
        let candidate = dir.join(filename);
        if candidate == db_path {
            continue;
        }
        match candidate.try_exists() {
            Ok(true) => found_other_existing = true,
            Ok(false) => {}
            Err(_) => return af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown,
        }
    }
    if found_other_existing {
        af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
    } else {
        af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
    }
}

fn open_existing_with_install_origin(
    db_path: &Path,
    migrations_dir: Option<&Path>,
    data_dir: Option<&Path>,
    force_unknown: bool,
) -> Result<(Connection, bool), DbError> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    reject_unknown_migrations(&conn, migrations_dir)?;
    let has_schema = has_existing_schema_before_migration(&conn)?;
    let origin_probe = if force_unknown {
        af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
    } else if has_schema {
        af_desk_db_base::settings::probe_limit_resume_install_origin(true, true, data_dir)
    } else {
        probe_other_existing_artifacts_for_empty_db(db_path, data_dir)
    };
    #[cfg(any(test, feature = "test-support"))]
    if !has_schema {
        drop(conn);
        let (conn, seeded) = template::open(db_path, migrations_dir)?;
        let ready = if seeded {
            configure_connection(&conn)?;
            record_seeded_install_origin(&conn, origin_probe)?;
            finish_connection(&conn, data_dir, false)?
        } else {
            init_connection_with_origin(&conn, migrations_dir, data_dir, Some(origin_probe), false)?
        };
        return Ok((conn, ready));
    }
    let ready =
        init_connection_with_origin(&conn, migrations_dir, data_dir, Some(origin_probe), false)?;
    Ok((conn, ready))
}

fn open_connection_with_install_origin(
    db_path: &Path,
    migrations_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<(Connection, bool), DbError> {
    match inspect_pre_open_db_state(db_path, data_dir) {
        PreOpenDbState::BrandNew => {
            if let Some(dir) = data_dir {
                let origin_probe = af_desk_db_base::settings::probe_limit_resume_install_origin(
                    false,
                    false,
                    Some(dir),
                );
                let is_verified_new_install = origin_probe
                    == af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedNewInstall
                    && are_existing_install_artifacts_absent(Some(dir));
                if let Some(opened) = open_fresh_staged(
                    db_path,
                    migrations_dir,
                    dir,
                    origin_probe,
                    is_verified_new_install,
                )? {
                    return Ok(opened);
                }
            }
            open_existing_with_install_origin(db_path, migrations_dir, data_dir, false)
        }
        PreOpenDbState::Existing => {
            open_existing_with_install_origin(db_path, migrations_dir, data_dir, false)
        }
        PreOpenDbState::Indeterminate => {
            open_existing_with_install_origin(db_path, migrations_dir, data_dir, true)
        }
    }
}

pub(crate) fn init_connection(
    conn: &Connection,
    migrations_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<bool, DbError> {
    init_connection_with_origin(conn, migrations_dir, data_dir, None, false)
}

fn init_connection_with_origin(
    conn: &Connection,
    migrations_dir: Option<&Path>,
    data_dir: Option<&Path>,
    install_origin: Option<af_desk_db_base::settings::LimitResumeInstallOrigin>,
    is_verified_new_install: bool,
) -> Result<bool, DbError> {
    conn.busy_timeout(Duration::from_secs(5))?;
    reject_unknown_migrations(conn, migrations_dir)?;
    configure_connection(conn)?;
    migrate_directory_with_origin(conn, migrations_dir, install_origin)?;
    finish_connection(conn, data_dir, is_verified_new_install)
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

fn migrate_directory_with_origin(
    conn: &Connection,
    migrations_dir: Option<&Path>,
    install_origin: Option<af_desk_db_base::settings::LimitResumeInstallOrigin>,
) -> Result<(), DbError> {
    let dir = find_migrations_dir(migrations_dir)?;
    reconcile_pre_applied_af_delegation_approval_columns(conn, &dir)?;
    migrate_schema_with_origin(conn, || read_migrations(&dir), install_origin)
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
    crate::remote_trust::ensure_schema(conn)?;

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

fn finish_connection(
    conn: &Connection,
    data_dir: Option<&Path>,
    is_verified_new_install: bool,
) -> Result<bool, DbError> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    crate::subagent_stop::reconcile_subagent_stop_requests_on_boot(conn)?;
    crate::write_sessions::repair_empty_waiting_sessions_on_conn(conn)?;
    crate::write_sessions::repair_orphaned_running_turns_on_conn(conn)?;
    crate::write_sessions::repair_duplicate_empty_role_sessions_on_conn(conn)?;
    crate::write::ensure_policy_actor_tracking_since_on_conn(conn)?;
    crate::write::ensure_notification_install_origin_on_conn(conn, is_verified_new_install)?;
    let _ = crate::write::prune_orphaned_queued_turn_provenance_on_conn(conn)?;
    let _ = crate::write::prune_orphaned_home_bound_turns_on_conn(conn)?;
    af_desk_db_sessions::pm_swarm::work::clear_all_work_request_turn_flags_on_conn(conn)?;
    crate::qa_nodes_leases::rearm_qa_leases_on_conn(conn)?;
    crate::write_bots::backfill_subscription_bot_channel_bindings_on_conn(conn, data_dir)?;
    af_desk_db_bots::bot_workflows::backfill_workflow_definition_versions_on_conn(conn)?;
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
    migrate_schema_with_origin(conn, migrations, None)
}

fn migrate_schema_with_origin<I>(
    conn: &Connection,
    migrations: impl FnOnce() -> Result<I, DbError>,
    install_origin: Option<af_desk_db_base::settings::LimitResumeInstallOrigin>,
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
            if name == LIMIT_RESUME_NOTIFICATIONS_MIGRATION
                && let Some(origin_probe) = install_origin
                && has_table(conn, "desk_flags")?
            {
                let now_ms = Utc::now().timestamp_millis();
                let _ = af_desk_db_base::write::ensure_limit_resume_install_origin_on_tx(
                    conn,
                    origin_probe,
                    now_ms,
                )?;
            }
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
    add_column_if_missing(
        conn,
        &mut cols,
        "usage_ledger",
        "provisional",
        "INTEGER NOT NULL DEFAULT 0",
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

    #[test]
    fn close_returns_error_when_wal_checkpoint_is_busy() {
        let root = template::PrivateDir::new().expect("temp dir");
        let db_path = root.0.join("busy-close.sqlite");
        let db =
            DeskDb::open(&db_path, Some(&crate::test_support::migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "PRAGMA busy_timeout = 0;
                 CREATE TABLE t (id INTEGER PRIMARY KEY);
                 INSERT INTO t VALUES (1);",
            )?;
            Ok(())
        })
        .expect("seed db");
        let reader = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open external reader");
        reader.execute_batch("BEGIN;").expect("begin read tx");
        let _: i64 = reader
            .query_row("SELECT id FROM t;", [], |r| r.get(0))
            .expect("pin wal snapshot");
        let err = db
            .close()
            .expect_err("close must fail when wal_checkpoint is busy");
        assert!(
            err.to_string().contains("wal_checkpoint_incomplete"),
            "{err}"
        );
        reader.execute_batch("COMMIT;").expect("release reader");
        drop(reader);
        db.close().expect("close succeeds once reader releases");
    }

    fn copy_migrations_filtered(
        dest: &Path,
        include: impl Fn(&str) -> bool,
        override_sql: impl Fn(&str, String) -> String,
    ) {
        let src = crate::test_support::migrations_dir();
        for entry in fs::read_dir(&src).expect("read migrations dir") {
            let entry = entry.expect("migration entry");
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name == "meta" || !include(name) {
                continue;
            }
            let sql_path = path.join("migration.sql");
            if !sql_path.is_file() {
                continue;
            }
            let target_dir = dest.join(name);
            fs::create_dir_all(&target_dir).expect("create target migration dir");
            let sql = fs::read_to_string(&sql_path).expect("read migration sql");
            fs::write(target_dir.join("migration.sql"), override_sql(name, sql))
                .expect("write target migration sql");
        }
    }

    #[test]
    fn interrupted_fresh_db_creation_never_escalates_install_origin() {
        let root = template::PrivateDir::new().expect("temp dir");
        let data_dir = root.0.join("data");
        let failing_mig = root.0.join("failing-migrations");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        copy_migrations_filtered(
            &failing_mig,
            |_| true,
            |name, mut sql| {
                if name == LIMIT_RESUME_NOTIFICATIONS_MIGRATION {
                    sql.push_str(
                        "\n--> statement-breakpoint\n\
                         INSERT INTO desk_flags (key, value, updated_at) VALUES (NULL, NULL, NULL);",
                    );
                }
                sql
            },
        );

        let db_path = data_dir.join("agentflow.db");
        let err = DeskDb::open(&db_path, Some(&failing_mig))
            .err()
            .expect("failing final migration must abort fresh DB creation");
        assert!(!err.to_string().is_empty());
        assert!(!db_path.exists());
        assert!(
            fs::read_dir(&data_dir)
                .expect("read data dir")
                .next()
                .is_none()
        );

        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open(&db_path, Some(&migrations)).expect("retry fresh open");
        assert_eq!(
            db.read_limit_resume_install_origin().expect("read origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedNewInstall
        );
        let policy = db.resolve_effective_sessions_limit_policy(&data_dir);
        assert_eq!(
            policy,
            af_desk_db_base::settings::EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: af_desk_db_base::settings::LimitResumeMode::Notify,
                explicit_limit_resume_mode: false,
            }
        );
        assert!(!policy.allows_auto_resume());
        db.close().expect("close db");
        drop(db);

        let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen fresh db");
        assert_eq!(
            reopened
                .read_limit_resume_install_origin()
                .expect("read reopened origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedNewInstall
        );
        let reopened_policy = reopened.resolve_effective_sessions_limit_policy(&data_dir);
        assert!(!reopened_policy.allows_auto_resume());
    }

    #[test]
    fn preexisting_empty_db_file_fails_closed_without_escalating_origin() {
        let root = template::PrivateDir::new().expect("temp dir");
        let data_dir = root.0.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let db_path = data_dir.join("agentflow.db");
        fs::File::create(&db_path).expect("create empty db file");

        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open(&db_path, Some(&migrations)).expect("open empty db");
        assert_eq!(
            db.read_limit_resume_install_origin().expect("read origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        let policy = db.resolve_effective_sessions_limit_policy(&data_dir);
        assert_eq!(
            policy,
            af_desk_db_base::settings::EffectiveSessionsLimitPolicy::Withheld(
                af_desk_db_base::settings::LimitResumePolicyBlockReason::InstallOriginUnknown
            )
        );
        assert!(!policy.allows_auto_resume());
        assert!(!policy.transient_auto_retry_enabled());
        db.close().expect("close db");
        drop(db);

        let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen db");
        assert_eq!(
            reopened
                .read_limit_resume_install_origin()
                .expect("reopened origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        let reopened_policy = reopened.resolve_effective_sessions_limit_policy(&data_dir);
        assert!(!reopened_policy.allows_auto_resume());
    }

    #[test]
    fn already_migrated_db_with_lost_or_corrupted_marker_stays_unknown_on_reopen() {
        let root = template::PrivateDir::new().expect("temp dir");
        let migrations = crate::test_support::migrations_dir();

        for (label, seed_settings, corrupt_marker) in [
            ("new-lost", false, false),
            ("existing-lost", true, false),
            ("new-corrupted", false, true),
        ] {
            let data_dir = root.0.join(label);
            fs::create_dir_all(&data_dir).expect("mkdir data");
            if seed_settings {
                fs::write(
                    data_dir.join("settings.json"),
                    r#"{"version":1,"sessions":{"autoRetry":true}}"#,
                )
                .expect("write settings");
            }
            let db_path = data_dir.join("agentflow.db");
            let db = DeskDb::open(&db_path, Some(&migrations)).expect("initial open");
            db.with_conn(|conn| {
                if corrupt_marker {
                    conn.execute(
                        "UPDATE desk_flags SET value = 'corrupted_marker' WHERE key = ?1",
                        [af_desk_db_base::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
                    )?;
                } else {
                    conn.execute(
                        "DELETE FROM desk_flags WHERE key = ?1",
                        [af_desk_db_base::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
                    )?;
                }
                Ok(())
            })
            .expect("mutate origin marker");
            db.close().expect("close db");
            drop(db);

            let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen after loss");
            assert_eq!(
                reopened
                    .read_limit_resume_install_origin()
                    .expect("read lost origin"),
                af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown,
                "{label}"
            );
            let policy = reopened.resolve_effective_sessions_limit_policy(&data_dir);
            assert_eq!(
                policy,
                af_desk_db_base::settings::EffectiveSessionsLimitPolicy::Withheld(
                    af_desk_db_base::settings::LimitResumePolicyBlockReason::InstallOriginUnknown
                ),
                "{label}"
            );
            assert!(!policy.allows_auto_resume(), "{label}");
        }
    }

    #[test]
    fn pre_migration_existing_db_upgrade_records_existing_install_atomically() {
        let root = template::PrivateDir::new().expect("temp dir");
        let data_dir = root.0.join("data");
        let pre_mig = root.0.join("pre-migrations");
        let failing_mig = root.0.join("failing-upgrade");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        copy_migrations_filtered(
            &pre_mig,
            |name| name < LIMIT_RESUME_NOTIFICATIONS_MIGRATION,
            |_, sql| sql,
        );
        copy_migrations_filtered(
            &failing_mig,
            |_| true,
            |name, mut sql| {
                if name == LIMIT_RESUME_NOTIFICATIONS_MIGRATION {
                    sql.push_str(
                        "\n--> statement-breakpoint\n\
                         INSERT INTO desk_flags (key, value, updated_at) VALUES (NULL, NULL, NULL);",
                    );
                }
                sql
            },
        );

        let db_path = data_dir.join("agentflow.db");
        let pre_db = DeskDb::open(&db_path, Some(&pre_mig)).expect("open pre-migration db");
        assert_eq!(
            pre_db
                .read_limit_resume_install_origin()
                .expect("pre origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        pre_db.close().expect("close pre db");
        drop(pre_db);

        assert!(DeskDb::open(&db_path, Some(&failing_mig)).is_err());
        let check_conn = Connection::open(&db_path).expect("inspect rolled back db");
        assert!(!has_table(&check_conn, "session_limit_notifications").expect("check table"));
        assert_eq!(
            af_desk_db_base::write::read_limit_resume_install_origin_on_conn(&check_conn)
                .expect("origin after rollback"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        drop(check_conn);

        let migrations = crate::test_support::migrations_dir();
        let upgraded = DeskDb::open(&db_path, Some(&migrations)).expect("upgrade existing db");
        assert_eq!(
            upgraded
                .read_limit_resume_install_origin()
                .expect("upgraded origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        let policy = upgraded.resolve_effective_sessions_limit_policy(&data_dir);
        assert_eq!(
            policy,
            af_desk_db_base::settings::EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: af_desk_db_base::settings::LimitResumeMode::AutoResume,
                explicit_limit_resume_mode: false,
            }
        );
        assert!(!data_dir.join("settings.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_settings_probe_fails_closed_without_recording_origin() {
        let root = template::PrivateDir::new().expect("temp dir");
        let data_dir = root.0.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let settings_loop = data_dir.join("settings.json");
        std::os::unix::fs::symlink(&settings_loop, &settings_loop).expect("create symlink loop");

        let db_path = data_dir.join("agentflow.db");
        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open(&db_path, Some(&migrations)).expect("open with unreadable probe");
        assert_eq!(
            db.read_limit_resume_install_origin().expect("read origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        let policy = db.resolve_effective_sessions_limit_policy(&data_dir);
        assert!(!policy.allows_auto_resume());
        db.close().expect("close db");
        drop(db);

        fs::remove_file(&settings_loop).expect("remove symlink loop");
        let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen after probe error");
        assert_eq!(
            reopened
                .read_limit_resume_install_origin()
                .expect("reopened origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        let reopened_policy = reopened.resolve_effective_sessions_limit_policy(&data_dir);
        assert!(!reopened_policy.allows_auto_resume());
    }

    #[test]
    fn in_memory_and_plain_open_do_not_record_install_origin() {
        let migrations = crate::test_support::migrations_dir();
        let mem = DeskDb::open_in_memory(Some(&migrations)).expect("open in memory");
        assert_eq!(
            mem.read_limit_resume_install_origin().expect("mem origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );

        let root = template::PrivateDir::new().expect("temp dir");
        let plain = DeskDb::open_without_install_origin_init(
            &root.0.join("agentflow.db"),
            Some(&migrations),
        )
        .expect("open without install origin init");
        assert_eq!(
            plain
                .read_limit_resume_install_origin()
                .expect("plain origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
    }

    #[test]
    fn legacy_sibling_db_and_uri_prevent_new_install_notification_origin() {
        let migrations = crate::test_support::migrations_dir();
        for legacy_name in ["desk.db", "codeden.db"] {
            let root = template::PrivateDir::new().expect("temp dir");
            let data_dir = root.0.join(format!("legacy-{legacy_name}"));
            fs::create_dir_all(&data_dir).expect("mkdir data");
            fs::write(data_dir.join(legacy_name), b"").expect("seed legacy db");
            let db_path = data_dir.join("agentflow.db");
            let db = DeskDb::open(&db_path, Some(&migrations)).expect("open db");
            assert_eq!(
                db.notification_install_origin(),
                crate::settings::NotificationInstallOrigin::ExistingOrUnknown,
                "{legacy_name}"
            );
            let view = db
                .try_read_settings_json_with_reply_style(&data_dir, false)
                .expect("read settings");
            assert_eq!(
                view["notifications"]["categories"]["turn_completed"],
                serde_json::json!(true),
                "{legacy_name}"
            );
            assert!(
                view.pointer("/notifications/sound").is_none(),
                "{legacy_name}"
            );
            db.close().expect("close db");
            drop(db);

            let plain_dir = root.0.join(format!("plain-{legacy_name}"));
            fs::create_dir_all(&plain_dir).expect("mkdir plain data");
            fs::write(plain_dir.join(legacy_name), b"").expect("seed plain legacy db");
            let plain_db = DeskDb::open_without_install_origin_init(
                &plain_dir.join("agentflow.db"),
                Some(&migrations),
            )
            .expect("open plain db");
            assert_eq!(
                plain_db.notification_install_origin(),
                crate::settings::NotificationInstallOrigin::ExistingOrUnknown,
                "plain {legacy_name}"
            );
            plain_db.close().expect("close plain db");
        }
        let uri_root = template::PrivateDir::new().expect("temp dir");
        assert!(matches!(
            inspect_pre_open_db_state(Path::new("file:/tmp/agentflow.db"), Some(&uri_root.0)),
            PreOpenDbState::Indeterminate
        ));
    }

    #[test]
    fn staging_migration_and_legacy_open_preserve_pre_upgrade_origin_without_guessing() {
        let root = template::PrivateDir::new().expect("temp dir");
        let pre_mig = root.0.join("pre-migrations");
        copy_migrations_filtered(
            &pre_mig,
            |name| name < LIMIT_RESUME_NOTIFICATIONS_MIGRATION,
            |_, sql| sql,
        );
        let migrations = crate::test_support::migrations_dir();

        let staged_dir = root.0.join("staged-pre");
        fs::create_dir_all(&staged_dir).expect("mkdir staged");
        let staged_db_path = staged_dir.join("agentflow.db");
        let pre_db = DeskDb::open(&staged_db_path, Some(&pre_mig)).expect("seed pre db");
        pre_db.close().expect("close pre db");
        drop(pre_db);

        let conn = Connection::open(&staged_db_path).expect("open staged conn");
        apply_migrations_to_staging_conn(&conn, Some(&migrations))
            .expect("staging migration succeeds");
        drop(conn);

        let reopened = DeskDb::open(&staged_db_path, Some(&migrations)).expect("reopen staged db");
        assert_eq!(
            reopened
                .read_limit_resume_install_origin()
                .expect("staged origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        let policy = reopened.resolve_effective_sessions_limit_policy(&staged_dir);
        assert!(policy.allows_auto_resume());
        reopened.close().expect("close reopened");
        drop(reopened);

        let lost_dir = root.0.join("staged-lost");
        fs::create_dir_all(&lost_dir).expect("mkdir lost");
        let lost_db_path = lost_dir.join("agentflow.db");
        let lost_db = DeskDb::open(&lost_db_path, Some(&migrations)).expect("seed migrated db");
        lost_db
            .with_conn(|c| {
                c.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [af_desk_db_base::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
                )?;
                Ok(())
            })
            .expect("delete marker");
        lost_db.close().expect("close lost db");
        drop(lost_db);

        let lost_conn = Connection::open(&lost_db_path).expect("open lost conn");
        apply_migrations_to_staging_conn(&lost_conn, Some(&migrations))
            .expect("staging migration on migrated db");
        assert_eq!(
            af_desk_db_base::write::read_limit_resume_install_origin_on_conn(&lost_conn)
                .expect("lost origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        drop(lost_conn);

        let empty_staged_path = root.0.join("empty-staged.db");
        let empty_conn = Connection::open(&empty_staged_path).expect("open empty staged");
        apply_migrations_to_staging_conn(&empty_conn, Some(&migrations))
            .expect("staging migration on empty db");
        assert_eq!(
            af_desk_db_base::write::read_limit_resume_install_origin_on_conn(&empty_conn)
                .expect("empty origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
        drop(empty_conn);

        let legacy_dir = root.0.join("legacy-pre");
        fs::create_dir_all(&legacy_dir).expect("mkdir legacy");
        let legacy_db_path = legacy_dir.join("agentflow.db");
        let legacy_seed =
            DeskDb::open(&legacy_db_path, Some(&pre_mig)).expect("seed legacy pre db");
        legacy_seed.close().expect("close legacy seed");
        drop(legacy_seed);

        let legacy_opened =
            DeskDb::open_without_install_origin_init(&legacy_db_path, Some(&migrations))
                .expect("legacy open upgrades pre db");
        assert_eq!(
            legacy_opened
                .read_limit_resume_install_origin()
                .expect("legacy upgraded origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        legacy_opened.close().expect("close legacy opened");
        drop(legacy_opened);

        let legacy_reopened =
            DeskDb::open(&legacy_db_path, Some(&migrations)).expect("normal boot after legacy");
        assert_eq!(
            legacy_reopened
                .read_limit_resume_install_origin()
                .expect("reopened legacy origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        let legacy_policy = legacy_reopened.resolve_effective_sessions_limit_policy(&legacy_dir);
        assert!(legacy_policy.allows_auto_resume());
        legacy_reopened
            .with_conn(|c| {
                c.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [af_desk_db_base::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
                )?;
                Ok(())
            })
            .expect("delete marker after legacy");
        legacy_reopened.close().expect("close after delete");
        drop(legacy_reopened);

        let legacy_lost =
            DeskDb::open_without_install_origin_init(&legacy_db_path, Some(&migrations))
                .expect("legacy open with lost marker");
        assert_eq!(
            legacy_lost
                .read_limit_resume_install_origin()
                .expect("legacy lost origin"),
            af_desk_db_base::settings::LimitResumeInstallOrigin::Unknown
        );
    }
}
