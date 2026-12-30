use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use af_desk_db_core::{
    BOT_TURN_LOGIN_PREFIX, DbError, DbHandle, is_known_provider_id, new_uuid,
    normalize_provider_id, now_iso, table_exists_on_conn, with_write_tx,
};

pub const MAX_ACCOUNT_DISPLAY_ALIAS_CHARS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountImpactProject {
    pub project_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountImpactScheduledJob {
    pub id: String,
    pub name: String,
    pub bot_id: Option<String>,
    pub schedule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountImpactAutomation {
    pub id: String,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountImpactBlockingWork {
    pub running_turns: u64,
    pub pending_approvals: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountImpactPreservedRecords {
    pub session_count: u64,
    pub usage_record_count: u64,
    pub usage_records_preserved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountImpactCapabilities {
    pub individual_logout_supported: bool,
    pub disconnect_supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountImpactSummary {
    pub account_id: String,
    pub provider: String,
    pub affected_projects: Vec<AccountImpactProject>,
    pub affected_scheduled_jobs: Vec<AccountImpactScheduledJob>,
    pub affected_automations: Vec<AccountImpactAutomation>,
    pub blocking_work: AccountImpactBlockingWork,
    pub preserved_records: AccountImpactPreservedRecords,
    pub capabilities: AccountImpactCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountAuditRecord {
    pub audit_id: String,
    pub at: String,
    pub actor_kind: String,
    pub device_id: Option<String>,
    pub provider: String,
    pub account_id: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub action: String,
    pub outcome: String,
    pub reason_code: Option<String>,
    pub auth_generation: Option<i64>,
}

pub struct AccountAuditInput<'a> {
    pub actor_kind: &'a str,
    pub device_id: Option<&'a str>,
    pub provider: &'a str,
    pub account_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub action: &'a str,
    pub outcome: &'a str,
    pub reason_code: Option<&'a str>,
    pub auth_generation: Option<i64>,
}

pub fn default_account_display_label(default_display_number: i64) -> String {
    let ordinal = default_display_number.max(1);
    format!("계정 {ordinal}")
}

fn parse_reserved_default_number(trimmed: &str) -> Option<i64> {
    let lower = trimmed.to_ascii_lowercase();
    let suffix = trimmed
        .strip_prefix("계정")
        .or_else(|| lower.strip_prefix("account"))
        .map(str::trim)?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    suffix.parse::<i64>().ok().filter(|n| *n > 0)
}

pub fn validate_display_alias_on_conn(
    tx: &Connection,
    provider_kind: &str,
    exclude_account_id: Option<&str>,
    own_default_number: i64,
    raw_alias: &str,
) -> Result<Option<String>, DbError> {
    let trimmed = raw_alias.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_ACCOUNT_DISPLAY_ALIAS_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_account_alias",
            message: format!(
                "Display alias must be at most {MAX_ACCOUNT_DISPLAY_ALIAS_CHARS} characters with no control characters"
            ),
        });
    }
    if let Some(reserved_num) = parse_reserved_default_number(trimmed) {
        if reserved_num != own_default_number {
            return Err(DbError::Conflict {
                code: "account_alias_conflict",
                message: format!(
                    "Display alias '{trimmed}' conflicts with reserved default account numbering"
                ),
            });
        }
        return Ok(None);
    }
    let lower_provider = provider_kind.trim().to_ascii_lowercase();
    let norm_provider = normalize_provider_id(&lower_provider);
    let mut stmt = tx.prepare(
        "SELECT id, provider_kind, label, display_alias, default_display_number
         FROM provider_accounts
         WHERE archived_at IS NULL",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    let needle = trimmed.to_lowercase();
    for row in rows {
        let (other_id, other_kind, other_label, other_alias, other_num) = row?;
        if exclude_account_id == Some(other_id.as_str()) {
            continue;
        }
        if normalize_provider_id(&other_kind.trim().to_ascii_lowercase()) != norm_provider {
            continue;
        }
        let effective = other_alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| other_label.trim());
        let other_default = default_account_display_label(other_num);
        if effective.to_lowercase() == needle || other_default.to_lowercase() == needle {
            return Err(DbError::Conflict {
                code: "account_alias_conflict",
                message: format!(
                    "Display alias '{trimmed}' is already used by another account for '{norm_provider}'"
                ),
            });
        }
    }
    Ok(Some(trimmed.to_string()))
}

pub fn update_project_default_accounts_on_tx(
    tx: &Connection,
    project_id: &str,
    raw_value: &Value,
    now: &str,
) -> Result<(), DbError> {
    let map = raw_value.as_object().ok_or_else(|| DbError::InvalidInput {
        code: "invalid_default_accounts",
        message: "Field 'defaultAccounts' must be a JSON object".to_string(),
    })?;
    let current_raw: String = tx
        .query_row(
            "SELECT default_accounts_json FROM projects WHERE id = ?1",
            [project_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "{}".to_string());
    let mut current: BTreeMap<String, String> =
        serde_json::from_str(&current_raw).unwrap_or_default();
    for (raw_provider, val) in map {
        let lower = raw_provider.trim().to_ascii_lowercase();
        let canonical = normalize_provider_id(&lower).to_string();
        if canonical.is_empty() || !is_known_provider_id(&canonical) {
            return Err(DbError::InvalidInput {
                code: "unknown_provider",
                message: format!("Unknown provider '{raw_provider}' in defaultAccounts"),
            });
        }
        if val.is_null() {
            current.remove(&canonical);
            continue;
        }
        let Some(account_id) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(DbError::InvalidInput {
                code: "invalid_account_id",
                message: format!(
                    "defaultAccounts.{canonical} must be a non-empty account ID string or null"
                ),
            });
        };
        let row: Option<(String, i64, Option<String>)> = tx
            .query_row(
                "SELECT provider_kind, enabled, archived_at FROM provider_accounts WHERE id = ?1 LIMIT 1",
                [account_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((acc_kind, enabled, archived_at)) = row else {
            return Err(DbError::InvalidInput {
                code: "invalid_account_id",
                message: format!("Account '{account_id}' does not exist"),
            });
        };
        if enabled == 0 || archived_at.is_some() {
            return Err(DbError::Conflict {
                code: "account_unavailable",
                message: format!("Account '{account_id}' is disabled or archived"),
            });
        }
        if normalize_provider_id(&acc_kind.trim().to_ascii_lowercase()) != canonical {
            return Err(DbError::InvalidInput {
                code: "invalid_account_id",
                message: format!(
                    "Account '{account_id}' does not belong to provider '{canonical}'"
                ),
            });
        }
        current.insert(canonical, account_id.to_string());
    }
    let encoded = serde_json::to_string(&current)?;
    tx.execute(
        "UPDATE projects SET default_accounts_json = ?1, updated_at = ?2 WHERE id = ?3",
        params![encoded, now, project_id],
    )?;
    Ok(())
}

pub fn clear_account_from_project_defaults_on_tx(
    tx: &Connection,
    account_id: &str,
    now: &str,
) -> Result<usize, DbError> {
    let mut stmt = tx.prepare("SELECT id, default_accounts_json FROM projects")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut updates = Vec::new();
    for row in rows {
        let (project_id, raw) = row?;
        let mut map: BTreeMap<String, String> = serde_json::from_str(&raw).unwrap_or_default();
        let before = map.len();
        map.retain(|_, v| v != account_id);
        if map.len() != before {
            updates.push((project_id, serde_json::to_string(&map)?));
        }
    }
    drop(stmt);
    let cleared = updates.len();
    for (project_id, encoded) in updates {
        tx.execute(
            "UPDATE projects SET default_accounts_json = ?1, updated_at = ?2 WHERE id = ?3",
            params![encoded, now, project_id],
        )?;
    }
    Ok(cleared)
}

fn json_mentions_account_id(raw: &str, account_id: &str) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    value_mentions_account_id(&val, account_id)
}

fn value_mentions_account_id(val: &Value, account_id: &str) -> bool {
    match val {
        Value::Object(map) => map.iter().any(|(k, v)| {
            if matches!(
                k.as_str(),
                "accountId" | "account_id" | "providerAccountId" | "provider_account_id"
            ) && v.as_str() == Some(account_id)
            {
                return true;
            }
            value_mentions_account_id(v, account_id)
        }),
        Value::Array(arr) => arr.iter().any(|v| value_mentions_account_id(v, account_id)),
        _ => false,
    }
}

const RUNNING_TURNS_ON_ACCOUNT_SQL: &str = "SELECT COUNT(*) FROM turns t
     JOIN sessions s ON s.id = t.session_id
     LEFT JOIN desk_flags f ON f.key = ?2 || t.session_id || ':' || t.id
     WHERE CASE WHEN f.key IS NULL THEN s.account_id
                ELSE json_extract(f.value, '$.accountId') END = ?1
       AND t.status IN ('running', 'queued')";

const PENDING_APPROVALS_ON_ACCOUNT_SQL: &str = "SELECT COUNT(*) FROM session_tool_approvals a
     JOIN sessions s ON s.id = a.session_id
     LEFT JOIN desk_flags f ON f.key = ?2 || a.session_id || ':' || a.turn_id
     WHERE CASE WHEN f.key IS NULL THEN s.account_id
                ELSE json_extract(f.value, '$.accountId') END = ?1
       AND a.status = 'pending'";

fn bound_bots_for_account_on_conn(
    conn: &Connection,
    account_id: &str,
) -> Result<Vec<(String, String)>, DbError> {
    if !table_exists_on_conn(conn, "bots")? || !table_exists_on_conn(conn, "provider_bindings")? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    if table_exists_on_conn(conn, "bot_route_steps")? {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT b.bot_id, b.display_name
             FROM bots b
             LEFT JOIN provider_bindings pb ON pb.binding_id = b.binding_id
             LEFT JOIN bot_route_steps brs ON brs.bot_id = b.bot_id
             LEFT JOIN provider_bindings rpb ON rpb.binding_id = brs.binding_id
             WHERE b.state != 'archived'
               AND (pb.account_id = ?1 OR rpb.account_id = ?1)
             ORDER BY b.bot_id ASC",
        )?;
        let rows = stmt.query_map([account_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            out.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT b.bot_id, b.display_name
             FROM bots b
             JOIN provider_bindings pb ON pb.binding_id = b.binding_id
             WHERE b.state != 'archived' AND pb.account_id = ?1
             ORDER BY b.bot_id ASC",
        )?;
        let rows = stmt.query_map([account_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderAccountAuthState {
    Active,
    Missing,
    ProviderMismatch,
    GenerationMismatch,
    Archived,
}

pub fn check_provider_account_auth_generation_on_conn(
    conn: &Connection,
    provider: &str,
    account_id: &str,
    expected_auth_generation: i64,
) -> Result<ProviderAccountAuthState, DbError> {
    let row: Option<(String, i64, Option<String>)> = conn
        .query_row(
            "SELECT provider_kind, auth_generation, archived_at
             FROM provider_accounts
             WHERE id = ?1
             LIMIT 1",
            [account_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((stored_kind, stored_gen, archived_at)) = row else {
        return Ok(ProviderAccountAuthState::Missing);
    };
    let expected_lower = provider.trim().to_ascii_lowercase();
    let stored_lower = stored_kind.trim().to_ascii_lowercase();
    let expected_kind = normalize_provider_id(&expected_lower);
    let stored_kind = normalize_provider_id(&stored_lower);
    if expected_kind != stored_kind {
        return Ok(ProviderAccountAuthState::ProviderMismatch);
    }
    if archived_at.is_some() {
        return Ok(ProviderAccountAuthState::Archived);
    }
    if stored_gen.max(1) != expected_auth_generation {
        return Ok(ProviderAccountAuthState::GenerationMismatch);
    }
    Ok(ProviderAccountAuthState::Active)
}

pub fn record_provider_account_auth_epoch_on_conn(
    tx: &Connection,
    account_id: &str,
    generation: i64,
) -> Result<(), DbError> {
    if !table_exists_on_conn(tx, "provider_account_auth_epochs")? {
        return Ok(());
    }
    let epoch_gen = generation.max(1);
    tx.execute(
        "INSERT INTO provider_account_auth_epochs (account_id, last_generation)
         VALUES (?1, ?2)
         ON CONFLICT(account_id) DO UPDATE SET
             last_generation = MAX(provider_account_auth_epochs.last_generation, excluded.last_generation)",
        params![account_id, epoch_gen],
    )?;
    Ok(())
}

pub fn allocate_provider_account_auth_generation_on_conn(
    tx: &Connection,
    account_id: &str,
) -> Result<i64, DbError> {
    let previous: Option<i64> = if table_exists_on_conn(tx, "provider_account_auth_epochs")? {
        tx.query_row(
            "SELECT last_generation FROM provider_account_auth_epochs WHERE account_id = ?1 LIMIT 1",
            [account_id],
            |r| r.get(0),
        )
        .optional()?
    } else {
        None
    };
    let next = previous.map_or(1, |g| g.max(1).saturating_add(1).max(2));
    record_provider_account_auth_epoch_on_conn(tx, account_id, next)?;
    Ok(next)
}

pub fn retire_rate_limit_windows_on_tx(
    tx: &Connection,
    account_id: &str,
    before_generation: Option<i64>,
    retired_reason: &str,
) -> Result<usize, DbError> {
    if !table_exists_on_conn(tx, "rate_limit_windows")?
        || !table_exists_on_conn(tx, "rate_limit_window_history")?
    {
        return Ok(0);
    }
    let retired = match before_generation {
        Some(next_gen) => {
            tx.execute(
                "INSERT INTO rate_limit_window_history (
                    account_id, provider, auth_generation, window_id, status,
                    used_percent, used_percent_at, resets_at, observed_at,
                    session_id, observation_source, retired_reason
                )
                SELECT account_id, provider, auth_generation, window_id, status,
                       used_percent, used_percent_at, resets_at, observed_at,
                       session_id, observation_source, ?2
                FROM rate_limit_windows
                WHERE account_id = ?1 AND auth_generation < ?3",
                params![account_id, retired_reason, next_gen],
            )?;
            tx.execute(
                "DELETE FROM rate_limit_windows WHERE account_id = ?1 AND auth_generation < ?2",
                params![account_id, next_gen],
            )?
        }
        None => {
            tx.execute(
                "INSERT INTO rate_limit_window_history (
                    account_id, provider, auth_generation, window_id, status,
                    used_percent, used_percent_at, resets_at, observed_at,
                    session_id, observation_source, retired_reason
                )
                SELECT account_id, provider, auth_generation, window_id, status,
                       used_percent, used_percent_at, resets_at, observed_at,
                       session_id, observation_source, ?2
                FROM rate_limit_windows
                WHERE account_id = ?1",
                params![account_id, retired_reason],
            )?;
            tx.execute(
                "DELETE FROM rate_limit_windows WHERE account_id = ?1",
                [account_id],
            )?
        }
    };
    Ok(retired)
}

pub trait MultiAccountExt {
    fn bump_provider_account_auth_generation(&self, id: &str) -> Result<i64, DbError>;
    fn bump_provider_account_auth_generation_at_least(
        &self,
        id: &str,
        min_generation: i64,
    ) -> Result<i64, DbError>;
    fn bump_provider_account_auth_generation_if_eq(
        &self,
        id: &str,
        expected_generation: i64,
        min_generation: i64,
    ) -> Result<Option<i64>, DbError>;
    fn clear_account_from_project_defaults(&self, account_id: &str) -> Result<usize, DbError>;
    fn has_pending_session_tool_approval(&self, session_id: &str) -> Result<bool, DbError>;
    fn get_session_account_version(&self, session_id: &str) -> Result<i64, DbError>;
    fn bump_session_account_version(&self, session_id: &str) -> Result<i64, DbError>;
    fn record_account_audit(
        &self,
        input: AccountAuditInput<'_>,
    ) -> Result<AccountAuditRecord, DbError>;
    fn list_account_audit_events(
        &self,
        account_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountAuditRecord>, DbError>;
}

pub fn assert_provider_account_idle_on_tx(
    tx: &rusqlite::Connection,
    account_id: &str,
) -> Result<(), DbError> {
    if table_exists_on_conn(tx, "turns")? {
        let running: i64 = tx.query_row(
            RUNNING_TURNS_ON_ACCOUNT_SQL,
            params![account_id, BOT_TURN_LOGIN_PREFIX],
            |r| r.get(0),
        )?;
        if running > 0 {
            return Err(DbError::Conflict {
                code: "account_switch_blocked",
                message: "turn_running".to_string(),
            });
        }
    }
    if table_exists_on_conn(tx, "session_tool_approvals")? {
        let pending: i64 = tx.query_row(
            PENDING_APPROVALS_ON_ACCOUNT_SQL,
            params![account_id, BOT_TURN_LOGIN_PREFIX],
            |r| r.get(0),
        )?;
        if pending > 0 {
            return Err(DbError::Conflict {
                code: "account_switch_blocked",
                message: "approval_pending".to_string(),
            });
        }
    }
    let bound_bots = bound_bots_for_account_on_conn(tx, account_id)?;
    if !bound_bots.is_empty() {
        if table_exists_on_conn(tx, "bot_runs")? {
            for (bot_id, _) in &bound_bots {
                let count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1 AND state IN ('PRECHECK', 'RUNNING', 'QUEUED', 'WAITING_APPROVAL')",
                    [bot_id],
                    |r| r.get(0),
                )?;
                if count > 0 {
                    return Err(DbError::Conflict {
                        code: "account_switch_blocked",
                        message: "turn_running".to_string(),
                    });
                }
            }
        }
        if table_exists_on_conn(tx, "bot_approvals")? {
            for (bot_id, _) in &bound_bots {
                let count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = ?1 AND status = 'pending'",
                    [bot_id],
                    |r| r.get(0),
                )?;
                if count > 0 {
                    return Err(DbError::Conflict {
                        code: "account_switch_blocked",
                        message: "approval_pending".to_string(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn bump_provider_account_auth_generation_on_tx(
    tx: &Connection,
    aid: &str,
    cur: i64,
    min_generation: i64,
    now: &str,
) -> Result<i64, DbError> {
    let epoch = if table_exists_on_conn(tx, "provider_account_auth_epochs")? {
        tx.query_row(
            "SELECT last_generation FROM provider_account_auth_epochs WHERE account_id = ?1 LIMIT 1",
            [aid],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0)
    } else {
        0
    };
    let next = cur.max(epoch).saturating_add(1).max(2).max(min_generation);
    tx.execute(
        "UPDATE provider_accounts SET auth_generation = ?1, updated_at = ?2 WHERE id = ?3",
        params![next, now, aid],
    )?;
    record_provider_account_auth_epoch_on_conn(tx, aid, next)?;
    retire_rate_limit_windows_on_tx(tx, aid, Some(next), "auth_generation_changed")?;
    Ok(next)
}

impl MultiAccountExt for DbHandle {
    fn bump_provider_account_auth_generation(&self, id: &str) -> Result<i64, DbError> {
        self.bump_provider_account_auth_generation_at_least(id, 0)
    }

    fn bump_provider_account_auth_generation_at_least(
        &self,
        id: &str,
        min_generation: i64,
    ) -> Result<i64, DbError> {
        let aid = id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current: Option<i64> = tx
                    .query_row(
                        "SELECT auth_generation FROM provider_accounts WHERE id = ?1 LIMIT 1",
                        [&aid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(cur) = current else {
                    return Err(DbError::NotFound {
                        code: "provider_account_not_found",
                        message: format!("No provider account {aid}"),
                    });
                };
                bump_provider_account_auth_generation_on_tx(tx, &aid, cur, min_generation, &now)
            })
        })
    }

    fn bump_provider_account_auth_generation_if_eq(
        &self,
        id: &str,
        expected_generation: i64,
        min_generation: i64,
    ) -> Result<Option<i64>, DbError> {
        let aid = id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current: Option<(i64, Option<String>)> = tx
                    .query_row(
                        "SELECT auth_generation, archived_at FROM provider_accounts WHERE id = ?1 LIMIT 1",
                        [&aid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((cur, archived_at)) = current else {
                    return Ok(None);
                };
                if archived_at.is_some() || cur != expected_generation {
                    return Ok(None);
                }
                bump_provider_account_auth_generation_on_tx(tx, &aid, cur, min_generation, &now)
                    .map(Some)
            })
        })
    }

    fn clear_account_from_project_defaults(&self, account_id: &str) -> Result<usize, DbError> {
        let aid = account_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                clear_account_from_project_defaults_on_tx(tx, &aid, &now)
            })
        })
    }

    fn has_pending_session_tool_approval(&self, session_id: &str) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        self.with_conn(|conn| {
            if !table_exists_on_conn(conn, "session_tool_approvals")? {
                return Ok(false);
            }
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM session_tool_approvals WHERE session_id = ?1 AND status = 'pending'",
                [&sid],
                |r| r.get(0),
            )?;
            Ok(count > 0)
        })
    }

    fn get_session_account_version(&self, session_id: &str) -> Result<i64, DbError> {
        let sid = session_id.to_string();
        self.with_conn(|conn| {
            if !table_exists_on_conn(conn, "session_account_versions")? {
                return Ok(1);
            }
            let ver: Option<i64> = conn
                .query_row(
                    "SELECT version FROM session_account_versions WHERE session_id = ?1",
                    params![&sid],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(ver.unwrap_or(1).max(1))
        })
    }

    fn bump_session_account_version(&self, session_id: &str) -> Result<i64, DbError> {
        let sid = session_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !table_exists_on_conn(tx, "session_account_versions")? {
                    return Ok(2);
                }
                let current: i64 = tx
                    .query_row(
                        "SELECT version FROM session_account_versions WHERE session_id = ?1",
                        params![&sid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(1);
                let next = current.saturating_add(1).max(2);
                tx.execute(
                    "INSERT INTO session_account_versions (session_id, version)
                     VALUES (?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET version = excluded.version",
                    params![&sid, next],
                )?;
                Ok(next)
            })
        })
    }

    fn record_account_audit(
        &self,
        input: AccountAuditInput<'_>,
    ) -> Result<AccountAuditRecord, DbError> {
        let record = AccountAuditRecord {
            audit_id: new_uuid(),
            at: now_iso(),
            actor_kind: input.actor_kind.to_string(),
            device_id: input.device_id.map(ToString::to_string),
            provider: input.provider.to_string(),
            account_id: input.account_id.map(ToString::to_string),
            project_id: input.project_id.map(ToString::to_string),
            session_id: input.session_id.map(ToString::to_string),
            action: input.action.to_string(),
            outcome: input.outcome.to_string(),
            reason_code: input.reason_code.map(ToString::to_string),
            auth_generation: input.auth_generation,
        };
        let cloned = record.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !table_exists_on_conn(tx, "account_audit_log")? {
                    return Ok(());
                }
                tx.execute(
                    "INSERT INTO account_audit_log (
                        audit_id, at, actor_kind, device_id, provider, account_id,
                        project_id, session_id, action, outcome, reason_code, auth_generation
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        cloned.audit_id,
                        cloned.at,
                        cloned.actor_kind,
                        cloned.device_id,
                        cloned.provider,
                        cloned.account_id,
                        cloned.project_id,
                        cloned.session_id,
                        cloned.action,
                        cloned.outcome,
                        cloned.reason_code,
                        cloned.auth_generation,
                    ],
                )?;
                Ok(())
            })
        })?;
        Ok(record)
    }

    fn list_account_audit_events(
        &self,
        account_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountAuditRecord>, DbError> {
        let aid = account_id.map(ToString::to_string);
        let lim = limit.clamp(1, 500) as i64;
        self.with_conn(|conn| {
            if !table_exists_on_conn(conn, "account_audit_log")? {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<AccountAuditRecord> {
                Ok(AccountAuditRecord {
                    audit_id: r.get(0)?,
                    at: r.get(1)?,
                    actor_kind: r.get(2)?,
                    device_id: r.get(3)?,
                    provider: r.get(4)?,
                    account_id: r.get(5)?,
                    project_id: r.get(6)?,
                    session_id: r.get(7)?,
                    action: r.get(8)?,
                    outcome: r.get(9)?,
                    reason_code: r.get(10)?,
                    auth_generation: r.get(11)?,
                })
            };
            if let Some(ref target) = aid {
                let mut stmt = conn.prepare(
                    "SELECT audit_id, at, actor_kind, device_id, provider, account_id,
                            project_id, session_id, action, outcome, reason_code, auth_generation
                     FROM account_audit_log
                     WHERE account_id = ?1
                     ORDER BY at DESC, rowid DESC
                     LIMIT ?2",
                )?;
                for row in stmt.query_map(params![target, lim], map_row)? {
                    out.push(row?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT audit_id, at, actor_kind, device_id, provider, account_id,
                            project_id, session_id, action, outcome, reason_code, auth_generation
                     FROM account_audit_log
                     ORDER BY at DESC, rowid DESC
                     LIMIT ?1",
                )?;
                for row in stmt.query_map(params![lim], map_row)? {
                    out.push(row?);
                }
            }
            Ok(out)
        })
    }
}

pub fn get_provider_account_impact_on_handle(
    handle: &DbHandle,
    id: &str,
    provider_raw: &str,
    individual_logout_supported: bool,
) -> Result<AccountImpactSummary, DbError> {
    let provider = normalize_provider_id(&provider_raw.trim().to_ascii_lowercase()).to_string();
    let aid = id.to_string();
    handle.with_conn(|conn| {
            let mut affected_projects = Vec::new();
            let mut proj_stmt = conn.prepare(
                "SELECT id, name, default_accounts_json FROM projects WHERE archived_at IS NULL ORDER BY sort_order ASC, created_at ASC",
            )?;
            let proj_rows = proj_stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in proj_rows {
                let (project_id, name, raw_defaults) = row?;
                let map: BTreeMap<String, String> =
                    serde_json::from_str(&raw_defaults).unwrap_or_default();
                if map.values().any(|v| v == &aid) {
                    affected_projects.push(AccountImpactProject { project_id, name });
                }
            }

            let mut affected_scheduled_jobs = Vec::new();
            let mut affected_automations = Vec::new();

            if table_exists_on_conn(conn, "automations")? {
                let mut auto_stmt = conn.prepare(
                    "SELECT id, name, trigger, action, target FROM automations ORDER BY created_at ASC",
                )?;
                let auto_rows = auto_stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })?;
                for row in auto_rows {
                    let (auto_id, name, trigger_json, action_json, target_json) = row?;
                    if json_mentions_account_id(&action_json, &aid)
                        || json_mentions_account_id(&target_json, &aid)
                    {
                        let trigger_val: Value =
                            serde_json::from_str(&trigger_json).unwrap_or(Value::Null);
                        let is_schedule = trigger_val
                            .get("kind")
                            .and_then(Value::as_str)
                            .is_some_and(|k| matches!(k, "schedule" | "cron" | "interval"));
                        if is_schedule {
                            let schedule = trigger_val
                                .get("cron")
                                .or_else(|| trigger_val.get("expression"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            affected_scheduled_jobs.push(AccountImpactScheduledJob {
                                id: auto_id.clone(),
                                name: name.clone(),
                                bot_id: None,
                                schedule,
                            });
                        }
                        affected_automations.push(AccountImpactAutomation {
                            id: auto_id,
                            kind: "automation".to_string(),
                            name,
                        });
                    }
                }
            }

            let bound_bots = bound_bots_for_account_on_conn(conn, &aid)?;
            let bound_bot_ids: Vec<String> =
                bound_bots.iter().map(|(bot_id, _)| bot_id.clone()).collect();
            if table_exists_on_conn(conn, "trigger_routine_state")? {
                let mut stmt = conn.prepare(
                    "SELECT routine_id FROM trigger_routine_state WHERE bot_id = ?1 ORDER BY routine_id ASC",
                )?;
                for (bot_id, bot_name) in &bound_bots {
                    let rows = stmt.query_map([bot_id], |r| r.get::<_, String>(0))?;
                    for row_res in rows {
                        let routine_id = row_res?;
                        let label = format!("{bot_name}: {routine_id}");
                        affected_scheduled_jobs.push(AccountImpactScheduledJob {
                            id: routine_id.clone(),
                            name: label.clone(),
                            bot_id: Some(bot_id.clone()),
                            schedule: None,
                        });
                        affected_automations.push(AccountImpactAutomation {
                            id: routine_id,
                            kind: "routine".to_string(),
                            name: label,
                        });
                    }
                }
            }

            if table_exists_on_conn(conn, "workflow_definitions")? {
                let mut stmt = conn.prepare(
                    "SELECT workflow_id, name, definition_json FROM workflow_definitions",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                for row_res in rows {
                    let (wf_id, name, def_json) = row_res?;
                    let mentions_bot = bound_bot_ids
                        .iter()
                        .any(|bid| def_json.contains(bid.as_str()));
                    if json_mentions_account_id(&def_json, &aid) || mentions_bot {
                        affected_automations.push(AccountImpactAutomation {
                            id: wf_id,
                            kind: "workflow".to_string(),
                            name,
                        });
                    }
                }
            }

            let session_running_turns: i64 = if table_exists_on_conn(conn, "turns")? {
                conn.query_row(
                    RUNNING_TURNS_ON_ACCOUNT_SQL,
                    params![&aid, BOT_TURN_LOGIN_PREFIX],
                    |r| r.get(0),
                )?
            } else {
                0
            };

            let mut bot_running_turns: i64 = 0;
            if table_exists_on_conn(conn, "bot_runs")? {
                for bot_id in &bound_bot_ids {
                    let count: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1 AND state IN ('PRECHECK', 'RUNNING', 'QUEUED', 'WAITING_APPROVAL')",
                        [bot_id],
                        |r| r.get(0),
                    )?;
                    bot_running_turns += count;
                }
            }

            let session_pending_approvals: i64 =
                if table_exists_on_conn(conn, "session_tool_approvals")? {
                    conn.query_row(
                        PENDING_APPROVALS_ON_ACCOUNT_SQL,
                        params![&aid, BOT_TURN_LOGIN_PREFIX],
                        |r| r.get(0),
                    )?
                } else {
                    0
                };

            let mut bot_pending_approvals: i64 = 0;
            if table_exists_on_conn(conn, "bot_approvals")? {
                for bot_id in &bound_bot_ids {
                    let count: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = ?1 AND status = 'pending'",
                        [bot_id],
                        |r| r.get(0),
                    )?;
                    bot_pending_approvals += count;
                }
            }

            let session_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sessions WHERE account_id = ?1",
                [&aid],
                |r| r.get(0),
            )?;

            let usage_ledger_count: i64 = if table_exists_on_conn(conn, "usage_ledger")? {
                conn.query_row(
                    "SELECT COUNT(*) FROM usage_ledger WHERE account_id = ?1",
                    [&aid],
                    |r| r.get(0),
                )?
            } else {
                0
            };

            let rate_limit_count: i64 = if table_exists_on_conn(conn, "rate_limit_windows")? {
                conn.query_row(
                    "SELECT COUNT(*) FROM rate_limit_windows WHERE account_id = ?1",
                    [&aid],
                    |r| r.get(0),
                )?
            } else {
                0
            };
            let rate_limit_history_count: i64 =
                if table_exists_on_conn(conn, "rate_limit_window_history")? {
                    conn.query_row(
                        "SELECT COUNT(*) FROM rate_limit_window_history WHERE account_id = ?1",
                        [&aid],
                        |r| r.get(0),
                    )?
                } else {
                    0
                };

            Ok(AccountImpactSummary {
                account_id: aid,
                provider,
                affected_projects,
                affected_scheduled_jobs,
                affected_automations,
                blocking_work: AccountImpactBlockingWork {
                    running_turns: (session_running_turns + bot_running_turns).max(0) as u64,
                    pending_approvals: (session_pending_approvals + bot_pending_approvals).max(0)
                        as u64,
                },
                preserved_records: AccountImpactPreservedRecords {
                    session_count: session_count.max(0) as u64,
                    usage_record_count: (usage_ledger_count
                        + rate_limit_count
                        + rate_limit_history_count)
                        .max(0) as u64,
                    usage_records_preserved: true,
                },
                capabilities: AccountImpactCapabilities {
                    individual_logout_supported,
                    disconnect_supported: true,
                },
            })
        })
}
