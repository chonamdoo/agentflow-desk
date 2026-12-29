use std::collections::HashSet;
use std::hint::black_box;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};

use af_protocol::providers::{KNOWN_PROVIDER_IDS, canonical_provider_id};
use af_redact::{SecretVerdict, inspect_text_for_persistence};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::DbError;
use crate::models::{ProjectExecution, ProjectMode, ProjectRecord};

pub const BOT_TURN_LOGIN_PREFIX: &str = "bot_turn_login:";
pub const SKILL_SCRIPT_ACTION_PREFIX: &str = "skill_script:";
pub type ProtectedLoginDirs = fn(&Path, Option<&str>) -> Vec<String>;
pub const MAINTENANCE_BATCH_ROWS: usize = 50;
pub const DEFAULT_READ_POOL_SIZE: usize = 4;
pub const PROJECT_SELECT: &str = "SELECT id, kind, name, slug, path, is_git_repo, default_branch, default_provider, default_model, default_effort, autonomy, autonomy_mode, vision_path, factory_limits, kill_switch, timezone, agent_ci_env, execution_backend, pinned, sort_order, github, remote_warning, created_at, updated_at, archived_at, no_comment_policy, default_accounts_json, project_mode, code_scope_globs FROM projects";

pub struct QaArtifactInput<'a> {
    pub request_id: &'a str,
    pub platform: &'a str,
    pub attempt: i64,
    pub artifact_id: &'a str,
    pub rel_path: &'a str,
    pub sha256: &'a str,
    pub bytes: i64,
}

#[cfg(feature = "test-support")]
type SelectCounter = Arc<std::sync::atomic::AtomicU64>;

#[cfg(feature = "test-support")]
type TestConnHook = Arc<dyn Fn(&Connection) -> Result<(), DbError> + Send + Sync>;

struct PooledReadConn {
    conn: Connection,
    #[cfg(feature = "test-support")]
    authorizer_gen: u64,
    #[cfg(feature = "test-support")]
    conn_hook_gen: u64,
}

struct ReadPoolState {
    idle: Vec<PooledReadConn>,
    in_flight: usize,
    opened: usize,
    closed: bool,
}

struct ReadPool {
    path: PathBuf,
    max_size: usize,
    writer_cache_size: i64,
    state: Mutex<ReadPoolState>,
    available: Condvar,
    #[cfg(feature = "test-support")]
    select_counter: Mutex<(u64, Option<SelectCounter>)>,
    #[cfg(feature = "test-support")]
    conn_hooks: Mutex<(u64, Vec<(u64, TestConnHook)>)>,
}

struct ReadPoolCheckout<'a> {
    pool: &'a ReadPool,
    entry: Option<PooledReadConn>,
}

impl Deref for ReadPoolCheckout<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self
            .entry
            .as_ref()
            .expect("read pool checkout active until drop")
            .conn
    }
}

impl Drop for ReadPoolCheckout<'_> {
    fn drop(&mut self) {
        let entry = self.entry.take();
        let (reusable, mut retired) = match entry {
            Some(entry)
                if entry.conn.is_autocommit()
                    || (entry.conn.execute_batch("ROLLBACK;").is_ok()
                        && entry.conn.is_autocommit()) =>
            {
                (Some(entry), None)
            }
            other => (None, other),
        };
        let mut state = self
            .pool
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match reusable {
            Some(entry) if !state.closed => {
                state.idle.push(entry);
                state.in_flight = state.in_flight.saturating_sub(1);
                self.pool.available.notify_one();
                return;
            }
            other => {
                if other.is_some() {
                    retired = other;
                }
                state.opened = state.opened.saturating_sub(1);
            }
        }
        drop(state);
        drop(retired);
        let mut state = self
            .pool
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.in_flight = state.in_flight.saturating_sub(1);
        if state.closed && state.in_flight == 0 {
            self.pool.available.notify_all();
        } else if !state.closed {
            self.pool.available.notify_one();
        }
    }
}

enum ReadConnGuardInner<'a> {
    Pooled(ReadPoolCheckout<'a>),
    Writer(MutexGuard<'a, Connection>),
}

pub struct ReadConnGuard<'a>(ReadConnGuardInner<'a>);

impl Deref for ReadConnGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        match &self.0 {
            ReadConnGuardInner::Pooled(checkout) => checkout,
            ReadConnGuardInner::Writer(guard) => guard,
        }
    }
}

#[cfg(feature = "test-support")]
fn install_select_counter(
    conn: &Connection,
    counter: Option<SelectCounter>,
) -> Result<(), DbError> {
    match counter {
        Some(counter) => conn.authorizer(Some(move |ctx: rusqlite::hooks::AuthContext<'_>| {
            if matches!(ctx.action, rusqlite::hooks::AuthAction::Select) {
                counter.fetch_add(1, Ordering::Relaxed);
            }
            rusqlite::hooks::Authorization::Allow
        }))?,
        None => conn.authorizer(
            None::<fn(rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization>,
        )?,
    }
    Ok(())
}

fn open_read_connection(path: &Path, writer_cache_size: i64) -> Result<Connection, DbError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    let pragmas = format!(
        "PRAGMA query_only = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;
         PRAGMA cache_size = {writer_cache_size};
         PRAGMA mmap_size = 0;
         PRAGMA temp_store = FILE;"
    );
    conn.execute_batch(&pragmas)?;
    let query_only: i64 = conn.query_row("PRAGMA query_only;", [], |r| r.get(0))?;
    if query_only != 1 {
        return Err(DbError::InvalidInput {
            code: "read_pool_not_query_only",
            message: "Read pool connection failed query_only check".to_string(),
        });
    }
    Ok(conn)
}

impl ReadPool {
    fn try_new(writer: &Connection, path: Option<&Path>, max_size: usize) -> Option<Arc<Self>> {
        path.filter(|p| !p.as_os_str().is_empty() && *p != Path::new(":memory:"))?;
        let resolved_path = writer.path().filter(|p| !p.is_empty())?;
        if max_size == 0 {
            return None;
        }
        let is_wal = writer
            .query_row("PRAGMA journal_mode;", [], |r| r.get::<_, String>(0))
            .is_ok_and(|mode| mode.eq_ignore_ascii_case("wal"));
        if !is_wal {
            return None;
        }
        let writer_cache_size = writer
            .query_row("PRAGMA cache_size;", [], |r| r.get::<_, i64>(0))
            .unwrap_or(-2000);
        Some(Arc::new(Self {
            path: PathBuf::from(resolved_path),
            max_size,
            writer_cache_size,
            state: Mutex::new(ReadPoolState {
                idle: Vec::with_capacity(max_size),
                in_flight: 0,
                opened: 0,
                closed: false,
            }),
            available: Condvar::new(),
            #[cfg(feature = "test-support")]
            select_counter: Mutex::new((0, None)),
            #[cfg(feature = "test-support")]
            conn_hooks: Mutex::new((0, Vec::new())),
        }))
    }

    #[cfg(feature = "test-support")]
    fn sync_conn_hooks(&self, entry: &mut PooledReadConn) -> Result<(), DbError> {
        let pending: Vec<(u64, TestConnHook)> = {
            let guard = self
                .conn_hooks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard
                .1
                .iter()
                .filter(|(hook_gen, _)| *hook_gen > entry.conn_hook_gen)
                .map(|(hook_gen, hook)| (*hook_gen, Arc::clone(hook)))
                .collect()
        };
        for (hook_gen, hook) in pending {
            hook(&entry.conn)?;
            entry.conn_hook_gen = hook_gen;
        }
        Ok(())
    }

    #[cfg(feature = "test-support")]
    fn add_conn_hook(&self, hook: TestConnHook) -> Result<(), DbError> {
        let hooks: Vec<(u64, TestConnHook)> = {
            let mut guard = self
                .conn_hooks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.0 = guard.0.saturating_add(1);
            let hook_gen = guard.0;
            guard.1.push((hook_gen, hook));
            guard.1.iter().map(|(g, h)| (*g, Arc::clone(h))).collect()
        };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for entry in &mut state.idle {
            for (hook_gen, hook) in &hooks {
                if *hook_gen > entry.conn_hook_gen {
                    hook(&entry.conn)?;
                    entry.conn_hook_gen = *hook_gen;
                }
            }
        }
        Ok(())
    }

    #[cfg(feature = "test-support")]
    fn retire_failed_entry(&self, entry: PooledReadConn) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.opened = state.opened.saturating_sub(1);
        drop(state);
        drop(entry);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.in_flight = state.in_flight.saturating_sub(1);
        if state.closed && state.in_flight == 0 {
            self.available.notify_all();
        } else if !state.closed {
            self.available.notify_one();
        }
    }

    #[cfg(feature = "test-support")]
    fn sync_select_counter(&self, entry: &mut PooledReadConn) {
        let (target_gen, counter) = {
            let guard = self
                .select_counter
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (guard.0, guard.1.clone())
        };
        if entry.authorizer_gen < target_gen && install_select_counter(&entry.conn, counter).is_ok()
        {
            entry.authorizer_gen = target_gen;
        }
    }

    #[cfg(feature = "test-support")]
    fn set_select_counter(&self, counter: Option<SelectCounter>) {
        let (target_gen, counter_snapshot) = {
            let mut guard = self
                .select_counter
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.0 = guard.0.saturating_add(1);
            guard.1 = counter.clone();
            (guard.0, guard.1.clone())
        };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for entry in &mut state.idle {
            if entry.authorizer_gen < target_gen
                && install_select_counter(&entry.conn, counter_snapshot.clone()).is_ok()
            {
                entry.authorizer_gen = target_gen;
            }
        }
    }

    fn acquire(&self) -> Result<Option<ReadPoolCheckout<'_>>, DbError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if state.closed {
                return Ok(None);
            }
            if let Some(entry) = state.idle.pop() {
                state.in_flight += 1;
                drop(state);
                #[cfg(feature = "test-support")]
                let mut entry = entry;
                #[cfg(feature = "test-support")]
                self.sync_select_counter(&mut entry);
                #[cfg(feature = "test-support")]
                if let Err(err) = self.sync_conn_hooks(&mut entry) {
                    self.retire_failed_entry(entry);
                    return Err(err);
                }
                return Ok(Some(ReadPoolCheckout {
                    pool: self,
                    entry: Some(entry),
                }));
            }
            if state.opened < self.max_size {
                state.opened += 1;
                state.in_flight += 1;
                drop(state);
                match open_read_connection(&self.path, self.writer_cache_size) {
                    Ok(conn) => {
                        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                        if state.closed {
                            state.opened = state.opened.saturating_sub(1);
                            drop(state);
                            drop(conn);
                            let mut state =
                                self.state.lock().unwrap_or_else(PoisonError::into_inner);
                            state.in_flight = state.in_flight.saturating_sub(1);
                            if state.in_flight == 0 {
                                self.available.notify_all();
                            }
                            return Ok(None);
                        }
                        drop(state);
                        #[cfg(feature = "test-support")]
                        let mut entry = PooledReadConn {
                            conn,
                            authorizer_gen: 0,
                            conn_hook_gen: 0,
                        };
                        #[cfg(not(feature = "test-support"))]
                        let entry = PooledReadConn { conn };
                        #[cfg(feature = "test-support")]
                        self.sync_select_counter(&mut entry);
                        #[cfg(feature = "test-support")]
                        if let Err(err) = self.sync_conn_hooks(&mut entry) {
                            self.retire_failed_entry(entry);
                            return Err(err);
                        }
                        return Ok(Some(ReadPoolCheckout {
                            pool: self,
                            entry: Some(entry),
                        }));
                    }
                    Err(err) => {
                        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                        state.opened = state.opened.saturating_sub(1);
                        state.in_flight = state.in_flight.saturating_sub(1);
                        if state.closed && state.in_flight == 0 {
                            self.available.notify_all();
                        } else if !state.closed {
                            self.available.notify_one();
                        }
                        return Err(err);
                    }
                }
            }
            state = self
                .available
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        let retired = std::mem::take(&mut state.idle);
        state.opened = state.opened.saturating_sub(retired.len());
        self.available.notify_all();
        while state.in_flight > 0 {
            state = self
                .available
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(state);
        drop(retired);
    }
}

#[derive(Clone)]
pub struct DbHandle {
    conn: Arc<Mutex<Connection>>,
    read_pool: Option<Arc<ReadPool>>,
    path: Option<PathBuf>,
    last_access_ms: Arc<AtomicI64>,
}

impl DbHandle {
    pub fn new(conn: Connection, path: Option<PathBuf>) -> Self {
        let read_pool = ReadPool::try_new(&conn, path.as_deref(), DEFAULT_READ_POOL_SIZE);
        Self {
            conn: Arc::new(Mutex::new(conn)),
            read_pool,
            path,
            last_access_ms: Arc::new(AtomicI64::new(Utc::now().timestamp_millis())),
        }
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

    pub fn read_conn(&self) -> Result<ReadConnGuard<'_>, DbError> {
        if let Some(pool) = &self.read_pool
            && let Some(checkout) = pool.acquire()?
        {
            self.touch_access_time();
            return Ok(ReadConnGuard(ReadConnGuardInner::Pooled(checkout)));
        }
        let guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        Ok(ReadConnGuard(ReadConnGuardInner::Writer(guard)))
    }

    pub fn with_read_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let guard = self.read_conn()?;
        f(&guard)
    }

    pub fn close_read_pool(&self) {
        if let Some(pool) = &self.read_pool {
            pool.close();
        }
    }

    pub fn with_write_tx<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.with_conn(|conn| with_write_tx(conn, f))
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

    pub fn lock_raw(&self) -> Result<MutexGuard<'_, Connection>, DbError> {
        self.conn.lock().map_err(|_| DbError::Poisoned)
    }

    pub fn recovery_conn(&self) -> Result<MutexGuard<'_, Connection>, DbError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        self.touch_access_time();
        if !conn.is_autocommit() {
            conn.execute_batch("ROLLBACK;")?;
        }
        Ok(conn)
    }

    #[cfg(feature = "test-support")]
    pub fn set_select_counter(
        &self,
        counter: Option<Arc<std::sync::atomic::AtomicU64>>,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        install_select_counter(&guard, counter.clone())?;
        drop(guard);
        if let Some(pool) = &self.read_pool {
            pool.set_select_counter(counter);
        }
        Ok(())
    }

    #[cfg(feature = "test-support")]
    pub fn add_test_conn_hook(
        &self,
        hook: impl Fn(&Connection) -> Result<(), DbError> + Send + Sync + 'static,
    ) -> Result<(), DbError> {
        let hook: TestConnHook = Arc::new(hook);
        let guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        hook(&guard)?;
        drop(guard);
        if let Some(pool) = &self.read_pool {
            pool.add_conn_hook(hook)?;
        }
        Ok(())
    }
}

pub fn with_write_tx<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> Result<T, DbError>,
) -> Result<T, DbError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let val = f(&tx)?;
    tx.commit()?;
    Ok(val)
}

pub fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

pub fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn millis_to_iso_utc(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_default()
}

pub fn set_policy_flag_on_tx(
    tx: &Connection,
    key: &str,
    value: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now_ms],
    )?;
    Ok(())
}

pub fn new_uuid() -> String {
    Uuid::new_v4().to_string()
}

pub fn sha256_lower_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn has_table(conn: &Connection, name: &str) -> Result<bool, DbError> {
    let hit: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    Ok(hit.is_some())
}

pub fn table_exists_on_conn(conn: &Connection, table: &str) -> Result<bool, DbError> {
    let hit: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |r| r.get(0),
    )?;
    Ok(hit)
}

pub fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>, DbError> {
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

pub fn add_column_if_missing(
    conn: &Connection,
    cols: &mut HashSet<String>,
    table: &str,
    col: &str,
    def: &str,
) -> Result<(), DbError> {
    if !cols.contains(col) {
        conn.execute_batch(&format!(
            "ALTER TABLE \"{}\" ADD COLUMN \"{}\" {def};",
            table.replace('"', ""),
            col.replace('"', "")
        ))?;
        cols.insert(col.to_string());
    }
    Ok(())
}

pub fn append_event_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    event_type: &str,
    payload: &Value,
) -> Result<i64, DbError> {
    append_serialized_event_on_conn(conn, session_id, event_type, payload)
}

pub fn append_serialized_event_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    event_type: &str,
    payload: &impl Serialize,
) -> Result<i64, DbError> {
    let payload_str = serde_json::to_string(payload)?;
    let ts = now_iso();
    conn.execute(
        "INSERT INTO events (session_id, type, payload, ts) VALUES (?1, ?2, ?3, ?4)",
        params![session_id, event_type, payload_str, ts],
    )?;
    let seq = conn.last_insert_rowid();
    if let Some(sid) = session_id {
        conn.execute(
            "INSERT INTO session_event_head (session_id, seq, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET
               seq = MAX(session_event_head.seq, excluded.seq),
               updated_at = excluded.updated_at",
            params![sid, seq, now_millis()],
        )?;
    }
    Ok(seq)
}

pub fn normalize_provider_id(id: &str) -> &str {
    canonical_provider_id(id)
}

pub fn is_known_provider_id(id: &str) -> bool {
    KNOWN_PROVIDER_IDS.contains(&id)
}

fn canonical_started_by_kind(raw: &str) -> &'static str {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("human")
        || trimmed.eq_ignore_ascii_case("user")
    {
        "user"
    } else if trimmed.eq_ignore_ascii_case("orchestrator") {
        "orchestrator"
    } else if trimmed.eq_ignore_ascii_case("pm") {
        "pm"
    } else {
        "automation"
    }
}

fn normalize_started_by_kind_entry(val: Option<&Value>) -> Option<&'static str> {
    match val {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(canonical_started_by_kind(s)),
        Some(_) => Some("automation"),
    }
}

pub fn normalize_started_by_value(raw: &Value) -> Value {
    match raw {
        Value::Null => json!({ "kind": "user" }),
        Value::Object(obj) => {
            let mut normalized = obj.clone();
            let kind_entry = normalize_started_by_kind_entry(obj.get("kind"));
            let type_entry = normalize_started_by_kind_entry(obj.get("type"));
            let kind = match (kind_entry, type_entry) {
                (Some("user"), Some(other)) => other,
                (Some(k), _) => k,
                (None, Some(t)) => t,
                (None, None) => "user",
            };
            if kind_entry.is_none() {
                normalized.remove("type");
            }
            normalized.insert("kind".to_string(), Value::String(kind.to_string()));
            Value::Object(normalized)
        }
        Value::String(s) => json!({ "kind": canonical_started_by_kind(s) }),
        _ => json!({ "kind": "automation" }),
    }
}

pub fn check_secret_verdict(verdict: SecretVerdict) -> Result<(), DbError> {
    match verdict {
        SecretVerdict::Clean => Ok(()),
        SecretVerdict::Sensitive { reason } => Err(DbError::InvalidInput {
            code: "secret_detected",
            message: format!("Persistence rejected: {reason}"),
        }),
        SecretVerdict::Indeterminate { reason } => Err(DbError::InvalidInput {
            code: "secret_inspection_indeterminate",
            message: format!("Persistence inspection indeterminate: {reason}"),
        }),
    }
}

pub fn inspect_text_clean(text: &str) -> Result<(), DbError> {
    check_secret_verdict(inspect_text_for_persistence(text))
}

pub fn estop_epoch_on_conn(conn: &Connection) -> Result<i64, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop_epoch' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .as_deref()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerOnlyReason {
    Subscription,
    DirectApi,
}

impl OwnerOnlyReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::Subscription => "subscription_owner_only_required",
            Self::DirectApi => "direct_api_owner_only_chat_required",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Subscription => "Subscription login bots require ownerOnlyChat=true",
            Self::DirectApi => "Direct API bots require ownerOnlyChat=true",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotProviderPreference {
    pub harness: Option<String>,
    pub model: Option<String>,
    pub account_id: Option<String>,
}

pub enum StoredProviderPreference {
    Missing,
    Valid(BotProviderPreference),
    Corrupt,
}

pub fn bot_flag_on_conn(
    conn: &Connection,
    prefix: &str,
    bot_id: &str,
) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1",
            [format!("{prefix}:{bot_id}")],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn stored_provider_preference_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<StoredProviderPreference, DbError> {
    let raw = match bot_flag_on_conn(conn, "bot_provider_pref", bot_id)? {
        Some(raw) => Some(raw),
        None => bot_flag_on_conn(conn, "bot_pref", bot_id)?,
    };
    let Some(raw) = raw else {
        return Ok(StoredProviderPreference::Missing);
    };
    Ok(match serde_json::from_str::<BotProviderPreference>(&raw) {
        Ok(pref) => StoredProviderPreference::Valid(pref),
        Err(_) => StoredProviderPreference::Corrupt,
    })
}

pub fn is_skill_script_action(action_id: &str) -> bool {
    action_id.starts_with(SKILL_SCRIPT_ACTION_PREFIX)
}

pub fn is_estop_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(matches!(
        val.as_deref(),
        Some("1") | Some("true") | Some("on")
    ))
}

pub fn ensure_bot_exec_host_local_ready_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<String, DbError> {
    let exec_host_id: Option<String> = conn
        .query_row(
            "SELECT exec_host_id FROM bots WHERE bot_id = ?1 OR slug = ?1 ORDER BY bot_id = ?1 DESC LIMIT 1",
            [bot_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "bot_not_found",
            message: format!("Bot {bot_id} not found"),
        })?;
    let host_id = exec_host_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("local");
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT kind, label, state FROM bot_exec_hosts WHERE host_id = ?1 LIMIT 1",
            [host_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match row {
        Some((kind, label, state)) => {
            if state != "ready" {
                return Err(DbError::InvalidInput {
                    code: "host_unavailable",
                    message: format!("Execution host {label} ({host_id}) is {state}"),
                });
            }
            if kind != "local" {
                return Err(DbError::InvalidInput {
                    code: "host_unavailable",
                    message: format!(
                        "Execution host {label} ({kind}) requires a remote Nara runner and cannot execute locally"
                    ),
                });
            }
            Ok(host_id.to_string())
        }
        None if host_id == "local" => Ok("local".to_string()),
        None => Err(DbError::InvalidInput {
            code: "host_unavailable",
            message: format!("Execution host {host_id} is not registered or unavailable"),
        }),
    }
}

pub fn parse_json_opt(raw: Option<String>) -> Option<Value> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
}

pub fn row_to_project(row: &Row<'_>) -> rusqlite::Result<ProjectRecord> {
    let kind: String = row.get(1)?;
    let github = parse_json_opt(row.get(20)?);
    let remote_warning = parse_json_opt(row.get(21)?);
    let default_accounts: std::collections::BTreeMap<String, String> = row
        .get::<_, Option<String>>(26)?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let project_mode_raw: String = row.get(27)?;
    let project_mode = ProjectMode::parse(&project_mode_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            27,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Invalid project_mode: {project_mode_raw}"),
            )),
        )
    })?;
    let code_scope_globs = match project_mode {
        ProjectMode::Mixed => row
            .get::<_, Option<String>>(28)?
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .filter(|globs| !globs.is_empty()),
        ProjectMode::Coding | ProjectMode::General => None,
    };
    Ok(ProjectRecord {
        id: row.get(0)?,
        kind,
        name: row.get(2)?,
        slug: row.get(3)?,
        path: row.get(4)?,
        is_git_repo: row.get::<_, i64>(5)? != 0,
        project_mode,
        code_scope_globs,
        default_branch: row.get(6)?,
        default_provider: row.get(7)?,
        default_model: row.get(8)?,
        default_effort: row.get(9)?,
        default_accounts,
        autonomy: row.get(10)?,
        autonomy_mode: row.get(11)?,
        vision_path: row.get(12)?,
        factory_limits: parse_json_opt(row.get(13)?),
        kill_switch: row.get::<_, i64>(14)? != 0,
        timezone: row.get(15)?,
        agent_ci_env: row.get::<_, i64>(16)? != 0,
        no_comment_policy: row.get::<_, i64>(25)? != 0,
        execution: ProjectExecution {
            backend: row.get(17)?,
        },
        pinned: row.get::<_, i64>(18)? != 0,
        sort_order: row.get(19)?,
        github,
        remote_warning,
        created_at: row.get(22)?,
        updated_at: row.get(23)?,
        archived_at: row.get(24)?,
    })
}

pub fn get_project_on_conn(conn: &Connection, id: &str) -> Result<ProjectRecord, DbError> {
    let sql = format!("{PROJECT_SELECT} WHERE id = ?1 LIMIT 1");
    conn.query_row(&sql, [id], row_to_project)
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "project_not_found",
            message: format!("No project {id}"),
        })
}

pub fn is_bot_conversation_unavailable_on_conn(
    conn: &Connection,
    canonical_bot_id: &str,
    conversation_id: &str,
    has_history_purge: bool,
    has_bot_conversations: bool,
) -> Result<bool, DbError> {
    if has_history_purge {
        let purged: bool = conn.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM history_purge
                 WHERE kind = 'bot_conversation' AND owner_id = ?1
             )",
            [conversation_id],
            |r| r.get(0),
        )?;
        if purged {
            return Ok(true);
        }
    }
    if has_bot_conversations {
        let sql = if has_history_purge {
            "SELECT EXISTS(
                 SELECT 1 FROM bot_conversations
                 WHERE conversation_id = ?1
                   AND (archived_at IS NOT NULL OR bot_id != ?2)
             )"
        } else {
            "SELECT EXISTS(
                 SELECT 1 FROM bot_conversations
                 WHERE conversation_id = ?1 AND bot_id != ?2
             )"
        };
        let blocked: bool =
            conn.query_row(sql, params![conversation_id, canonical_bot_id], |r| {
                r.get(0)
            })?;
        if blocked {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn resolve_default_bot_conversation_id_on_conn(
    conn: &Connection,
    canonical_bot_id: &str,
) -> Result<String, DbError> {
    let base = format!("conv-{canonical_bot_id}");
    let has_history_purge = table_exists_on_conn(conn, "history_purge")?;
    let has_bot_conversations = table_exists_on_conn(conn, "bot_conversations")?;
    if !is_bot_conversation_unavailable_on_conn(
        conn,
        canonical_bot_id,
        &base,
        has_history_purge,
        has_bot_conversations,
    )? {
        return Ok(base);
    }

    let prefix = format!("{base}-");
    let prefix_hi = format!("{base}.");
    let mut unavailable = HashSet::<String>::new();
    if has_history_purge {
        let mut stmt = conn.prepare(
            "SELECT owner_id FROM history_purge
             WHERE kind = 'bot_conversation' AND owner_id >= ?1 AND owner_id < ?2",
        )?;
        let rows = stmt
            .query_map(params![&prefix, &prefix_hi], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        unavailable.extend(rows);
    }
    if has_bot_conversations {
        let sql = if has_history_purge {
            "SELECT conversation_id FROM bot_conversations
             WHERE conversation_id >= ?1 AND conversation_id < ?2
               AND (archived_at IS NOT NULL OR bot_id != ?3)"
        } else {
            "SELECT conversation_id FROM bot_conversations
             WHERE conversation_id >= ?1 AND conversation_id < ?2 AND bot_id != ?3"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(params![&prefix, &prefix_hi, canonical_bot_id], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        unavailable.extend(rows);
    }

    let mut generation: u64 = 2;
    loop {
        let candidate = format!("{prefix}{generation}");
        if !unavailable.contains(&candidate) {
            return Ok(candidate);
        }
        generation = generation.saturating_add(1);
    }
}

pub fn ct_eq_hex_64(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != 64 || bb.len() != 64 {
        return false;
    }
    let mut diff: u8 = 0;
    for idx in 0..64 {
        diff |= black_box(ab[idx]) ^ black_box(bb[idx]);
    }
    black_box(diff) == 0
}

pub fn allowed_projects_param(allowed_project_ids: Option<&[String]>) -> Option<String> {
    allowed_project_ids.map(|ids| json!(ids).to_string())
}

pub fn listed_in_param(project_expr: &str, param: usize) -> String {
    format!("(?{param} IS NULL OR {project_expr} IN (SELECT value FROM json_each(?{param})))")
}

pub fn in_allowed_projects(project_expr: &str, param: usize) -> String {
    listed_in_param(&format!("COALESCE(TRIM({project_expr}), '')"), param)
}

pub fn row_or_session_project(table: &str) -> String {
    format!(
        "COALESCE(NULLIF(TRIM({table}.project_id), ''), \
         (SELECT project_id FROM sessions WHERE sessions.id = {table}.session_id))"
    )
}

pub fn row_or_session_in_allowed_projects(table: &str, param: usize) -> String {
    in_allowed_projects(&row_or_session_project(table), param)
}

pub fn inbox_in_allowed_projects(param: usize) -> String {
    format!(
        "(?{param} IS NULL OR (COALESCE(TRIM(inbox_items.project_id), '') != '' \
         AND {} AND (inbox_items.session_id IS NULL \
         OR COALESCE((SELECT TRIM(project_id) FROM sessions WHERE sessions.id = inbox_items.session_id), '') = '' \
         OR {})))",
        in_allowed_projects("inbox_items.project_id", param),
        session_in_allowed_projects("inbox_items.session_id", param)
    )
}

pub fn bot_in_allowed_projects(bot_expr: &str, param: usize) -> String {
    in_allowed_projects(
        &format!("(SELECT value FROM desk_flags WHERE key = 'bot_project_id:' || {bot_expr})"),
        param,
    )
}

pub fn session_in_allowed_projects(session_expr: &str, param: usize) -> String {
    listed_in_param(
        &format!(
            "(SELECT COALESCE(TRIM(project_id), '') FROM sessions WHERE sessions.id = {session_expr})"
        ),
        param,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_write_tx_rolls_back_on_error() {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, val TEXT);")
            .expect("schema");
        let handle = DbHandle::new(conn, None);
        let res: Result<(), DbError> = handle.with_write_tx(|tx| {
            tx.execute("INSERT INTO t (id, val) VALUES (1, 'a')", [])?;
            Err(DbError::Conflict {
                code: "abort",
                message: "force rollback".to_string(),
            })
        });
        assert!(res.is_err());
        let count: i64 = handle
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))?))
            .expect("count");
        assert_eq!(count, 0);
    }

    #[test]
    fn with_write_tx_rolls_back_on_panic() {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, val TEXT);")
            .expect("schema");
        let handle = DbHandle::new(conn, None);
        let handle_clone = handle.clone();
        let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _ = handle_clone.with_write_tx::<()>(|tx| {
                tx.execute("INSERT INTO t (id, val) VALUES (2, 'b')", [])
                    .expect("insert");
                panic!("boom");
            });
        }));
        assert!(panic_res.is_err());
        let conn_guard = handle
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count: i64 = conn_guard
            .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
            .expect("count");
        assert_eq!(count, 0);
    }

    #[test]
    fn with_write_tx_commits_on_ok() {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, val TEXT);")
            .expect("schema");
        let handle = DbHandle::new(conn, None);
        handle
            .with_write_tx(|tx| {
                tx.execute("INSERT INTO t (id, val) VALUES (3, 'c')", [])?;
                Ok(())
            })
            .expect("commit");
        let count: i64 = handle
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))?))
            .expect("count");
        assert_eq!(count, 1);
    }

    #[test]
    fn schema_and_helper_primitives_work_on_conn() {
        let conn = Connection::open_in_memory().expect("open");
        assert!(!has_table(&conn, "sample").expect("has_table"));
        conn.execute_batch("CREATE TABLE sample (id INTEGER PRIMARY KEY);")
            .expect("create");
        assert!(has_table(&conn, "sample").expect("has_table"));
        assert!(table_exists_on_conn(&conn, "sample").expect("exists"));
        let mut cols = table_columns(&conn, "sample").expect("cols");
        assert!(cols.contains("id"));
        add_column_if_missing(&conn, &mut cols, "sample", "note", "TEXT").expect("add");
        assert!(
            table_columns(&conn, "sample")
                .expect("cols")
                .contains("note")
        );
        assert_eq!(
            normalize_started_by_value(&json!("human")),
            json!({ "kind": "user" })
        );
        assert_eq!(
            normalize_started_by_value(&json!({ "type": "pm" })),
            json!({ "kind": "pm" })
        );
        assert_eq!(
            normalize_started_by_value(&Value::Null),
            json!({ "kind": "user" })
        );
        assert_eq!(
            normalize_started_by_value(&json!({ "kind": 123 })),
            json!({ "kind": "automation" })
        );
        assert_eq!(
            normalize_started_by_value(&json!({ "type": true })),
            json!({ "kind": "automation" })
        );
        assert_eq!(
            normalize_started_by_value(&json!([1, 2])),
            json!({ "kind": "automation" })
        );
        assert_eq!(
            normalize_started_by_value(&json!(42)),
            json!({ "kind": "automation" })
        );
        assert_eq!(
            normalize_started_by_value(&json!(true)),
            json!({ "kind": "automation" })
        );
        assert_eq!(
            normalize_started_by_value(&json!({ "kind": null, "type": "automation" })),
            json!({ "kind": "automation" })
        );
        assert_eq!(
            normalize_started_by_value(&json!({ "kind": null, "type": 123 })),
            json!({ "kind": "automation" })
        );
        assert_eq!(
            normalize_started_by_value(&json!({ "kind": "user", "type": 123 })),
            json!({ "kind": "automation", "type": 123 })
        );
        assert_eq!(
            normalize_started_by_value(&json!({ "kind": "user", "type": "automation" })),
            json!({ "kind": "automation", "type": "automation" })
        );
    }

    fn open_wal_temp_db(cache_size: i64) -> (PathBuf, PathBuf, DbHandle) {
        let dir = std::env::temp_dir().join(format!("af-read-pool-{}", new_uuid()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let db_path = dir.join("test.db");
        let conn = Connection::open(&db_path).expect("open wal db");
        conn.execute_batch(&format!(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;
             PRAGMA cache_size = {cache_size};
             CREATE TABLE items (id INTEGER PRIMARY KEY, val TEXT NOT NULL);"
        ))
        .expect("configure wal db");
        let handle = DbHandle::new(conn, Some(db_path.clone()));
        (dir, db_path, handle)
    }

    #[test]
    fn read_pool_fails_closed_on_writes_and_aligns_pragmas() {
        let (dir, _db_path, handle) = open_wal_temp_db(-1024);
        assert!(handle.read_pool.is_some());
        handle
            .with_write_tx(|tx| {
                tx.execute("INSERT INTO items (id, val) VALUES (1, 'seed')", [])?;
                Ok(())
            })
            .expect("seed write");

        handle
            .with_read_conn(|conn| {
                let query_only: i64 = conn.query_row("PRAGMA query_only;", [], |r| r.get(0))?;
                let foreign_keys: i64 = conn.query_row("PRAGMA foreign_keys;", [], |r| r.get(0))?;
                let busy_timeout: i64 = conn.query_row("PRAGMA busy_timeout;", [], |r| r.get(0))?;
                let cache_size: i64 = conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?;
                assert_eq!(query_only, 1);
                assert_eq!(foreign_keys, 1);
                assert_eq!(busy_timeout, 5000);
                assert_eq!(cache_size, -1024);
                let val: String =
                    conn.query_row("SELECT val FROM items WHERE id = 1", [], |r| r.get(0))?;
                assert_eq!(val, "seed");
                assert!(
                    conn.execute("INSERT INTO items (id, val) VALUES (2, 'blocked')", [])
                        .is_err()
                );
                assert!(
                    conn.execute("UPDATE items SET val = 'blocked' WHERE id = 1", [])
                        .is_err()
                );
                assert!(conn.execute_batch("CREATE TABLE nope (id INT);").is_err());
                Ok(())
            })
            .expect("read pool checks");

        handle.close_read_pool();
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pool_does_not_block_on_writer_lock_and_preserves_wal_consistency() {
        let (dir, _db_path, handle) = open_wal_temp_db(-2000);
        handle
            .with_write_tx(|tx| {
                tx.execute("INSERT INTO items (id, val) VALUES (1, 'initial')", [])?;
                Ok(())
            })
            .expect("seed");

        let writer_guard = handle.lock_raw().expect("lock writer");
        writer_guard
            .execute_batch("BEGIN IMMEDIATE; INSERT INTO items (id, val) VALUES (2, 'pending');")
            .expect("begin write");

        let reader_handle = handle.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let rows = reader_handle
                .with_read_conn(|conn| {
                    let mut stmt = conn.prepare("SELECT id, val FROM items ORDER BY id ASC")?;
                    let items = stmt
                        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(items)
                })
                .expect("concurrent read");
            tx.send(rows).expect("send rows");
        });

        let during_write = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("reader must not block on writer mutex");
        assert_eq!(during_write, vec![(1, "initial".to_string())]);
        reader.join().expect("join reader");

        writer_guard.execute_batch("COMMIT;").expect("commit write");
        drop(writer_guard);

        let after_commit = handle
            .with_read_conn(|conn| {
                let mut stmt = conn.prepare("SELECT id, val FROM items ORDER BY id ASC")?;
                let items = stmt
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(items)
            })
            .expect("read after commit");
        assert_eq!(
            after_commit,
            vec![(1, "initial".to_string()), (2, "pending".to_string())]
        );

        handle.close_read_pool();
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pool_falls_back_for_in_memory_and_non_wal_dbs() {
        let mem = Connection::open_in_memory().expect("open mem");
        mem.execute_batch(
            "CREATE TABLE items (id INTEGER PRIMARY KEY); INSERT INTO items VALUES (7);",
        )
        .expect("schema");
        let mem_handle = DbHandle::new(mem, None);
        assert!(mem_handle.read_pool.is_none());
        let id: i64 = mem_handle
            .with_read_conn(|conn| Ok(conn.query_row("SELECT id FROM items", [], |r| r.get(0))?))
            .expect("mem read");
        assert_eq!(id, 7);

        let dir = std::env::temp_dir().join(format!("af-non-wal-{}", new_uuid()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let db_path = dir.join("delete_mode.db");
        let conn = Connection::open(&db_path).expect("open file db");
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE;
             CREATE TABLE items (id INTEGER PRIMARY KEY);
             INSERT INTO items VALUES (9);",
        )
        .expect("schema");
        let file_handle = DbHandle::new(conn, Some(db_path));
        assert!(file_handle.read_pool.is_none());
        let id: i64 = file_handle
            .with_read_conn(|c| Ok(c.query_row("SELECT id FROM items", [], |r| r.get(0))?))
            .expect("delete mode read");
        assert_eq!(id, 9);
        drop(file_handle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pool_recycles_under_saturation_panic_and_close() {
        let (dir, _db_path, handle) = open_wal_temp_db(-2000);
        handle
            .with_write_tx(|tx| {
                tx.execute("INSERT INTO items (id, val) VALUES (1, 'ok')", [])?;
                Ok(())
            })
            .expect("seed");

        let pool = Arc::clone(handle.read_pool.as_ref().expect("pool present"));
        let barrier = Arc::new(std::sync::Barrier::new(DEFAULT_READ_POOL_SIZE));
        let mut threads = Vec::new();
        for idx in 0..(DEFAULT_READ_POOL_SIZE * 2) {
            let h = handle.clone();
            let b = Arc::clone(&barrier);
            threads.push(std::thread::spawn(move || {
                h.with_read_conn(|conn| {
                    if idx < DEFAULT_READ_POOL_SIZE {
                        b.wait();
                    }
                    let val: String =
                        conn.query_row("SELECT val FROM items WHERE id = 1", [], |r| r.get(0))?;
                    assert_eq!(val, "ok");
                    Ok(())
                })
                .expect("pooled read");
            }));
        }
        for t in threads {
            t.join().expect("join reader");
        }
        {
            let state = pool.state.lock().expect("state");
            assert_eq!(state.in_flight, 0);
            assert!(state.opened > 0 && state.opened <= DEFAULT_READ_POOL_SIZE);
            assert_eq!(state.idle.len(), state.opened);
        }

        let panic_handle = handle.clone();
        let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _ = panic_handle.with_read_conn::<()>(|conn| {
                conn.execute_batch("BEGIN;").expect("begin read tx");
                panic!("boom");
            });
        }));
        assert!(panic_res.is_err());
        {
            let state = pool.state.lock().expect("state");
            assert_eq!(state.in_flight, 0);
            assert_eq!(state.idle.len(), state.opened);
        }
        let autocommit = handle
            .with_read_conn(|conn| Ok(conn.is_autocommit()))
            .expect("check autocommit");
        assert!(autocommit);

        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let holder_handle = handle.clone();
        let holder = std::thread::spawn(move || {
            let held = holder_handle.read_conn().expect("hold pooled conn");
            held_tx.send(()).expect("signal held");
            release_rx.recv().expect("wait release");
            drop(held);
        });
        held_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("holder acquired guard");

        let (closed_tx, closed_rx) = std::sync::mpsc::channel();
        let closer_handle = handle.clone();
        let closer = std::thread::spawn(move || {
            closer_handle.close_read_pool();
            closed_tx.send(()).expect("signal closed");
        });
        assert!(
            closed_rx
                .recv_timeout(std::time::Duration::from_millis(100))
                .is_err(),
            "close_read_pool must wait for in_flight guard to drop"
        );
        release_tx.send(()).expect("release guard");
        closed_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("close_read_pool completes after guard drops");
        holder.join().expect("join holder");
        closer.join().expect("join closer");

        {
            let state = pool.state.lock().expect("state");
            assert!(state.closed);
            assert_eq!(state.in_flight, 0);
            assert_eq!(state.opened, 0);
            assert!(state.idle.is_empty());
        }
        let fallback_val: String = handle
            .with_read_conn(|conn| {
                Ok(conn.query_row("SELECT val FROM items WHERE id = 1", [], |r| r.get(0))?)
            })
            .expect("fallback read after close");
        assert_eq!(fallback_val, "ok");

        drop(pool);
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pool_stores_absolute_path_from_relative_input() {
        let dir = std::env::temp_dir().join(format!("af-rel-pool-{}", new_uuid()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let abs_db_path = dir.join("rel.db");
        let cwd = std::env::current_dir().expect("cwd");
        let mut rel_path = PathBuf::new();
        for _ in cwd
            .components()
            .filter(|c| matches!(c, std::path::Component::Normal(_)))
        {
            rel_path.push("..");
        }
        rel_path.push(abs_db_path.strip_prefix("/").expect("strip root"));
        assert!(!rel_path.is_absolute());

        let conn = Connection::open(&rel_path).expect("open relative db");
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE items (id INTEGER PRIMARY KEY, val TEXT NOT NULL);
             INSERT INTO items (id, val) VALUES (1, 'rel-ok');",
        )
        .expect("configure relative wal db");
        let expected_path = PathBuf::from(conn.path().expect("sqlite resolved path"));
        let handle = DbHandle::new(conn, Some(rel_path));
        let pool = handle.read_pool.as_ref().expect("pool present");
        assert!(pool.path.is_absolute());
        assert_eq!(pool.path, expected_path);
        let val: String = handle
            .with_read_conn(|c| {
                Ok(c.query_row("SELECT val FROM items WHERE id = 1", [], |r| r.get(0))?)
            })
            .expect("read via pool");
        assert_eq!(val, "rel-ok");

        handle.close_read_pool();
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pool_fails_closed_when_open_fails() {
        let (dir, db_path, handle) = open_wal_temp_db(-2000);
        let pool = Arc::clone(handle.read_pool.as_ref().expect("pool present"));
        std::fs::remove_file(&db_path).expect("remove db file");

        assert!(handle.read_conn().is_err());
        assert!(handle.with_read_conn(|_| Ok(())).is_err());
        {
            let state = pool.state.lock().expect("state");
            assert_eq!(state.opened, 0);
            assert_eq!(state.in_flight, 0);
        }

        handle.close_read_pool();
        drop(pool);
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
