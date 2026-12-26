use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use af_protocol::providers::{KNOWN_PROVIDER_IDS, canonical_provider_id};
use af_redact::{SecretVerdict, inspect_text_for_persistence};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::DbError;

pub const BOT_TURN_LOGIN_PREFIX: &str = "bot_turn_login:";

#[derive(Clone)]
pub struct DbHandle {
    conn: Arc<Mutex<Connection>>,
    path: Option<PathBuf>,
    last_access_ms: Arc<AtomicI64>,
}

impl DbHandle {
    pub fn new(conn: Connection, path: Option<PathBuf>) -> Self {
        Self {
            conn: Arc::new(Mutex::new(conn)),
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

    pub fn conn_arc(&self) -> &Arc<Mutex<Connection>> {
        &self.conn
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

pub fn normalize_started_by_value(raw: &Value) -> Value {
    match raw {
        Value::Object(obj) => {
            let mut normalized = obj.clone();
            let raw_kind = obj
                .get("kind")
                .or_else(|| obj.get("type"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let kind = canonical_started_by_kind(raw_kind);
            if !obj.contains_key("kind") {
                normalized.remove("type");
            }
            normalized.insert("kind".to_string(), Value::String(kind.to_string()));
            Value::Object(normalized)
        }
        Value::String(s) => json!({ "kind": canonical_started_by_kind(s) }),
        _ => json!({ "kind": "user" }),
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
            .conn_arc()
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
    }
}
