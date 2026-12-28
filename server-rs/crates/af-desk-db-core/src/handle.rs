use std::collections::HashSet;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

use af_protocol::providers::{KNOWN_PROVIDER_IDS, canonical_provider_id};
use af_redact::{SecretVerdict, inspect_text_for_persistence};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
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
        match counter {
            Some(counter) => {
                guard.authorizer(Some(move |ctx: rusqlite::hooks::AuthContext<'_>| {
                    if matches!(ctx.action, rusqlite::hooks::AuthAction::Select) {
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                    rusqlite::hooks::Authorization::Allow
                }))?
            }
            None => guard.authorizer(
                None::<fn(rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization>,
            )?,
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
}
