use std::collections::{HashMap, HashSet};

use af_redact::{redact_sensitive_text_untruncated, sha256_hex};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::read::get_session_on_conn;
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

/// Open work-item status indicating pending work not yet started.
pub const WORK_ITEM_STATUS_OPEN: &str = "open";
/// In-progress work-item status indicating active execution.
pub const WORK_ITEM_STATUS_IN_PROGRESS: &str = "in_progress";
/// Blocked work-item status indicating execution is halted on an external dependency or issue.
pub const WORK_ITEM_STATUS_BLOCKED: &str = "blocked";
/// Terminal verified-completion status; requires a non-empty `evidence_ref`.
pub const WORK_ITEM_STATUS_VERIFIED_DONE: &str = "verified_done";
/// Terminal user-excluded status for items intentionally dropped by the user.
pub const WORK_ITEM_STATUS_DROPPED_BY_USER: &str = "dropped_by_user";
/// Canonical `evidence_ref` recorded when a user confirms completion from the UI.
pub const WORK_ITEM_USER_CONFIRMED_EVIDENCE: &str = "user_confirmed";
/// Maximum number of work items allowed per session to prevent unbounded ledger growth.
pub const MAX_WORK_ITEMS_PER_SESSION: usize = 200;
/// Maximum number of idempotency mutation receipts retained per session.
pub const MAX_WORK_ITEM_MUTATION_RECEIPTS_PER_SESSION: usize = 512;
/// Deterministic error code returned when attempting `verified_done` without evidence.
pub const ERR_EVIDENCE_REQUIRED_FOR_COMPLETION: &str = "evidence_required_for_completion";
/// Deterministic error code returned when creating a work item past the per-session cap.
pub const ERR_WORK_ITEM_LIMIT_EXCEEDED: &str = "work_item_limit_exceeded";
/// Deterministic error code returned when a work item title exceeds the character limit.
pub const ERR_WORK_ITEM_TITLE_TOO_LONG: &str = "invalid_work_item_title_too_long";
/// Deterministic error code returned when a verbatim constraint exceeds the character limit.
pub const ERR_WORK_ITEM_CONSTRAINT_TOO_LONG: &str = "invalid_work_item_constraint_too_long";
/// Deterministic error code returned when an evidence reference exceeds the character limit.
pub const ERR_WORK_ITEM_EVIDENCE_TOO_LONG: &str = "invalid_work_item_evidence_too_long";
/// Deterministic error code returned when an agent MCP caller spoofs `user_confirmed` evidence.
pub const ERR_MCP_USER_CONFIRMED_FORBIDDEN: &str = "mcp_user_confirmed_forbidden";
/// Deterministic error code returned when an agent MCP caller attempts a user-only status such as `verified_done` or `dropped_by_user`.
pub const ERR_MCP_USER_ONLY_STATUS: &str = "mcp_user_only_status";
/// Deterministic error code returned when an agent MCP caller attempts to mutate an existing item's `verbatim_constraint`.
pub const ERR_MCP_CONSTRAINT_IMMUTABLE: &str = "mcp_constraint_immutable";
/// Deterministic error code returned when an agent MCP caller attempts to reopen or mutate a terminal work item.
pub const ERR_MCP_TERMINAL_STATUS_LOCKED: &str = "mcp_terminal_status_locked";
/// Deterministic error code returned when writing work items to an archived session or archived project.
pub const ERR_SESSION_ARCHIVED: &str = "session_archived";
/// Deterministic error code returned when a batch upsert provides an empty `items` array.
pub const ERR_WORK_ITEMS_BATCH_EMPTY: &str = "empty_work_items_batch";
/// Deterministic error code returned when a work item assignee exceeds the character limit.
pub const ERR_WORK_ITEM_ASSIGNEE_TOO_LONG: &str = "invalid_work_item_assignee_too_long";
/// Deterministic error code returned when a work item exceeds the dependency count limit.
pub const ERR_WORK_ITEM_DEPENDENCIES_TOO_MANY: &str = "invalid_work_item_dependencies_too_many";
/// Deterministic error code returned when a work item depends on itself.
pub const ERR_WORK_ITEM_SELF_DEPENDENCY: &str = "work_item_self_dependency";
/// Deterministic error code returned when work item dependencies form a cycle.
pub const ERR_WORK_ITEM_DEPENDENCY_CYCLE: &str = "work_item_dependency_cycle";
/// Deterministic error code returned when a declared dependency does not exist in the session.
pub const ERR_WORK_ITEM_DEPENDENCY_NOT_FOUND: &str = "work_item_dependency_not_found";
/// Deterministic error code returned when verifying a work item whose dependencies are still open.
pub const ERR_WORK_ITEM_UNMET_DEPENDENCIES: &str = "work_item_unmet_dependencies";
/// Deterministic error code returned when an edit fails optimistic concurrency `expectedRevision`.
pub const ERR_WORK_ITEM_REVISION_CONFLICT: &str = "work_item_revision_conflict";
/// Deterministic error code returned when an idempotency key is reused with a different payload.
pub const ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT: &str = "work_item_idempotency_conflict";
/// Deterministic error code returned when a batch upsert contains duplicate item IDs.
pub const ERR_WORK_ITEM_DUPLICATE_BATCH_ID: &str = "duplicate_work_item_id_in_batch";
/// Deterministic error code returned when a stale upsert or replay attempts to revive a terminal item.
pub const ERR_WORK_ITEM_TERMINAL_REVIVAL_BLOCKED: &str = "work_item_terminal_revival_blocked";
/// Deterministic error code returned when provider checklist output is submitted as verified completion evidence.
pub const ERR_PROVIDER_CHECKLIST_NOT_EVIDENCE: &str = "provider_checklist_not_completion_evidence";
/// Canonical completion authority identifier distinguishing persistent session work items from `af` `run.done`.
pub const WORK_ITEM_COMPLETION_AUTHORITY: &str = "session_work_item_ledger";

const ALLOWED_STATUSES: [&str; 5] = [
    WORK_ITEM_STATUS_OPEN,
    WORK_ITEM_STATUS_IN_PROGRESS,
    WORK_ITEM_STATUS_BLOCKED,
    WORK_ITEM_STATUS_VERIFIED_DONE,
    WORK_ITEM_STATUS_DROPPED_BY_USER,
];
const MAX_TITLE_CHARS: usize = 400;
const MAX_ASSIGNEE_CHARS: usize = 128;
const MAX_DEPENDS_ON_ITEMS: usize = 32;
const MAX_VERBATIM_CONSTRAINT_CHARS: usize = 2_000;
const MAX_EVIDENCE_REF_CHARS: usize = 1_000;
const MAX_DONE_EVIDENCE_CHARS: usize = 2_000;
const MAX_WORK_ITEM_ID_CHARS: usize = 128;
const MAX_IDEMPOTENCY_KEY_CHARS: usize = 128;

fn default_work_item_revision() -> i64 {
    1
}

/// Caller authority governing work-item policy enforcement between human REST/UI calls and agent MCP calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkItemActor {
    #[default]
    UserHost,
    AgentMcp,
}

impl WorkItemActor {
    /// Returns the canonical persisted actor identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserHost => "user_host",
            Self::AgentMcp => "agent_mcp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemDoneReport {
    pub evidence: String,
    pub reported_at: String,
}

/// Persistent Class A work-item ledger entry anchored to a session and origin turn sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemRecord {
    pub id: String,
    pub session_id: String,
    pub project_id: Option<String>,
    pub origin_turn_seq: i64,
    pub title: String,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub verbatim_constraint: Option<String>,
    pub status: String,
    pub evidence_ref: Option<String>,
    #[serde(default)]
    pub done_report: Option<SessionWorkItemDoneReport>,
    #[serde(default = "default_work_item_revision")]
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Persistent audit history entry recorded atomically on every session work-item creation, update, or transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemHistoryEntry {
    pub id: i64,
    pub session_id: String,
    pub work_item_id: String,
    pub revision: i64,
    pub action: String,
    pub actor: String,
    pub from_status: Option<String>,
    pub to_status: String,
    pub title: String,
    pub assignee: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub verbatim_constraint: Option<String>,
    pub evidence_ref: Option<String>,
    pub idempotency_key: Option<String>,
    pub created_at: String,
}

impl SessionWorkItemRecord {
    /// Returns true when the work item remains unfinished and eligible for compaction-resilient reinjection.
    pub fn is_open_for_reinjection(&self) -> bool {
        matches!(
            self.status.as_str(),
            WORK_ITEM_STATUS_OPEN | WORK_ITEM_STATUS_IN_PROGRESS | WORK_ITEM_STATUS_BLOCKED
        )
    }

    /// Returns true when the work item is in a terminal state (`verified_done` or `dropped_by_user`).
    pub fn is_terminal(&self) -> bool {
        is_terminal_status(&self.status)
    }
}

/// Input payload for creating or updating a session work item.
#[derive(Debug, Clone, Default)]
pub struct UpsertSessionWorkItemInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub origin_turn_seq: Option<i64>,
    pub title: String,
    pub assignee: Option<Option<String>>,
    pub depends_on: Option<Vec<String>>,
    pub verbatim_constraint: Option<String>,
    pub status: Option<String>,
    pub evidence_ref: Option<String>,
    pub expected_revision: Option<i64>,
    pub idempotency_key: Option<String>,
    pub actor: WorkItemActor,
}

/// Input payload for transitioning a session work item's status and recording completion evidence.
#[derive(Debug, Clone, Default)]
pub struct TransitionSessionWorkItemInput {
    pub status: Option<String>,
    pub evidence_ref: Option<Option<String>>,
    pub done_evidence: Option<String>,
    pub title: Option<String>,
    pub assignee: Option<Option<String>>,
    pub depends_on: Option<Vec<String>>,
    pub verbatim_constraint: Option<Option<String>>,
    pub expected_revision: Option<i64>,
    pub idempotency_key: Option<String>,
    pub allow_reopen: Option<bool>,
    pub actor: WorkItemActor,
}

/// Result of upserting a session work item, distinguishing creation, update, and deduplicated replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSessionWorkItemOutcome {
    pub item: SessionWorkItemRecord,
    pub created: bool,
    pub seq: i64,
    #[serde(default)]
    pub deduplicated: bool,
}

/// Result of transitioning a session work item, including idempotent replay metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionSessionWorkItemOutcome {
    pub item: SessionWorkItemRecord,
    pub seq: i64,
    #[serde(default)]
    pub deduplicated: bool,
}

/// Result of an atomic batch work-item upsert, including idempotent replay metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchUpsertSessionWorkItemsOutcome {
    pub outcomes: Vec<UpsertSessionWorkItemOutcome>,
    #[serde(default)]
    pub deduplicated: bool,
}

fn work_item_table_columns(conn: &Connection) -> Result<Vec<(String, i64)>, DbError> {
    let mut stmt = conn.prepare("PRAGMA table_info(session_work_items)")?;
    let cols: Vec<(String, i64)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, i64>(5)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

fn table_has_legacy_single_id_pk(conn: &Connection) -> Result<bool, DbError> {
    let cols = work_item_table_columns(conn)?;
    if cols.is_empty() {
        return Ok(false);
    }
    let pk_cols: Vec<&str> = cols
        .iter()
        .filter(|(_, pk)| *pk > 0)
        .map(|(name, _)| name.as_str())
        .collect();
    Ok(pk_cols == ["id"])
}

pub(crate) fn ensure_work_items_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_work_items (
            id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            project_id TEXT,
            origin_turn_seq INTEGER NOT NULL,
            title TEXT NOT NULL,
            assignee TEXT,
            depends_on_json TEXT NOT NULL DEFAULT '[]',
            verbatim_constraint TEXT,
            status TEXT NOT NULL,
            evidence_ref TEXT,
            done_report_evidence TEXT,
            done_report_at TEXT,
            revision INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (session_id, id),
            CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
            CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0)),
            CHECK (revision >= 1)
        );",
    )?;
    if table_has_legacy_single_id_pk(conn)? {
        let legacy_cols: HashSet<String> = work_item_table_columns(conn)?
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let assignee_expr = if legacy_cols.contains("assignee") {
            "assignee"
        } else {
            "NULL"
        };
        let depends_expr = if legacy_cols.contains("depends_on_json") {
            "COALESCE(depends_on_json, '[]')"
        } else {
            "'[]'"
        };
        let revision_expr = if legacy_cols.contains("revision") {
            "CASE WHEN revision >= 1 THEN revision ELSE 1 END"
        } else {
            "1"
        };
        let done_report_evidence_expr = if legacy_cols.contains("done_report_evidence") {
            "done_report_evidence"
        } else {
            "NULL"
        };
        let done_report_at_expr = if legacy_cols.contains("done_report_at") {
            "done_report_at"
        } else {
            "NULL"
        };
        let migrate_sql = format!(
            "ALTER TABLE session_work_items RENAME TO session_work_items_legacy;
            CREATE TABLE session_work_items (
                id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                project_id TEXT,
                origin_turn_seq INTEGER NOT NULL,
                title TEXT NOT NULL,
                assignee TEXT,
                depends_on_json TEXT NOT NULL DEFAULT '[]',
                verbatim_constraint TEXT,
                status TEXT NOT NULL,
                evidence_ref TEXT,
                done_report_evidence TEXT,
                done_report_at TEXT,
                revision INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (session_id, id),
                CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
                CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0)),
                CHECK (revision >= 1)
            );
            INSERT INTO session_work_items
                (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, done_report_evidence, done_report_at, revision, created_at, updated_at)
            SELECT id, session_id, project_id, origin_turn_seq, title, {assignee_expr}, {depends_expr}, verbatim_constraint, status, evidence_ref, {done_report_evidence_expr}, {done_report_at_expr}, {revision_expr}, created_at, updated_at
            FROM session_work_items_legacy;
            DROP TABLE session_work_items_legacy;"
        );
        with_write_tx(conn, |tx| {
            tx.execute_batch(&migrate_sql)?;
            Ok(())
        })?;
    }
    let existing_cols: HashSet<String> = work_item_table_columns(conn)?
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    if !existing_cols.contains("assignee") {
        conn.execute_batch("ALTER TABLE session_work_items ADD COLUMN assignee TEXT;")?;
    }
    if !existing_cols.contains("depends_on_json") {
        conn.execute_batch(
            "ALTER TABLE session_work_items ADD COLUMN depends_on_json TEXT NOT NULL DEFAULT '[]';",
        )?;
    }
    if !existing_cols.contains("revision") {
        conn.execute_batch(
            "ALTER TABLE session_work_items ADD COLUMN revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1);",
        )?;
    }
    if !existing_cols.contains("done_report_evidence") {
        conn.execute_batch("ALTER TABLE session_work_items ADD COLUMN done_report_evidence TEXT;")?;
    }
    if !existing_cols.contains("done_report_at") {
        conn.execute_batch("ALTER TABLE session_work_items ADD COLUMN done_report_at TEXT;")?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_session_work_items_session_order
            ON session_work_items (session_id, origin_turn_seq ASC, created_at ASC, id ASC);
        CREATE INDEX IF NOT EXISTS idx_session_work_items_session_status
            ON session_work_items (session_id, status);
        CREATE TABLE IF NOT EXISTS session_work_item_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            work_item_id TEXT NOT NULL,
            revision INTEGER NOT NULL,
            action TEXT NOT NULL,
            actor TEXT NOT NULL,
            from_status TEXT,
            to_status TEXT NOT NULL,
            title TEXT NOT NULL,
            assignee TEXT,
            depends_on_json TEXT NOT NULL DEFAULT '[]',
            verbatim_constraint TEXT,
            evidence_ref TEXT,
            idempotency_key TEXT,
            created_at TEXT NOT NULL,
            CHECK (action IN ('created', 'updated', 'transitioned')),
            CHECK (actor IN ('user_host', 'agent_mcp')),
            CHECK (revision >= 1)
        );
        CREATE INDEX IF NOT EXISTS idx_session_work_item_history_session_item
            ON session_work_item_history (session_id, work_item_id, revision ASC, id ASC);
        CREATE INDEX IF NOT EXISTS idx_session_work_item_history_session_order
            ON session_work_item_history (session_id, id ASC);
        CREATE TABLE IF NOT EXISTS session_work_item_mutations (
            session_id TEXT NOT NULL,
            idempotency_key TEXT NOT NULL,
            actor TEXT NOT NULL,
            operation TEXT NOT NULL,
            request_fingerprint TEXT NOT NULL,
            response_json TEXT NOT NULL,
            seq INTEGER NOT NULL,
            created_at TEXT NOT NULL,
            PRIMARY KEY (session_id, idempotency_key)
        );
        CREATE INDEX IF NOT EXISTS idx_session_work_item_mutations_session_order
            ON session_work_item_mutations (session_id, created_at ASC, idempotency_key ASC);",
    )?;
    Ok(())
}

fn is_terminal_status(status: &str) -> bool {
    matches!(
        status,
        WORK_ITEM_STATUS_VERIFIED_DONE | WORK_ITEM_STATUS_DROPPED_BY_USER
    )
}

fn validate_status(raw: &str) -> Result<&'static str, DbError> {
    let trimmed = raw.trim();
    for allowed in ALLOWED_STATUSES {
        if trimmed == allowed {
            return Ok(allowed);
        }
    }
    Err(DbError::InvalidInput {
        code: "invalid_work_item_status",
        message: format!(
            "Invalid work item status '{trimmed}'. Expected one of: open, in_progress, blocked, verified_done, dropped_by_user"
        ),
    })
}

fn normalize_required_title(raw: &str) -> Result<String, DbError> {
    let redacted = redact_sensitive_text_untruncated(raw.trim());
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        return Err(DbError::InvalidInput {
            code: "invalid_work_item_title",
            message: "Work item title must be a non-empty string".to_string(),
        });
    }
    if trimmed.chars().count() > MAX_TITLE_CHARS {
        return Err(DbError::InvalidInput {
            code: ERR_WORK_ITEM_TITLE_TOO_LONG,
            message: format!("Work item title must be at most {MAX_TITLE_CHARS} characters"),
        });
    }
    Ok(trimmed.to_string())
}

fn normalize_optional_text(
    raw: Option<&str>,
    max_chars: usize,
    too_long_code: &'static str,
    field_label: &str,
) -> Result<Option<String>, DbError> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let redacted = redact_sensitive_text_untruncated(val);
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > max_chars {
        return Err(DbError::InvalidInput {
            code: too_long_code,
            message: format!("{field_label} must be at most {max_chars} characters"),
        });
    }
    Ok(Some(trimmed.to_string()))
}

fn normalize_optional_id(raw: Option<&str>) -> Result<Option<String>, DbError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_WORK_ITEM_ID_CHARS
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(DbError::InvalidInput {
            code: "invalid_work_item_id",
            message:
                "Work item id must be 1..=128 ASCII alphanumeric, '-', '_', '.', or ':' characters"
                    .to_string(),
        });
    }
    Ok(Some(trimmed.to_string()))
}

fn enforce_actor_status_and_evidence_policy(
    actor: WorkItemActor,
    next_status: &str,
    evidence_ref: Option<&str>,
) -> Result<(), DbError> {
    if actor == WorkItemActor::AgentMcp {
        if evidence_ref
            .map(str::trim)
            .is_some_and(|ev| ev.eq_ignore_ascii_case(WORK_ITEM_USER_CONFIRMED_EVIDENCE))
        {
            return Err(DbError::Forbidden {
                code: ERR_MCP_USER_CONFIRMED_FORBIDDEN,
                message: "Agent MCP calls cannot spoof user_confirmed completion evidence"
                    .to_string(),
            });
        }
        if is_terminal_status(next_status) {
            return Err(DbError::Forbidden {
                code: ERR_MCP_USER_ONLY_STATUS,
                message: format!(
                    "Only the user/host may set a work item to '{next_status}'; agent MCP calls are limited to open, in_progress, and blocked"
                ),
            });
        }
    }
    Ok(())
}

fn normalize_optional_idempotency_key(raw: Option<&str>) -> Result<Option<String>, DbError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_IDEMPOTENCY_KEY_CHARS
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(DbError::InvalidInput {
            code: "invalid_idempotency_key",
            message:
                "idempotencyKey must be 1..=128 ASCII alphanumeric, '-', '_', '.', or ':' characters"
                    .to_string(),
        });
    }
    Ok(Some(trimmed.to_string()))
}

fn normalize_depends_on(raw: &[String]) -> Result<Vec<String>, DbError> {
    let mut normalized: Vec<String> = Vec::with_capacity(raw.len());
    let mut seen: HashSet<String> = HashSet::with_capacity(raw.len());
    for entry in raw {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_work_item_dependency",
                message: "Each dependsOn entry must be a non-empty work item id".to_string(),
            });
        }
        let valid = normalize_optional_id(Some(trimmed))?.ok_or_else(|| DbError::InvalidInput {
            code: "invalid_work_item_dependency",
            message: "Each dependsOn entry must be a valid work item id".to_string(),
        })?;
        if seen.insert(valid.clone()) {
            normalized.push(valid);
        }
    }
    if normalized.len() > MAX_DEPENDS_ON_ITEMS {
        return Err(DbError::InvalidInput {
            code: ERR_WORK_ITEM_DEPENDENCIES_TOO_MANY,
            message: format!(
                "Work item dependsOn must contain at most {MAX_DEPENDS_ON_ITEMS} items"
            ),
        });
    }
    Ok(normalized)
}

fn parse_depends_on_json(raw: Option<String>) -> Vec<String> {
    let Some(text) = raw else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&text).unwrap_or_default()
}

fn encode_depends_on_json(depends_on: &[String]) -> String {
    serde_json::to_string(depends_on).unwrap_or_else(|_| "[]".to_string())
}

fn validate_expected_revision(raw: Option<i64>, min_value: i64) -> Result<Option<i64>, DbError> {
    let Some(rev) = raw else {
        return Ok(None);
    };
    if rev < min_value {
        return Err(DbError::InvalidInput {
            code: "invalid_expected_revision",
            message: format!("expectedRevision must be an integer >= {min_value}"),
        });
    }
    Ok(Some(rev))
}

/// Returns true when `evidence_ref` only cites an ephemeral provider checklist (`todo_list` / `TodoWrite`) rather than verified completion evidence.
pub fn is_provider_checklist_evidence_ref(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const CHECKLIST_PREFIXES: [&str; 8] = [
        "provider_checklist",
        "provider_todo",
        "todo_list",
        "todowrite",
        "todo_write",
        "taskcreate",
        "taskupdate",
        "checklist_only",
    ];
    CHECKLIST_PREFIXES.iter().any(|prefix| {
        if lower == *prefix {
            return true;
        }
        lower.strip_prefix(prefix).is_some_and(|rest| {
            rest.starts_with(':')
                || rest.starts_with('/')
                || rest.starts_with('#')
                || rest.starts_with(' ')
                || rest.starts_with('-')
                || rest.starts_with('_')
                || rest.starts_with('=')
        })
    })
}

fn resolve_next_evidence(
    existing: Option<&SessionWorkItemRecord>,
    next_status: &str,
    provided_evidence: Option<Option<String>>,
) -> Result<Option<String>, DbError> {
    if next_status != WORK_ITEM_STATUS_VERIFIED_DONE {
        return Ok(None);
    }
    let already_verified = existing.is_some_and(|row| row.status == WORK_ITEM_STATUS_VERIFIED_DONE);
    let candidate = match provided_evidence {
        Some(explicit) => explicit,
        None if already_verified => existing.and_then(|row| row.evidence_ref.clone()),
        None => None,
    };
    let Some(ev) = candidate
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Err(DbError::InvalidInput {
            code: ERR_EVIDENCE_REQUIRED_FOR_COMPLETION,
            message: "Transitioning a work item to verified_done requires a fresh, non-empty evidenceRef (command, test, commit, file reference, or user_confirmed)."
                .to_string(),
        });
    };
    if is_provider_checklist_evidence_ref(ev) {
        return Err(DbError::InvalidInput {
            code: ERR_PROVIDER_CHECKLIST_NOT_EVIDENCE,
            message: "Provider checklist output (todo_list / TodoWrite) is not verified completion evidence and does not grant run.done."
                .to_string(),
        });
    }
    Ok(candidate)
}

fn normalize_done_evidence_input(raw: &str) -> Result<String, DbError> {
    let trimmed_raw = raw.trim();
    if trimmed_raw.is_empty() {
        return Err(DbError::InvalidInput {
            code: ERR_EVIDENCE_REQUIRED_FOR_COMPLETION,
            message: "doneEvidence must be a non-empty string".to_string(),
        });
    }
    let redacted = redact_sensitive_text_untruncated(trimmed_raw);
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        return Err(DbError::InvalidInput {
            code: ERR_EVIDENCE_REQUIRED_FOR_COMPLETION,
            message: "doneEvidence must be a non-empty string".to_string(),
        });
    }
    if trimmed.chars().count() > MAX_DONE_EVIDENCE_CHARS {
        return Err(DbError::InvalidInput {
            code: ERR_WORK_ITEM_EVIDENCE_TOO_LONG,
            message: format!("doneEvidence must be at most {MAX_DONE_EVIDENCE_CHARS} characters"),
        });
    }
    Ok(trimmed.to_string())
}

fn row_to_work_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionWorkItemRecord> {
    let depends_raw: Option<String> = row.get(6)?;
    let revision: i64 = row.get(10)?;
    let done_report_evidence: Option<String> = row.get(13)?;
    let done_report_at: Option<String> = row.get(14)?;
    let done_report = match (done_report_evidence, done_report_at) {
        (Some(evidence), Some(reported_at))
            if !evidence.trim().is_empty() && !reported_at.trim().is_empty() =>
        {
            Some(SessionWorkItemDoneReport {
                evidence,
                reported_at,
            })
        }
        _ => None,
    };
    Ok(SessionWorkItemRecord {
        id: row.get(0)?,
        session_id: row.get(1)?,
        project_id: row.get(2)?,
        origin_turn_seq: row.get(3)?,
        title: row.get(4)?,
        assignee: row.get(5)?,
        depends_on: parse_depends_on_json(depends_raw),
        verbatim_constraint: row.get(7)?,
        status: row.get(8)?,
        evidence_ref: row.get(9)?,
        done_report,
        revision: revision.max(1),
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn row_to_history_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionWorkItemHistoryEntry> {
    let depends_raw: Option<String> = row.get(10)?;
    Ok(SessionWorkItemHistoryEntry {
        id: row.get(0)?,
        session_id: row.get(1)?,
        work_item_id: row.get(2)?,
        revision: row.get(3)?,
        action: row.get(4)?,
        actor: row.get(5)?,
        from_status: row.get(6)?,
        to_status: row.get(7)?,
        title: row.get(8)?,
        assignee: row.get(9)?,
        depends_on: parse_depends_on_json(depends_raw),
        verbatim_constraint: row.get(11)?,
        evidence_ref: row.get(12)?,
        idempotency_key: row.get(13)?,
        created_at: row.get(14)?,
    })
}

const WORK_ITEM_SELECT_COLUMNS: &str = "id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, revision, created_at, updated_at, done_report_evidence, done_report_at";

const WORK_ITEM_PRIORITY_ORDER_SQL: &str = "CASE status \
    WHEN 'in_progress' THEN 0 \
    WHEN 'blocked' THEN 1 \
    WHEN 'open' THEN 2 \
    WHEN 'verified_done' THEN 3 \
    WHEN 'dropped_by_user' THEN 4 \
    ELSE 5 \
END ASC, origin_turn_seq ASC, created_at ASC, id ASC";

pub(crate) fn list_session_work_items_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<SessionWorkItemRecord>, DbError> {
    let sql = format!(
        "SELECT {WORK_ITEM_SELECT_COLUMNS}
         FROM session_work_items
         WHERE session_id = ?1
         ORDER BY {WORK_ITEM_PRIORITY_ORDER_SQL}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([session_id], row_to_work_item)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn get_work_item_by_session_and_id_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
) -> Result<Option<SessionWorkItemRecord>, DbError> {
    let sql = format!(
        "SELECT {WORK_ITEM_SELECT_COLUMNS}
         FROM session_work_items
         WHERE session_id = ?1 AND id = ?2
         LIMIT 1"
    );
    conn.query_row(&sql, params![session_id, item_id], row_to_work_item)
        .optional()
        .map_err(DbError::from)
}

fn current_head_seq_on_conn(conn: &Connection) -> Result<i64, DbError> {
    conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))
        .map_err(DbError::from)
}

fn insert_work_item_history_on_tx(
    tx: &Connection,
    item: &SessionWorkItemRecord,
    action: &str,
    actor: WorkItemActor,
    from_status: Option<&str>,
    idempotency_key: Option<&str>,
    created_at: &str,
) -> Result<(), DbError> {
    let depends_json = encode_depends_on_json(&item.depends_on);
    tx.execute(
        "INSERT INTO session_work_item_history
         (session_id, work_item_id, revision, action, actor, from_status, to_status, title, assignee, depends_on_json, verbatim_constraint, evidence_ref, idempotency_key, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            item.session_id,
            item.id,
            item.revision,
            action,
            actor.as_str(),
            from_status,
            item.status,
            item.title,
            item.assignee,
            depends_json,
            item.verbatim_constraint,
            item.evidence_ref,
            idempotency_key,
            created_at,
        ],
    )?;
    Ok(())
}

fn list_session_work_item_history_on_conn(
    conn: &Connection,
    session_id: &str,
    work_item_id: Option<&str>,
) -> Result<Vec<SessionWorkItemHistoryEntry>, DbError> {
    if let Some(item_id) = work_item_id {
        let mut stmt = conn.prepare(
            "SELECT id, session_id, work_item_id, revision, action, actor, from_status, to_status, title, assignee, depends_on_json, verbatim_constraint, evidence_ref, idempotency_key, created_at
             FROM session_work_item_history
             WHERE session_id = ?1 AND work_item_id = ?2
             ORDER BY revision ASC, id ASC",
        )?;
        let rows = stmt
            .query_map(params![session_id, item_id], row_to_history_entry)?
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(rows);
    }
    let mut stmt = conn.prepare(
        "SELECT id, session_id, work_item_id, revision, action, actor, from_status, to_status, title, assignee, depends_on_json, verbatim_constraint, evidence_ref, idempotency_key, created_at
         FROM session_work_item_history
         WHERE session_id = ?1
         ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map([session_id], row_to_history_entry)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn lookup_mutation_receipt_on_tx<T: for<'de> Deserialize<'de>>(
    tx: &Connection,
    session_id: &str,
    idempotency_key: &str,
    operation: &str,
    actor: WorkItemActor,
    request_fingerprint: &str,
) -> Result<Option<T>, DbError> {
    let row: Option<(String, String, String, String, i64)> = tx
        .query_row(
            "SELECT actor, operation, request_fingerprint, response_json, seq
             FROM session_work_item_mutations
             WHERE session_id = ?1 AND idempotency_key = ?2
             LIMIT 1",
            params![session_id, idempotency_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((stored_actor, stored_op, stored_fp, response_json, stored_seq)) = row else {
        return Ok(None);
    };
    if stored_seq < 0 {
        return Err(DbError::Conflict {
            code: ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT,
            message: format!("Stored idempotency receipt for '{idempotency_key}' has invalid seq"),
        });
    }
    if stored_actor != actor.as_str() || stored_op != operation || stored_fp != request_fingerprint
    {
        return Err(DbError::Conflict {
            code: ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT,
            message: format!(
                "Idempotency key '{idempotency_key}' was already used with a different work-item payload"
            ),
        });
    }
    let parsed: T = serde_json::from_str(&response_json).map_err(|err| DbError::Conflict {
        code: ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT,
        message: format!("Stored idempotency receipt for '{idempotency_key}' is unreadable: {err}"),
    })?;
    Ok(Some(parsed))
}

struct MutationReceiptRecord<'a, T> {
    session_id: &'a str,
    idempotency_key: &'a str,
    operation: &'a str,
    actor: WorkItemActor,
    request_fingerprint: &'a str,
    response: &'a T,
    seq: i64,
    created_at: &'a str,
}

fn store_mutation_receipt_on_tx<T: Serialize>(
    tx: &Connection,
    receipt: MutationReceiptRecord<'_, T>,
) -> Result<(), DbError> {
    let MutationReceiptRecord {
        session_id,
        idempotency_key,
        operation,
        actor,
        request_fingerprint,
        response,
        seq,
        created_at,
    } = receipt;
    let response_json = serde_json::to_string(response).map_err(|err| DbError::InvalidInput {
        code: "invalid_work_item_payload",
        message: format!("Failed to encode idempotency receipt: {err}"),
    })?;
    tx.execute(
        "INSERT INTO session_work_item_mutations
         (session_id, idempotency_key, actor, operation, request_fingerprint, response_json, seq, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            session_id,
            idempotency_key,
            actor.as_str(),
            operation,
            request_fingerprint,
            response_json,
            seq,
            created_at,
        ],
    )?;
    tx.execute(
        "DELETE FROM session_work_item_mutations
         WHERE rowid IN (
             SELECT rowid
             FROM session_work_item_mutations
             WHERE session_id = ?1
             ORDER BY seq DESC, created_at DESC, rowid DESC
             LIMIT -1 OFFSET ?2
         )",
        params![
            session_id,
            MAX_WORK_ITEM_MUTATION_RECEIPTS_PER_SESSION as i64
        ],
    )?;
    Ok(())
}

fn encode_optional_nullable_for_fingerprint<T: Serialize>(
    field: &Option<Option<T>>,
) -> serde_json::Value {
    match field {
        None => json!({ "present": false }),
        Some(inner) => json!({ "present": true, "value": inner }),
    }
}

fn encode_presence_for_fingerprint<T: Serialize>(present: bool, value: &T) -> serde_json::Value {
    if present {
        json!({ "present": true, "value": value })
    } else {
        json!({ "present": false })
    }
}

fn dfs_has_cycle<'a>(
    node: &'a str,
    graph: &'a HashMap<String, (String, Vec<String>)>,
    marks: &mut HashMap<&'a str, u8>,
) -> bool {
    marks.insert(node, 1);
    if let Some((_, deps)) = graph.get(node) {
        for dep in deps {
            match marks.get(dep.as_str()).copied().unwrap_or(0) {
                1 => return true,
                0 => {
                    if dfs_has_cycle(dep.as_str(), graph, marks) {
                        return true;
                    }
                }
                _ => {}
            }
        }
    }
    marks.insert(node, 2);
    false
}

fn validate_session_dependencies_on_tx(
    tx: &Connection,
    session_id: &str,
    checked_item_ids: &[String],
) -> Result<(), DbError> {
    if checked_item_ids.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare(
        "SELECT id, status, depends_on_json
         FROM session_work_items
         WHERE session_id = ?1",
    )?;
    let mut graph: HashMap<String, (String, Vec<String>)> = HashMap::new();
    let rows = stmt.query_map([session_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    })?;
    for row in rows {
        let (id, status, deps_raw) = row?;
        graph.insert(id, (status, parse_depends_on_json(deps_raw)));
    }

    for item_id in checked_item_ids {
        let Some((status, deps)) = graph.get(item_id) else {
            continue;
        };
        for dep_id in deps {
            if dep_id == item_id {
                return Err(DbError::InvalidInput {
                    code: ERR_WORK_ITEM_SELF_DEPENDENCY,
                    message: format!("Work item '{item_id}' cannot depend on itself"),
                });
            }
            let Some((dep_status, _)) = graph.get(dep_id) else {
                return Err(DbError::InvalidInput {
                    code: ERR_WORK_ITEM_DEPENDENCY_NOT_FOUND,
                    message: format!(
                        "Dependency '{dep_id}' referenced by work item '{item_id}' does not exist in session '{session_id}'"
                    ),
                });
            };
            if status == WORK_ITEM_STATUS_VERIFIED_DONE && !is_terminal_status(dep_status) {
                return Err(DbError::Conflict {
                    code: ERR_WORK_ITEM_UNMET_DEPENDENCIES,
                    message: format!(
                        "Work item '{item_id}' cannot transition to verified_done while dependency '{dep_id}' is '{dep_status}'"
                    ),
                });
            }
        }
    }

    let mut marks: HashMap<&str, u8> = HashMap::with_capacity(graph.len());
    for item_id in checked_item_ids {
        if let Some((key, _)) = graph.get_key_value(item_id)
            && marks.get(key.as_str()).copied().unwrap_or(0) == 0
            && dfs_has_cycle(key.as_str(), &graph, &mut marks)
        {
            return Err(DbError::InvalidInput {
                code: ERR_WORK_ITEM_DEPENDENCY_CYCLE,
                message: format!("Work item dependency cycle detected involving '{item_id}'"),
            });
        }
    }
    Ok(())
}

fn count_session_work_items_on_conn(conn: &Connection, session_id: &str) -> Result<i64, DbError> {
    conn.query_row(
        "SELECT COUNT(*) FROM session_work_items WHERE session_id = ?1",
        [session_id],
        |r| r.get(0),
    )
    .map_err(DbError::from)
}

fn ensure_session_writable_for_work_items(
    conn: &Connection,
    session: &crate::models::SessionRecord,
) -> Result<(), DbError> {
    if session.archived_at.is_some() || session.status.eq_ignore_ascii_case("archived") {
        return Err(DbError::Conflict {
            code: ERR_SESSION_ARCHIVED,
            message: format!("Session '{}' is archived and read-only", session.id),
        });
    }
    if let Some(project_id) = session
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let project_archived: Option<String> = conn
            .query_row(
                "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                [project_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if project_archived.is_some() {
            return Err(DbError::Conflict {
                code: ERR_SESSION_ARCHIVED,
                message: format!(
                    "Project '{project_id}' for session '{}' is archived and read-only",
                    session.id
                ),
            });
        }
    }
    Ok(())
}

fn default_origin_turn_seq_on_conn(conn: &Connection, session_id: &str) -> Result<i64, DbError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
        [session_id],
        |r| r.get(0),
    )?;
    Ok(count.max(1))
}

struct ValidatedUpsertInput {
    title: String,
    requested_id: Option<String>,
    requested_status: Option<&'static str>,
    provided_assignee: Option<Option<String>>,
    provided_depends_on: Option<Vec<String>>,
    requested_constraint: Option<String>,
    has_constraint_field: bool,
    requested_evidence: Option<String>,
    has_evidence_field: bool,
    origin_turn_seq: Option<i64>,
    project_id: Option<String>,
    expected_revision: Option<i64>,
    idempotency_key: Option<String>,
    actor: WorkItemActor,
}

impl ValidatedUpsertInput {
    fn fingerprint_json(&self) -> serde_json::Value {
        json!({
            "id": self.requested_id,
            "projectId": self.project_id,
            "originTurnSeq": self.origin_turn_seq,
            "title": self.title,
            "assignee": encode_optional_nullable_for_fingerprint(&self.provided_assignee),
            "dependsOn": self.provided_depends_on,
            "verbatimConstraint": encode_presence_for_fingerprint(
                self.has_constraint_field,
                &self.requested_constraint,
            ),
            "status": self.requested_status,
            "evidenceRef": encode_presence_for_fingerprint(
                self.has_evidence_field,
                &self.requested_evidence,
            ),
            "expectedRevision": self.expected_revision,
            "actor": self.actor.as_str(),
        })
    }
}

fn validate_upsert_input(
    input: UpsertSessionWorkItemInput,
) -> Result<ValidatedUpsertInput, DbError> {
    let title = normalize_required_title(&input.title)?;
    let requested_id = normalize_optional_id(input.id.as_deref())?;
    let requested_status = match input.status.as_deref() {
        Some(s) => Some(validate_status(s)?),
        None => None,
    };
    let provided_assignee = match &input.assignee {
        Some(explicit) => Some(normalize_optional_text(
            explicit.as_deref(),
            MAX_ASSIGNEE_CHARS,
            ERR_WORK_ITEM_ASSIGNEE_TOO_LONG,
            "assignee",
        )?),
        None => None,
    };
    let provided_depends_on = match &input.depends_on {
        Some(raw_deps) => Some(normalize_depends_on(raw_deps)?),
        None => None,
    };
    let requested_constraint = normalize_optional_text(
        input.verbatim_constraint.as_deref(),
        MAX_VERBATIM_CONSTRAINT_CHARS,
        ERR_WORK_ITEM_CONSTRAINT_TOO_LONG,
        "verbatimConstraint",
    )?;
    let requested_evidence = normalize_optional_text(
        input.evidence_ref.as_deref(),
        MAX_EVIDENCE_REF_CHARS,
        ERR_WORK_ITEM_EVIDENCE_TOO_LONG,
        "evidenceRef",
    )?;
    if let Some(seq) = input.origin_turn_seq
        && seq < 0
    {
        return Err(DbError::InvalidInput {
            code: "invalid_origin_turn_seq",
            message: "originTurnSeq must be a non-negative integer".to_string(),
        });
    }
    let expected_revision = validate_expected_revision(input.expected_revision, 0)?;
    let idempotency_key = normalize_optional_idempotency_key(input.idempotency_key.as_deref())?;
    Ok(ValidatedUpsertInput {
        title,
        requested_id,
        requested_status,
        provided_assignee,
        provided_depends_on,
        requested_constraint,
        has_constraint_field: input.verbatim_constraint.is_some(),
        requested_evidence,
        has_evidence_field: input.evidence_ref.is_some(),
        origin_turn_seq: input.origin_turn_seq,
        project_id: input.project_id,
        expected_revision,
        idempotency_key,
        actor: input.actor,
    })
}

fn upsert_session_work_item_on_tx(
    tx: &Connection,
    session: &crate::models::SessionRecord,
    validated: ValidatedUpsertInput,
    history_idempotency_key: Option<&str>,
) -> Result<UpsertSessionWorkItemOutcome, DbError> {
    let session_id = session.id.as_str();
    let now = now_iso();

    if let Some(ref item_id) = validated.requested_id
        && let Some(existing) = get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?
    {
        let next_status = validated
            .requested_status
            .unwrap_or(existing.status.as_str());
        if validated.actor == WorkItemActor::AgentMcp && existing.is_terminal() {
            return Err(DbError::Forbidden {
                code: ERR_MCP_TERMINAL_STATUS_LOCKED,
                message: "Agent MCP calls cannot reopen or mutate a terminal work item".to_string(),
            });
        }
        if let Some(expected_rev) = validated.expected_revision
            && existing.revision != expected_rev
        {
            return Err(DbError::Conflict {
                code: ERR_WORK_ITEM_REVISION_CONFLICT,
                message: format!(
                    "Stale work item edit for '{item_id}': expected revision {expected_rev}, current revision is {}",
                    existing.revision
                ),
            });
        }
        if existing.is_terminal() {
            return Err(DbError::Conflict {
                code: ERR_WORK_ITEM_TERMINAL_REVIVAL_BLOCKED,
                message: format!(
                    "Work item '{item_id}' is already terminal ('{}') and cannot be revived or overwritten via upsert",
                    existing.status
                ),
            });
        }
        enforce_actor_status_and_evidence_policy(
            validated.actor,
            next_status,
            validated.requested_evidence.as_deref(),
        )?;
        let provided_evidence = validated
            .has_evidence_field
            .then(|| validated.requested_evidence.clone());
        let next_evidence = resolve_next_evidence(Some(&existing), next_status, provided_evidence)?;

        let next_constraint = if validated.has_constraint_field {
            if validated.actor == WorkItemActor::AgentMcp
                && validated.requested_constraint != existing.verbatim_constraint
            {
                return Err(DbError::Forbidden {
                    code: ERR_MCP_CONSTRAINT_IMMUTABLE,
                    message:
                        "Agent MCP calls cannot modify an existing work item's verbatimConstraint"
                            .to_string(),
                });
            }
            validated.requested_constraint
        } else {
            existing.verbatim_constraint.clone()
        };
        let next_assignee = match validated.provided_assignee {
            Some(explicit) => explicit,
            None => existing.assignee.clone(),
        };
        let next_depends_on = match validated.provided_depends_on {
            Some(explicit) => explicit,
            None => existing.depends_on.clone(),
        };
        let next_origin_seq = validated
            .origin_turn_seq
            .unwrap_or(existing.origin_turn_seq);
        let next_project_id = validated
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or(existing.project_id.clone())
            .or(session.project_id.clone());

        let next_done_report =
            if next_status != existing.status || validated.title != existing.title {
                None
            } else {
                existing.done_report.clone()
            };

        if next_project_id == existing.project_id
            && next_origin_seq == existing.origin_turn_seq
            && validated.title == existing.title
            && next_assignee == existing.assignee
            && next_depends_on == existing.depends_on
            && next_constraint == existing.verbatim_constraint
            && next_status == existing.status
            && next_evidence == existing.evidence_ref
            && next_done_report == existing.done_report
        {
            let seq = current_head_seq_on_conn(tx)?;
            return Ok(UpsertSessionWorkItemOutcome {
                item: existing,
                created: false,
                seq,
                deduplicated: true,
            });
        }

        let next_depends_json = encode_depends_on_json(&next_depends_on);
        let next_done_report_evidence = next_done_report.as_ref().map(|r| r.evidence.as_str());
        let next_done_report_at = next_done_report.as_ref().map(|r| r.reported_at.as_str());
        tx.execute(
            "UPDATE session_work_items
             SET project_id = ?2,
                 origin_turn_seq = ?3,
                 title = ?4,
                 assignee = ?5,
                 depends_on_json = ?6,
                 verbatim_constraint = ?7,
                 status = ?8,
                 evidence_ref = ?9,
                 done_report_evidence = ?10,
                 done_report_at = ?11,
                 revision = revision + 1,
                 updated_at = ?12
             WHERE session_id = ?13 AND id = ?1",
            params![
                item_id,
                next_project_id,
                next_origin_seq,
                validated.title,
                next_assignee,
                next_depends_json,
                next_constraint,
                next_status,
                next_evidence,
                next_done_report_evidence,
                next_done_report_at,
                now,
                session_id,
            ],
        )?;
        let updated = get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?
            .ok_or_else(|| DbError::NotFound {
                code: "work_item_not_found",
                message: format!("Work item '{item_id}' not found"),
            })?;
        insert_work_item_history_on_tx(
            tx,
            &updated,
            "updated",
            validated.actor,
            Some(existing.status.as_str()),
            history_idempotency_key,
            &now,
        )?;
        let seq = append_event_on_conn(
            tx,
            Some(session_id),
            "session.work_items.updated",
            &json!({
                "sessionId": session_id,
                "workItem": updated,
                "action": "updated",
            }),
        )?;
        return Ok(UpsertSessionWorkItemOutcome {
            item: updated,
            created: false,
            seq,
            deduplicated: false,
        });
    }

    if let Some(expected_rev) = validated.expected_revision
        && expected_rev != 0
    {
        return Err(DbError::Conflict {
            code: ERR_WORK_ITEM_REVISION_CONFLICT,
            message: format!(
                "Stale work item edit: expected revision {expected_rev}, but work item does not exist"
            ),
        });
    }

    let existing_count = count_session_work_items_on_conn(tx, session_id)?;
    if existing_count >= MAX_WORK_ITEMS_PER_SESSION as i64 {
        return Err(DbError::InvalidInput {
            code: ERR_WORK_ITEM_LIMIT_EXCEEDED,
            message: format!("Session work item limit ({MAX_WORK_ITEMS_PER_SESSION}) exceeded"),
        });
    }

    let status = validated.requested_status.unwrap_or(WORK_ITEM_STATUS_OPEN);
    enforce_actor_status_and_evidence_policy(
        validated.actor,
        status,
        validated.requested_evidence.as_deref(),
    )?;
    let stored_evidence = resolve_next_evidence(
        None,
        status,
        validated
            .has_evidence_field
            .then(|| validated.requested_evidence.clone()),
    )?;
    let id = validated
        .requested_id
        .unwrap_or_else(|| format!("wi-{}", new_uuid()));
    let origin_turn_seq = match validated.origin_turn_seq {
        Some(seq) => seq,
        None => default_origin_turn_seq_on_conn(tx, session_id)?,
    };
    let project_id = validated
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| session.project_id.clone());
    let assignee = validated.provided_assignee.flatten();
    let depends_on = validated.provided_depends_on.unwrap_or_default();
    let depends_json = encode_depends_on_json(&depends_on);

    tx.execute(
        "INSERT INTO session_work_items
         (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, done_report_evidence, done_report_at, revision, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL, 1, ?11, ?12)",
        params![
            id,
            session_id,
            project_id,
            origin_turn_seq,
            validated.title,
            assignee,
            depends_json,
            validated.requested_constraint,
            status,
            stored_evidence,
            now,
            now,
        ],
    )?;
    let created_item =
        get_work_item_by_session_and_id_on_conn(tx, session_id, &id)?.ok_or_else(|| {
            DbError::NotFound {
                code: "work_item_not_found",
                message: format!("Work item '{id}' not found"),
            }
        })?;
    insert_work_item_history_on_tx(
        tx,
        &created_item,
        "created",
        validated.actor,
        None,
        history_idempotency_key,
        &now,
    )?;
    let seq = append_event_on_conn(
        tx,
        Some(session_id),
        "session.work_items.updated",
        &json!({
            "sessionId": session_id,
            "workItem": created_item,
            "action": "created",
        }),
    )?;
    Ok(UpsertSessionWorkItemOutcome {
        item: created_item,
        created: true,
        seq,
        deduplicated: false,
    })
}

impl DeskDb {
    /// Lists all work items for a session ordered by active priority (`in_progress`, `blocked`, `open`, terminal) then `(origin_turn_seq, created_at, id)`.
    pub fn list_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionWorkItemRecord>, DbError> {
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            list_session_work_items_on_conn(conn, session_id)
        })
    }

    /// Fetches a single session work item by `(session_id, item_id)`.
    pub fn get_session_work_item(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<SessionWorkItemRecord, DbError> {
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            get_work_item_by_session_and_id_on_conn(conn, session_id, item_id)?.ok_or_else(|| {
                DbError::NotFound {
                    code: "work_item_not_found",
                    message: format!("Work item '{item_id}' not found in session '{session_id}'"),
                }
            })
        })
    }

    /// Lists persistent work-item mutation and completion history for a session or a specific work item.
    pub fn list_session_work_item_history(
        &self,
        session_id: &str,
        work_item_id: Option<&str>,
    ) -> Result<Vec<SessionWorkItemHistoryEntry>, DbError> {
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            if let Some(item_id) = work_item_id
                && get_work_item_by_session_and_id_on_conn(conn, session_id, item_id)?.is_none()
            {
                return Err(DbError::NotFound {
                    code: "work_item_not_found",
                    message: format!("Work item '{item_id}' not found in session '{session_id}'"),
                });
            }
            list_session_work_item_history_on_conn(conn, session_id, work_item_id)
        })
    }

    /// Lists only unfinished (`in_progress`, `blocked`, `open`) work items for a session in priority order.
    pub fn list_open_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionWorkItemRecord>, DbError> {
        let sql = format!(
            "SELECT {WORK_ITEM_SELECT_COLUMNS}
             FROM session_work_items
             WHERE session_id = ?1
               AND status IN ('open', 'in_progress', 'blocked')
             ORDER BY {WORK_ITEM_PRIORITY_ORDER_SQL}"
        );
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map([session_id], row_to_work_item)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Creates or updates a session work item while enforcing completion evidence, dependencies, optimistic concurrency, idempotency, per-session limits, and caller boundaries.
    pub fn upsert_session_work_item(
        &self,
        session_id: &str,
        input: UpsertSessionWorkItemInput,
    ) -> Result<UpsertSessionWorkItemOutcome, DbError> {
        let validated = validate_upsert_input(input)?;
        let actor = validated.actor;
        let idempotency_key = validated.idempotency_key.clone();
        let fingerprint = sha256_hex(validated.fingerprint_json().to_string().as_bytes());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                ensure_session_writable_for_work_items(tx, &session)?;
                if let Some(ref key) = idempotency_key
                    && let Some(mut cached) = lookup_mutation_receipt_on_tx::<
                        UpsertSessionWorkItemOutcome,
                    >(
                        tx, session_id, key, "upsert", actor, &fingerprint
                    )?
                {
                    cached.deduplicated = true;
                    return Ok(cached);
                }
                let outcome = upsert_session_work_item_on_tx(
                    tx,
                    &session,
                    validated,
                    idempotency_key.as_deref(),
                )?;
                if !outcome.deduplicated {
                    validate_session_dependencies_on_tx(
                        tx,
                        session_id,
                        std::slice::from_ref(&outcome.item.id),
                    )?;
                }
                if let Some(ref key) = idempotency_key {
                    let now = now_iso();
                    store_mutation_receipt_on_tx(
                        tx,
                        MutationReceiptRecord {
                            session_id,
                            idempotency_key: key,
                            operation: "upsert",
                            actor,
                            request_fingerprint: &fingerprint,
                            response: &outcome,
                            seq: outcome.seq,
                            created_at: &now,
                        },
                    )?;
                }
                Ok(outcome)
            })
        })
    }

    #[cfg(test)]
    fn upsert_session_work_items_batch(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
    ) -> Result<Vec<UpsertSessionWorkItemOutcome>, DbError> {
        let batch =
            self.upsert_session_work_items_batch_with_idempotency(session_id, inputs, None)?;
        Ok(batch.outcomes)
    }

    /// Atomically creates or updates a batch of session work items with optional batch-level idempotency deduplication.
    pub fn upsert_session_work_items_batch_with_idempotency(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
        batch_idempotency_key: Option<&str>,
    ) -> Result<BatchUpsertSessionWorkItemsOutcome, DbError> {
        if inputs.is_empty() {
            return Err(DbError::InvalidInput {
                code: ERR_WORK_ITEMS_BATCH_EMPTY,
                message: "items must be a non-empty array".to_string(),
            });
        }
        if inputs.len() > MAX_WORK_ITEMS_PER_SESSION {
            return Err(DbError::InvalidInput {
                code: ERR_WORK_ITEM_LIMIT_EXCEEDED,
                message: format!("Session work item limit ({MAX_WORK_ITEMS_PER_SESSION}) exceeded"),
            });
        }
        let norm_batch_key = normalize_optional_idempotency_key(batch_idempotency_key)?;
        let validated_items: Vec<ValidatedUpsertInput> = inputs
            .into_iter()
            .map(validate_upsert_input)
            .collect::<Result<Vec<_>, _>>()?;
        let mut seen_batch_ids: HashSet<&str> = HashSet::with_capacity(validated_items.len());
        for item in &validated_items {
            if let Some(ref item_id) = item.requested_id
                && !seen_batch_ids.insert(item_id.as_str())
            {
                return Err(DbError::InvalidInput {
                    code: ERR_WORK_ITEM_DUPLICATE_BATCH_ID,
                    message: format!("Duplicate work item id '{item_id}' in batch payload"),
                });
            }
        }
        let batch_actor = validated_items[0].actor;
        let fingerprint_items: Vec<serde_json::Value> = validated_items
            .iter()
            .map(ValidatedUpsertInput::fingerprint_json)
            .collect();
        let fingerprint = sha256_hex(json!({ "items": fingerprint_items }).to_string().as_bytes());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                ensure_session_writable_for_work_items(tx, &session)?;
                if let Some(ref key) = norm_batch_key
                    && let Some(mut cached) =
                        lookup_mutation_receipt_on_tx::<BatchUpsertSessionWorkItemsOutcome>(
                            tx,
                            session_id,
                            key,
                            "batch_upsert",
                            batch_actor,
                            &fingerprint,
                        )?
                {
                    cached.deduplicated = true;
                    for item_outcome in &mut cached.outcomes {
                        item_outcome.deduplicated = true;
                    }
                    return Ok(cached);
                }
                let mut outcomes = Vec::with_capacity(validated_items.len());
                let mut mutated_ids = Vec::with_capacity(validated_items.len());
                for item in validated_items {
                    let outcome = upsert_session_work_item_on_tx(
                        tx,
                        &session,
                        item,
                        norm_batch_key.as_deref(),
                    )?;
                    if !outcome.deduplicated {
                        mutated_ids.push(outcome.item.id.clone());
                    }
                    outcomes.push(outcome);
                }
                if !mutated_ids.is_empty() {
                    validate_session_dependencies_on_tx(tx, session_id, &mutated_ids)?;
                }
                let all_deduplicated = outcomes.iter().all(|o| o.deduplicated);
                let result = BatchUpsertSessionWorkItemsOutcome {
                    outcomes,
                    deduplicated: all_deduplicated,
                };
                if let Some(ref key) = norm_batch_key {
                    let last_seq = result
                        .outcomes
                        .last()
                        .map(|o| o.seq)
                        .unwrap_or_else(|| current_head_seq_on_conn(tx).unwrap_or(0));
                    let now = now_iso();
                    store_mutation_receipt_on_tx(
                        tx,
                        MutationReceiptRecord {
                            session_id,
                            idempotency_key: key,
                            operation: "batch_upsert",
                            actor: batch_actor,
                            request_fingerprint: &fingerprint,
                            response: &result,
                            seq: last_seq,
                            created_at: &now,
                        },
                    )?;
                }
                Ok(result)
            })
        })
    }

    /// Transitions an existing session work item's status and optional evidence/fields while enforcing completion evidence and caller boundaries.
    pub fn transition_session_work_item(
        &self,
        session_id: &str,
        item_id: &str,
        input: TransitionSessionWorkItemInput,
    ) -> Result<(SessionWorkItemRecord, i64), DbError> {
        let outcome = self.transition_session_work_item_with_outcome(session_id, item_id, input)?;
        Ok((outcome.item, outcome.seq))
    }

    /// Transitions an existing session work item and returns full outcome metadata including idempotent replay status.
    pub fn transition_session_work_item_with_outcome(
        &self,
        session_id: &str,
        item_id: &str,
        input: TransitionSessionWorkItemInput,
    ) -> Result<TransitionSessionWorkItemOutcome, DbError> {
        let requested_status = match input.status.as_deref() {
            Some(s) => Some(validate_status(s)?),
            None => None,
        };
        let requested_title = match input.title.as_deref() {
            Some(t) => Some(normalize_required_title(t)?),
            None => None,
        };
        let provided_assignee = match &input.assignee {
            Some(explicit) => Some(normalize_optional_text(
                explicit.as_deref(),
                MAX_ASSIGNEE_CHARS,
                ERR_WORK_ITEM_ASSIGNEE_TOO_LONG,
                "assignee",
            )?),
            None => None,
        };
        let provided_depends_on = match &input.depends_on {
            Some(raw_deps) => Some(normalize_depends_on(raw_deps)?),
            None => None,
        };
        let provided_evidence = match &input.evidence_ref {
            Some(explicit) => Some(normalize_optional_text(
                explicit.as_deref(),
                MAX_EVIDENCE_REF_CHARS,
                ERR_WORK_ITEM_EVIDENCE_TOO_LONG,
                "evidenceRef",
            )?),
            None => None,
        };
        let provided_done_evidence = match input.done_evidence.as_deref() {
            Some(raw) => {
                if input.actor != WorkItemActor::AgentMcp {
                    return Err(DbError::InvalidInput {
                        code: "invalid_work_item_evidence",
                        message: "doneEvidence is only accepted on agent MCP transitions"
                            .to_string(),
                    });
                }
                Some(normalize_done_evidence_input(raw)?)
            }
            None => None,
        };
        let provided_constraint = match &input.verbatim_constraint {
            Some(explicit) => Some(normalize_optional_text(
                explicit.as_deref(),
                MAX_VERBATIM_CONSTRAINT_CHARS,
                ERR_WORK_ITEM_CONSTRAINT_TOO_LONG,
                "verbatimConstraint",
            )?),
            None => None,
        };
        let expected_revision = validate_expected_revision(input.expected_revision, 1)?;
        let idempotency_key = normalize_optional_idempotency_key(input.idempotency_key.as_deref())?;
        let mut request = json!({
            "itemId": item_id,
            "status": requested_status,
            "title": requested_title,
            "assignee": encode_optional_nullable_for_fingerprint(&provided_assignee),
            "dependsOn": provided_depends_on,
            "evidenceRef": encode_optional_nullable_for_fingerprint(&provided_evidence),
            "verbatimConstraint": encode_optional_nullable_for_fingerprint(&provided_constraint),
            "expectedRevision": expected_revision,
            "allowReopen": input.allow_reopen,
            "actor": input.actor.as_str(),
        });
        if let Some(ref evidence) = provided_done_evidence {
            request["doneEvidence"] = json!(evidence);
        }
        let fingerprint = sha256_hex(request.to_string().as_bytes());

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                ensure_session_writable_for_work_items(tx, &session)?;
                if let Some(ref key) = idempotency_key
                    && let Some(mut cached) = lookup_mutation_receipt_on_tx::<
                        TransitionSessionWorkItemOutcome,
                    >(tx, session_id, key, "transition", input.actor, &fingerprint)?
                {
                    cached.deduplicated = true;
                    return Ok(cached);
                }
                let existing =
                    get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?.ok_or_else(
                        || DbError::NotFound {
                            code: "work_item_not_found",
                            message: format!(
                                "Work item '{item_id}' not found in session '{session_id}'"
                            ),
                        },
                    )?;

                let next_status = requested_status.unwrap_or(existing.status.as_str());
                if input.actor == WorkItemActor::AgentMcp && existing.is_terminal() {
                    return Err(DbError::Forbidden {
                        code: ERR_MCP_TERMINAL_STATUS_LOCKED,
                        message: "Agent MCP calls cannot reopen or mutate a terminal work item"
                            .to_string(),
                    });
                }
                if let Some(expected_rev) = expected_revision
                    && existing.revision != expected_rev
                {
                    return Err(DbError::Conflict {
                        code: ERR_WORK_ITEM_REVISION_CONFLICT,
                        message: format!(
                            "Stale work item transition for '{item_id}': expected revision {expected_rev}, current revision is {}",
                            existing.revision
                        ),
                    });
                }
                if existing.is_terminal()
                    && !is_terminal_status(next_status)
                    && input.allow_reopen == Some(false)
                {
                    return Err(DbError::Conflict {
                        code: ERR_WORK_ITEM_TERMINAL_REVIVAL_BLOCKED,
                        message: format!(
                            "Work item '{item_id}' is already terminal ('{}') and reopen is disallowed",
                            existing.status
                        ),
                    });
                }
                let raw_provided_evidence = provided_evidence
                    .as_ref()
                    .and_then(|opt| opt.as_deref());
                enforce_actor_status_and_evidence_policy(
                    input.actor,
                    next_status,
                    raw_provided_evidence,
                )?;
                if let Some(ref done_ev) = provided_done_evidence {
                    enforce_actor_status_and_evidence_policy(
                        input.actor,
                        next_status,
                        Some(done_ev.as_str()),
                    )?;
                    if next_status != WORK_ITEM_STATUS_IN_PROGRESS {
                        return Err(DbError::InvalidInput {
                            code: "invalid_work_item_evidence",
                            message: "doneEvidence is only allowed when status is in_progress"
                                .to_string(),
                        });
                    }
                    if is_provider_checklist_evidence_ref(done_ev) {
                        return Err(DbError::InvalidInput {
                            code: ERR_PROVIDER_CHECKLIST_NOT_EVIDENCE,
                            message: "Provider checklist output (todo_list / TodoWrite) is not verified completion evidence and does not grant run.done."
                                .to_string(),
                        });
                    }
                }
                let next_evidence =
                    resolve_next_evidence(Some(&existing), next_status, provided_evidence.clone())?;

                let next_title = requested_title.clone().unwrap_or_else(|| existing.title.clone());
                let next_assignee = match &provided_assignee {
                    Some(explicit) => explicit.clone(),
                    None => existing.assignee.clone(),
                };
                let next_depends_on = match &provided_depends_on {
                    Some(explicit) => explicit.clone(),
                    None => existing.depends_on.clone(),
                };
                let next_constraint = match &provided_constraint {
                    Some(explicit) => {
                        if input.actor == WorkItemActor::AgentMcp
                            && *explicit != existing.verbatim_constraint
                        {
                            return Err(DbError::Forbidden {
                                code: ERR_MCP_CONSTRAINT_IMMUTABLE,
                                message: "Agent MCP calls cannot modify an existing work item's verbatimConstraint"
                                    .to_string(),
                            });
                        }
                        explicit.clone()
                    }
                    None => existing.verbatim_constraint.clone(),
                };

                let now = now_iso();
                let next_done_report = provided_done_evidence.as_ref().map(|evidence| {
                    SessionWorkItemDoneReport {
                        evidence: evidence.clone(),
                        reported_at: now.clone(),
                    }
                });

                if next_title == existing.title
                    && next_assignee == existing.assignee
                    && next_depends_on == existing.depends_on
                    && next_constraint == existing.verbatim_constraint
                    && next_status == existing.status
                    && next_evidence == existing.evidence_ref
                    && next_done_report == existing.done_report
                {
                    let seq = current_head_seq_on_conn(tx)?;
                    let outcome = TransitionSessionWorkItemOutcome {
                        item: existing,
                        seq,
                        deduplicated: true,
                    };
                    if let Some(ref key) = idempotency_key {
                        store_mutation_receipt_on_tx(
                            tx,
                            MutationReceiptRecord {
                                session_id,
                                idempotency_key: key,
                                operation: "transition",
                                actor: input.actor,
                                request_fingerprint: &fingerprint,
                                response: &outcome,
                                seq,
                                created_at: &now,
                            },
                        )?;
                    }
                    return Ok(outcome);
                }

                let next_depends_json = encode_depends_on_json(&next_depends_on);
                let next_done_report_evidence =
                    next_done_report.as_ref().map(|r| r.evidence.as_str());
                let next_done_report_at =
                    next_done_report.as_ref().map(|r| r.reported_at.as_str());

                tx.execute(
                    "UPDATE session_work_items
                     SET title = ?2,
                         assignee = ?3,
                         depends_on_json = ?4,
                         verbatim_constraint = ?5,
                         status = ?6,
                         evidence_ref = ?7,
                         done_report_evidence = ?8,
                         done_report_at = ?9,
                         revision = revision + 1,
                         updated_at = ?10
                     WHERE session_id = ?11 AND id = ?1",
                    params![
                        item_id,
                        next_title,
                        next_assignee,
                        next_depends_json,
                        next_constraint,
                        next_status,
                        next_evidence,
                        next_done_report_evidence,
                        next_done_report_at,
                        now,
                        session_id,
                    ],
                )?;
                validate_session_dependencies_on_tx(tx, session_id, &[item_id.to_string()])?;
                let updated =
                    get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?.ok_or_else(
                        || DbError::NotFound {
                            code: "work_item_not_found",
                            message: format!("Work item '{item_id}' not found"),
                        },
                    )?;
                insert_work_item_history_on_tx(
                    tx,
                    &updated,
                    "transitioned",
                    input.actor,
                    Some(existing.status.as_str()),
                    idempotency_key.as_deref(),
                    &now,
                )?;
                let seq = append_event_on_conn(
                    tx,
                    Some(session_id),
                    "session.work_items.updated",
                    &json!({
                        "sessionId": session_id,
                        "workItem": updated,
                        "action": "transitioned",
                    }),
                )?;
                let outcome = TransitionSessionWorkItemOutcome {
                    item: updated,
                    seq,
                    deduplicated: false,
                };
                if let Some(ref key) = idempotency_key {
                    store_mutation_receipt_on_tx(
                        tx,
                        MutationReceiptRecord {
                            session_id,
                            idempotency_key: key,
                            operation: "transition",
                            actor: input.actor,
                            request_fingerprint: &fingerprint,
                            response: &outcome,
                            seq,
                            created_at: &now,
                        },
                    )?;
                }
                Ok(outcome)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::{
        ERR_EVIDENCE_REQUIRED_FOR_COMPLETION, TransitionSessionWorkItemInput,
        UpsertSessionWorkItemInput, WORK_ITEM_STATUS_BLOCKED, WORK_ITEM_STATUS_DROPPED_BY_USER,
        WORK_ITEM_STATUS_IN_PROGRESS, WORK_ITEM_STATUS_OPEN, WORK_ITEM_STATUS_VERIFIED_DONE,
        WORK_ITEM_USER_CONFIRMED_EVIDENCE,
    };
    use crate::{DbError, DeskDb};

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    fn open_test_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db")
    }

    #[test]
    fn work_items_crud_ordering_and_snapshot_inclusion() {
        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "/tmp",
                    "title": "Work item test"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let out_b = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-2".to_string()),
                    origin_turn_seq: Some(2),
                    title: "Second task".to_string(),
                    verbatim_constraint: Some("Never modify Cargo.lock".to_string()),
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    ..Default::default()
                },
            )
            .expect("insert second");
        assert!(out_b.created);

        let out_a = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-1".to_string()),
                    origin_turn_seq: Some(1),
                    title: "First task".to_string(),
                    verbatim_constraint: Some("Keep raw hex count at 0".to_string()),
                    ..Default::default()
                },
            )
            .expect("insert first");
        assert!(out_a.created);
        assert_eq!(out_a.item.status, WORK_ITEM_STATUS_OPEN);

        let updated_a = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-1".to_string()),
                    title: "First task refined".to_string(),
                    status: Some(WORK_ITEM_STATUS_BLOCKED.to_string()),
                    ..Default::default()
                },
            )
            .expect("upsert existing");
        assert!(!updated_a.created);
        assert_eq!(updated_a.item.status, WORK_ITEM_STATUS_BLOCKED);
        assert_eq!(
            updated_a.item.verbatim_constraint.as_deref(),
            Some("Keep raw hex count at 0")
        );

        let listed = db.list_session_work_items(&session.id).expect("list");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, "wi-2");
        assert_eq!(listed[1].id, "wi-1");

        let snap = db.session_snapshot(&session.id, None).expect("snapshot");
        assert_eq!(snap.work_items.len(), 2);
        assert_eq!(snap.work_items[0].id, "wi-2");
        assert_eq!(snap.work_items[1].id, "wi-1");
    }

    #[test]
    fn self_reported_verified_done_without_evidence_is_rejected_by_rust_and_sqlite() {
        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "worker",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let create_err = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-fake".to_string()),
                    title: "Claim done without proof".to_string(),
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: None,
                    ..Default::default()
                },
            )
            .expect_err("must reject verified_done without evidence");
        assert!(matches!(
            create_err,
            DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
        ));

        let created = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-real".to_string()),
                    title: "Run unit tests".to_string(),
                    ..Default::default()
                },
            )
            .expect("create open item");

        let transition_err = db
            .transition_session_work_item(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("   ".to_string())),
                    ..Default::default()
                },
            )
            .expect_err("must reject whitespace-only evidence");
        assert!(matches!(
            transition_err,
            DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
        ));

        let raw_sql_err = db.with_conn(|conn| {
            conn.execute(
                "UPDATE session_work_items SET status = 'verified_done', evidence_ref = NULL WHERE id = ?1",
                [&created.item.id],
            )
            .map_err(DbError::from)
        });
        assert!(
            raw_sql_err.is_err(),
            "SQLite CHECK constraint must reject verified_done without evidence_ref"
        );

        let (done, _) = db
            .transition_session_work_item(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE.to_string())),
                    ..Default::default()
                },
            )
            .expect("allow verified_done with evidence");
        assert_eq!(done.status, WORK_ITEM_STATUS_VERIFIED_DONE);
        assert_eq!(
            done.evidence_ref.as_deref(),
            Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE)
        );
        assert!(!done.is_open_for_reinjection());

        let open_after = db
            .list_open_session_work_items(&session.id)
            .expect("list open");
        assert!(open_after.is_empty());

        let (dropped, _) = db
            .transition_session_work_item(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
                    ..Default::default()
                },
            )
            .expect("allow dropped_by_user without new evidence");
        assert_eq!(dropped.status, WORK_ITEM_STATUS_DROPPED_BY_USER);
        assert_eq!(dropped.evidence_ref, None);
    }

    #[test]
    fn non_terminal_status_clears_evidence_and_blocks_stale_or_preseeded_verified_done_bypass() {
        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "worker",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let seeded = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-preseed".to_string()),
                    title: "Preseeded open item".to_string(),
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    evidence_ref: Some("pending".to_string()),
                    ..Default::default()
                },
            )
            .expect("create open item with preseeded evidence");
        assert_eq!(seeded.item.evidence_ref, None);

        let bypass_err = db
            .transition_session_work_item(
                &session.id,
                "wi-preseed",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: None,
                    ..Default::default()
                },
            )
            .expect_err("must reject verified_done without fresh evidence");
        assert!(matches!(
            bypass_err,
            DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
        ));

        let upsert_bypass_err = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-preseed".to_string()),
                    title: "Preseeded open item".to_string(),
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: None,
                    ..Default::default()
                },
            )
            .expect_err("must reject upsert to verified_done without fresh evidence");
        assert!(matches!(
            upsert_bypass_err,
            DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
        ));

        let (done, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-preseed",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("cargo test PASS".to_string())),
                    ..Default::default()
                },
            )
            .expect("verify with fresh evidence");
        assert_eq!(done.evidence_ref.as_deref(), Some("cargo test PASS"));

        let (reopened, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-preseed",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    ..Default::default()
                },
            )
            .expect("user reopens verified item");
        assert_eq!(reopened.status, WORK_ITEM_STATUS_OPEN);
        assert_eq!(reopened.evidence_ref, None);

        let reverify_err = db
            .transition_session_work_item(
                &session.id,
                "wi-preseed",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: None,
                    ..Default::default()
                },
            )
            .expect_err("reopened item must require fresh evidence to re-verify");
        assert!(matches!(
            reverify_err,
            DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
        ));
    }

    #[test]
    fn agent_mcp_actor_enforces_user_only_guards_while_user_host_keeps_control() {
        use super::{
            ERR_MCP_CONSTRAINT_IMMUTABLE, ERR_MCP_TERMINAL_STATUS_LOCKED,
            ERR_MCP_USER_CONFIRMED_FORBIDDEN, ERR_MCP_USER_ONLY_STATUS, WorkItemActor,
        };

        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "worker",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        db.upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-guard".to_string()),
                title: "Strict task".to_string(),
                verbatim_constraint: Some("Never skip tests".to_string()),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("create item");

        let spoof_err = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE.to_string())),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not spoof user_confirmed");
        assert!(matches!(
            spoof_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_USER_CONFIRMED_FORBIDDEN
        ));

        let drop_err = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not transition to dropped_by_user");
        assert!(matches!(
            drop_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_USER_ONLY_STATUS
        ));

        let mutate_constraint_err = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-guard".to_string()),
                    title: "Strict task".to_string(),
                    verbatim_constraint: Some("Relaxed constraint".to_string()),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not overwrite existing verbatim_constraint");
        assert!(matches!(
            mutate_constraint_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_CONSTRAINT_IMMUTABLE
        ));

        let create_done_err = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-mcp-self-done".to_string()),
                    title: "Self-reported done item".to_string(),
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some("run.done:sha256:abc123".to_string()),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not create verified_done item");
        assert!(matches!(
            create_done_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_USER_ONLY_STATUS
        ));

        let self_done_err = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("run.done:sha256:abc123".to_string())),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not self-report verified_done");
        assert!(matches!(
            self_done_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_USER_ONLY_STATUS
        ));

        let (in_prog, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect("agent may transition among non-terminal statuses");
        assert_eq!(in_prog.status, WORK_ITEM_STATUS_IN_PROGRESS);

        let (done, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE.to_string())),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("user host can confirm verified_done");
        assert_eq!(done.status, WORK_ITEM_STATUS_VERIFIED_DONE);
        assert_eq!(
            done.evidence_ref.as_deref(),
            Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE)
        );

        let mutate_terminal_err = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-guard".to_string()),
                    title: "Tampered terminal title".to_string(),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not mutate fields on a terminal work item");
        assert!(matches!(
            mutate_terminal_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
        ));

        let reopen_err = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not reopen verified_done item");
        assert!(matches!(
            reopen_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
        ));

        let same_status_upsert_err = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-guard".to_string()),
                    origin_turn_seq: Some(99),
                    title: "Tampered terminal title".to_string(),
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some("tampered-evidence".to_string()),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not overwrite terminal item via same-status upsert");
        assert!(matches!(
            same_status_upsert_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
        ));

        let omit_status_upsert_err = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-guard".to_string()),
                    title: "Tampered without status".to_string(),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not overwrite terminal item when omitting status");
        assert!(matches!(
            omit_status_upsert_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
        ));

        let same_status_trans_err = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    title: Some("Tampered transition title".to_string()),
                    evidence_ref: Some(Some("tampered-evidence".to_string())),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not overwrite terminal item via same-status transition");
        assert!(matches!(
            same_status_trans_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
        ));

        let stored = db
            .list_session_work_items(&session.id)
            .expect("list after locked attempts");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].title, "Strict task");
        assert_eq!(
            stored[0].evidence_ref.as_deref(),
            Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE)
        );
        assert_eq!(stored[0].origin_turn_seq, done.origin_turn_seq);

        let (reopened_by_user, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    verbatim_constraint: Some(Some("Updated by user".to_string())),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("user host can reopen and edit constraint");
        assert_eq!(reopened_by_user.status, WORK_ITEM_STATUS_OPEN);
        assert_eq!(
            reopened_by_user.verbatim_constraint.as_deref(),
            Some("Updated by user")
        );

        let (dropped_by_user, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("user host can drop item");
        assert_eq!(dropped_by_user.status, WORK_ITEM_STATUS_DROPPED_BY_USER);

        let dropped_mutate_err = db
            .transition_session_work_item(
                &session.id,
                "wi-guard",
                TransitionSessionWorkItemInput {
                    title: Some("Mutate dropped title".to_string()),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("agent must not mutate dropped_by_user item");
        assert!(matches!(
            dropped_mutate_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
        ));
    }

    #[test]
    fn composite_pk_isolates_same_id_across_sessions_and_enforces_limits() {
        use super::{
            ERR_WORK_ITEM_CONSTRAINT_TOO_LONG, ERR_WORK_ITEM_LIMIT_EXCEEDED,
            MAX_WORK_ITEMS_PER_SESSION,
        };

        let db = open_test_db();
        let (sess_a, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create sess a");
        let (sess_b, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create sess b");

        let a_out = db
            .upsert_session_work_item(
                &sess_a.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-1".to_string()),
                    title: "Session A item".to_string(),
                    ..Default::default()
                },
            )
            .expect("insert wi-1 in sess a");
        let b_out = db
            .upsert_session_work_item(
                &sess_b.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-1".to_string()),
                    title: "Session B item".to_string(),
                    ..Default::default()
                },
            )
            .expect("insert wi-1 in sess b without cross-session conflict");
        assert!(a_out.created && b_out.created);
        assert_eq!(a_out.item.title, "Session A item");
        assert_eq!(b_out.item.title, "Session B item");

        let too_long_err = db
            .upsert_session_work_item(
                &sess_a.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-long".to_string()),
                    title: "Long constraint".to_string(),
                    verbatim_constraint: Some("x".repeat(2_001)),
                    ..Default::default()
                },
            )
            .expect_err("must reject verbatim_constraint exceeding max chars");
        assert!(matches!(
            too_long_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_CONSTRAINT_TOO_LONG
        ));

        for idx in 1..MAX_WORK_ITEMS_PER_SESSION {
            db.upsert_session_work_item(
                &sess_a.id,
                UpsertSessionWorkItemInput {
                    id: Some(format!("wi-cap-{idx}")),
                    title: format!("Item {idx}"),
                    ..Default::default()
                },
            )
            .expect("insert within cap");
        }
        let cap_err = db
            .upsert_session_work_item(
                &sess_a.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-cap-overflow".to_string()),
                    title: "Overflow item".to_string(),
                    ..Default::default()
                },
            )
            .expect_err("must enforce per-session cap");
        assert!(matches!(
            cap_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_LIMIT_EXCEEDED
        ));
    }

    #[test]
    fn legacy_single_pk_work_items_table_migrates_to_composite_pk() {
        let db = open_test_db();
        let (sess_a, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create sess a");
        let (sess_b, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create sess b");

        db.with_conn(|conn| {
            conn.execute_batch(
                "DROP TABLE session_work_items;
                 CREATE TABLE session_work_items (
                     id TEXT PRIMARY KEY,
                     session_id TEXT NOT NULL,
                     project_id TEXT,
                     origin_turn_seq INTEGER NOT NULL,
                     title TEXT NOT NULL,
                     verbatim_constraint TEXT,
                     status TEXT NOT NULL,
                     evidence_ref TEXT,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL,
                     CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
                     CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0))
                 );",
            )?;
            conn.execute(
                "INSERT INTO session_work_items
                 (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
                 VALUES ('wi-1', ?1, NULL, 1, 'Legacy A', 'Keep me', 'open', NULL, '2026-12-04T00:00:00Z', '2026-12-04T00:00:00Z')",
                [&sess_a.id],
            )?;
            super::ensure_work_items_schema(conn)
        })
        .expect("migrate legacy table");

        let b_out = db
            .upsert_session_work_item(
                &sess_b.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-1".to_string()),
                    title: "New B".to_string(),
                    ..Default::default()
                },
            )
            .expect("insert same id in sess b after migration");
        assert!(b_out.created);
        let a_items = db.list_session_work_items(&sess_a.id).expect("list a");
        assert_eq!(a_items.len(), 1);
        assert_eq!(a_items[0].title, "Legacy A");
        assert_eq!(a_items[0].assignee, None);
        assert!(a_items[0].depends_on.is_empty());
        assert_eq!(a_items[0].revision, 1);
    }

    #[test]
    fn legacy_single_pk_work_items_table_preserves_assignee_dependencies_and_revision() {
        let db = open_test_db();
        let (sess_a, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create sess a");
        let (sess_b, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create sess b");

        db.with_conn(|conn| {
            conn.execute_batch(
                "DROP TABLE session_work_items;
                 CREATE TABLE session_work_items (
                     id TEXT PRIMARY KEY,
                     session_id TEXT NOT NULL,
                     project_id TEXT,
                     origin_turn_seq INTEGER NOT NULL,
                     title TEXT NOT NULL,
                     assignee TEXT,
                     depends_on_json TEXT NOT NULL DEFAULT '[]',
                     verbatim_constraint TEXT,
                     status TEXT NOT NULL,
                     evidence_ref TEXT,
                     revision INTEGER NOT NULL DEFAULT 1,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL,
                     CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
                     CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0))
                 );",
            )?;
            conn.execute(
                "INSERT INTO session_work_items
                 (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, revision, created_at, updated_at)
                 VALUES ('wi-1', ?1, NULL, 1, 'Legacy A', 'agent-7', '[\"wi-0\",\"wi-9\"]', 'Keep me', 'in_progress', NULL, 5, '2026-12-04T00:00:00Z', '2026-12-04T00:00:00Z')",
                [&sess_a.id],
            )?;
            super::ensure_work_items_schema(conn)?;
            super::ensure_work_items_schema(conn)
        })
        .expect("migrate legacy table with populated columns");

        let a_items = db.list_session_work_items(&sess_a.id).expect("list a");
        assert_eq!(a_items.len(), 1);
        assert_eq!(a_items[0].assignee.as_deref(), Some("agent-7"));
        assert_eq!(
            a_items[0].depends_on,
            vec!["wi-0".to_string(), "wi-9".to_string()]
        );
        assert_eq!(a_items[0].revision, 5);
        assert_eq!(a_items[0].status, "in_progress");

        let b_out = db
            .upsert_session_work_item(
                &sess_b.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-1".to_string()),
                    title: "New B".to_string(),
                    ..Default::default()
                },
            )
            .expect("insert same id in sess b after migration");
        assert!(b_out.created);
    }

    #[test]
    fn archived_session_and_archived_project_reject_writes_while_preserving_reads() {
        use super::ERR_SESSION_ARCHIVED;

        let db = open_test_db();
        let (sess_direct, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create direct session");
        db.upsert_session_work_item(
            &sess_direct.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-arch-1".to_string()),
                title: "Before archive".to_string(),
                ..Default::default()
            },
        )
        .expect("insert before archive");
        db.set_session_archived(&sess_direct.id, true)
            .expect("archive session");

        let archived_items = db
            .list_session_work_items(&sess_direct.id)
            .expect("reads on archived session must remain allowed");
        assert_eq!(archived_items.len(), 1);

        let upsert_err = db
            .upsert_session_work_item(
                &sess_direct.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-arch-2".to_string()),
                    title: "Blocked insert".to_string(),
                    ..Default::default()
                },
            )
            .expect_err("upsert on archived session must fail");
        assert!(matches!(
            upsert_err,
            DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
        ));

        let trans_err = db
            .transition_session_work_item(
                &sess_direct.id,
                "wi-arch-1",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    ..Default::default()
                },
            )
            .expect_err("transition on archived session must fail");
        assert!(matches!(
            trans_err,
            DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
        ));

        let (project, _) = db
            .create_project(&json!({
                "name": "Archived Project",
                "path": "/tmp/af-archived-proj-work-items"
            }))
            .expect("create project");
        let (sess_proj, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "worker",
                    "cwd": "/tmp/af-archived-proj-work-items",
                    "projectId": project.id
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create project session");
        db.upsert_session_work_item(
            &sess_proj.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-proj-1".to_string()),
                title: "Before project archive".to_string(),
                ..Default::default()
            },
        )
        .expect("insert before project archive");
        db.archive_project(&project.id).expect("archive project");

        let proj_read = db
            .list_session_work_items(&sess_proj.id)
            .expect("reads on archived project session must remain allowed");
        assert_eq!(proj_read.len(), 1);

        let proj_upsert_err = db
            .upsert_session_work_item(
                &sess_proj.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-proj-2".to_string()),
                    title: "Blocked project insert".to_string(),
                    ..Default::default()
                },
            )
            .expect_err("upsert on archived project session must fail");
        assert!(matches!(
            proj_upsert_err,
            DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
        ));

        let proj_trans_err = db
            .transition_session_work_item(
                &sess_proj.id,
                "wi-proj-1",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_BLOCKED.to_string()),
                    ..Default::default()
                },
            )
            .expect_err("transition on archived project session must fail");
        assert!(matches!(
            proj_trans_err,
            DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
        ));
    }

    #[test]
    fn open_and_full_lists_prioritize_in_progress_then_blocked_then_open() {
        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let items = vec![
            UpsertSessionWorkItemInput {
                id: Some("wi-open-1".to_string()),
                origin_turn_seq: Some(1),
                title: "Early open item".to_string(),
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                ..Default::default()
            },
            UpsertSessionWorkItemInput {
                id: Some("wi-done-1".to_string()),
                origin_turn_seq: Some(1),
                title: "Completed item".to_string(),
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some("cargo test PASS".to_string()),
                ..Default::default()
            },
            UpsertSessionWorkItemInput {
                id: Some("wi-blocked-2".to_string()),
                origin_turn_seq: Some(2),
                title: "Blocked mid item".to_string(),
                status: Some(WORK_ITEM_STATUS_BLOCKED.to_string()),
                ..Default::default()
            },
            UpsertSessionWorkItemInput {
                id: Some("wi-inprog-5".to_string()),
                origin_turn_seq: Some(5),
                title: "Later in-progress priority".to_string(),
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                ..Default::default()
            },
            UpsertSessionWorkItemInput {
                id: Some("wi-inprog-3".to_string()),
                origin_turn_seq: Some(3),
                title: "Earlier in-progress priority".to_string(),
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                ..Default::default()
            },
        ];
        db.upsert_session_work_items_batch(&session.id, items)
            .expect("seed batch");

        let open_ids: Vec<String> = db
            .list_open_session_work_items(&session.id)
            .expect("list open")
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(
            open_ids,
            vec!["wi-inprog-3", "wi-inprog-5", "wi-blocked-2", "wi-open-1"]
        );

        let all_ids: Vec<String> = db
            .list_session_work_items(&session.id)
            .expect("list all")
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(
            all_ids,
            vec![
                "wi-inprog-3",
                "wi-inprog-5",
                "wi-blocked-2",
                "wi-open-1",
                "wi-done-1"
            ]
        );
    }

    #[test]
    fn batch_upsert_commits_atomically_and_rolls_back_all_on_single_failure() {
        use super::{
            ERR_MCP_USER_ONLY_STATUS, ERR_WORK_ITEM_LIMIT_EXCEEDED, ERR_WORK_ITEMS_BATCH_EMPTY,
            MAX_WORK_ITEMS_PER_SESSION, WorkItemActor,
        };

        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let empty_err = db
            .upsert_session_work_items_batch(&session.id, Vec::new())
            .expect_err("empty batch must fail");
        assert!(matches!(
            empty_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEMS_BATCH_EMPTY
        ));

        let head_before_bad = db.head_seq().expect("head seq");
        let bad_batch = vec![
            UpsertSessionWorkItemInput {
                id: Some("wi-b1".to_string()),
                title: "Valid item 1".to_string(),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
            UpsertSessionWorkItemInput {
                id: Some("wi-b2".to_string()),
                title: "Valid item 2".to_string(),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
            UpsertSessionWorkItemInput {
                id: Some("wi-b3".to_string()),
                title: "Forbidden dropped status".to_string(),
                status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        ];
        let bad_err = db
            .upsert_session_work_items_batch(&session.id, bad_batch)
            .expect_err("agent dropped_by_user inside batch must fail");
        assert!(matches!(
            bad_err,
            DbError::Forbidden { code, .. } if code == ERR_MCP_USER_ONLY_STATUS
        ));
        assert!(
            db.list_session_work_items(&session.id)
                .expect("list after rollback")
                .is_empty()
        );
        assert_eq!(db.head_seq().expect("head seq unchanged"), head_before_bad);

        let five_items: Vec<UpsertSessionWorkItemInput> = (1..=5)
            .map(|idx| UpsertSessionWorkItemInput {
                id: Some(format!("wi-atomic-{idx}")),
                origin_turn_seq: Some(idx),
                title: format!("Atomic batch task {idx}"),
                verbatim_constraint: Some(format!("Constraint {idx}")),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            })
            .collect();
        let outcomes = db
            .upsert_session_work_items_batch(&session.id, five_items)
            .expect("5-item atomic batch succeeds");
        assert_eq!(outcomes.len(), 5);
        assert!(outcomes.iter().all(|o| o.created));
        assert_eq!(
            db.list_session_work_items(&session.id)
                .expect("list 5")
                .len(),
            5
        );

        let over_cap: Vec<UpsertSessionWorkItemInput> = (1..=MAX_WORK_ITEMS_PER_SESSION)
            .map(|idx| UpsertSessionWorkItemInput {
                id: Some(format!("wi-cap-{idx}")),
                title: format!("Cap task {idx}"),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            })
            .collect();
        let cap_err = db
            .upsert_session_work_items_batch(&session.id, over_cap)
            .expect_err("crossing 200 cap mid-batch must roll back entire batch");
        assert!(matches!(
            cap_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_LIMIT_EXCEEDED
        ));
        assert_eq!(
            db.list_session_work_items(&session.id)
                .expect("still exactly 5 after cap rollback")
                .len(),
            5
        );
    }

    #[test]
    fn mcp_token_revoke_invalidates_verification() {
        let db = open_test_db();
        db.issue_mcp_token("ephemeral-tok-123", "session", "sess-1", None)
            .expect("issue token");
        assert_eq!(
            db.verify_mcp_token("ephemeral-tok-123").expect("verify"),
            Some(("session".to_string(), "sess-1".to_string()))
        );
        assert!(db.revoke_mcp_token("ephemeral-tok-123").expect("revoke"));
        assert!(
            !db.revoke_mcp_token("ephemeral-tok-123")
                .expect("revoke idempotent")
        );
        assert_eq!(
            db.verify_mcp_token("ephemeral-tok-123")
                .expect("verify revoked"),
            None
        );
    }

    #[test]
    fn revoke_all_session_work_items_tokens_deletes_only_session_work_items_role() {
        let db = open_test_db();
        db.issue_mcp_token("wi-tok-1", "session_work_items", "sess-1", None)
            .expect("issue wi 1");
        db.issue_mcp_token("wi-tok-2", "session_work_items", "sess-2", None)
            .expect("issue wi 2");
        db.issue_mcp_token("other-tok-1", "session", "sess-1", None)
            .expect("issue other");
        let deleted = db
            .revoke_all_session_work_items_tokens()
            .expect("revoke all session_work_items");
        assert_eq!(deleted, 2);
        assert_eq!(db.verify_mcp_token("wi-tok-1").expect("verify wi 1"), None);
        assert_eq!(db.verify_mcp_token("wi-tok-2").expect("verify wi 2"), None);
        assert_eq!(
            db.verify_mcp_token("other-tok-1").expect("verify other"),
            Some(("session".to_string(), "sess-1".to_string()))
        );
        assert_eq!(
            db.revoke_all_session_work_items_tokens()
                .expect("revoke idempotent"),
            0
        );
    }

    #[test]
    fn verify_mcp_token_enforces_session_project_match() {
        let db = open_test_db();
        let (proj_a, _) = db
            .create_project(&json!({ "name": "MCP Proj A", "path": "/tmp/mcp-proj-a" }))
            .expect("proj a");
        let (proj_b, _) = db
            .create_project(&json!({ "name": "MCP Proj B", "path": "/tmp/mcp-proj-b" }))
            .expect("proj b");
        let pid_a = proj_a.id;
        let pid_b = proj_b.id;
        let (sess, _) = db
            .create_session(
                &json!({
                    "projectId": pid_a,
                    "cwd": "/tmp/mcp-proj-a",
                    "provider": "claude",
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let sid = sess.id;
        db.issue_mcp_token("tok-match", "session_work_items", &sid, Some(&pid_a))
            .expect("issue matching token");
        db.issue_mcp_token("tok-mismatch", "session_work_items", &sid, Some(&pid_b))
            .expect("issue mismatched token");
        assert_eq!(
            db.verify_mcp_token("tok-match").expect("verify match"),
            Some(("session_work_items".to_string(), sid))
        );
        assert_eq!(
            db.verify_mcp_token("tok-mismatch")
                .expect("verify mismatch"),
            None
        );
    }

    #[test]
    fn session_snapshot_reports_project_archived_for_archived_project_sessions() {
        let db = open_test_db();
        let (proj, _) = db
            .create_project(&json!({
                "name": "Archived Snapshot Project",
                "path": "/tmp/archived-snapshot-project"
            }))
            .expect("create project");
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "projectId": proj.id,
                    "cwd": "/tmp/archived-snapshot-project"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let before = db
            .session_snapshot(&session.id, None)
            .expect("snapshot before archive");
        assert!(!before.project_archived);
        let page = || {
            Some(crate::read::SnapshotQuery {
                turns: 5,
                before: None,
                item: None,
                count_earlier: true,
            })
        };
        let before_limited = db
            .session_snapshot(&session.id, page())
            .expect("limited snapshot before archive");
        assert!(!before_limited.project_archived);

        db.archive_project(&proj.id).expect("archive project");

        let after = db
            .session_snapshot(&session.id, None)
            .expect("snapshot after archive");
        assert!(after.project_archived);
        assert!(after.session.archived_at.is_none());
        let after_limited = db
            .session_snapshot(&session.id, page())
            .expect("limited snapshot after archive");
        assert!(after_limited.project_archived);

        let serialized = serde_json::to_value(&after).expect("serialize snapshot");
        assert_eq!(serialized["projectArchived"], json!(true));
    }

    #[test]
    fn assignee_dependencies_revision_history_and_cycle_guards() {
        use super::{
            ERR_WORK_ITEM_DEPENDENCY_CYCLE, ERR_WORK_ITEM_DEPENDENCY_NOT_FOUND,
            ERR_WORK_ITEM_DUPLICATE_BATCH_ID, ERR_WORK_ITEM_SELF_DEPENDENCY,
            ERR_WORK_ITEM_UNMET_DEPENDENCIES, WorkItemActor,
        };

        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let (other_session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create other session");

        db.upsert_session_work_item(
            &other_session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-other-sess".to_string()),
                title: "Other session task".to_string(),
                ..Default::default()
            },
        )
        .expect("create other session item");

        let dup_batch_err = db
            .upsert_session_work_items_batch(
                &session.id,
                vec![
                    UpsertSessionWorkItemInput {
                        id: Some("wi-dup".to_string()),
                        title: "First dup".to_string(),
                        ..Default::default()
                    },
                    UpsertSessionWorkItemInput {
                        id: Some("wi-dup".to_string()),
                        title: "Second dup".to_string(),
                        ..Default::default()
                    },
                ],
            )
            .expect_err("duplicate id in batch must fail");
        assert!(matches!(
            dup_batch_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_DUPLICATE_BATCH_ID
        ));

        let forward_batch = db
            .upsert_session_work_items_batch(
                &session.id,
                vec![
                    UpsertSessionWorkItemInput {
                        id: Some("wi-step-2".to_string()),
                        origin_turn_seq: Some(2),
                        title: "Wire REST API".to_string(),
                        assignee: Some(Some("worker-rust".to_string())),
                        depends_on: Some(vec!["wi-step-1".to_string(), "wi-step-1".to_string()]),
                        ..Default::default()
                    },
                    UpsertSessionWorkItemInput {
                        id: Some("wi-step-1".to_string()),
                        origin_turn_seq: Some(1),
                        title: "Design schema".to_string(),
                        assignee: Some(Some("worker-db".to_string())),
                        ..Default::default()
                    },
                ],
            )
            .expect("batch with forward dependency succeeds");
        assert_eq!(forward_batch.len(), 2);
        assert_eq!(
            forward_batch[0].item.assignee.as_deref(),
            Some("worker-rust")
        );
        assert_eq!(forward_batch[0].item.depends_on, vec!["wi-step-1"]);
        assert_eq!(forward_batch[0].item.revision, 1);

        let head_before_errors = db.head_seq().expect("head seq");
        let self_dep_err = db
            .transition_session_work_item(
                &session.id,
                "wi-step-1",
                TransitionSessionWorkItemInput {
                    depends_on: Some(vec!["wi-step-1".to_string()]),
                    ..Default::default()
                },
            )
            .expect_err("self dependency must fail");
        assert!(matches!(
            self_dep_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_SELF_DEPENDENCY
        ));

        let cross_dep_err = db
            .transition_session_work_item(
                &session.id,
                "wi-step-1",
                TransitionSessionWorkItemInput {
                    depends_on: Some(vec!["wi-other-sess".to_string()]),
                    ..Default::default()
                },
            )
            .expect_err("cross-session dependency must fail");
        assert!(matches!(
            cross_dep_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_DEPENDENCY_NOT_FOUND
        ));

        let cycle_err = db
            .transition_session_work_item(
                &session.id,
                "wi-step-1",
                TransitionSessionWorkItemInput {
                    depends_on: Some(vec!["wi-step-2".to_string()]),
                    ..Default::default()
                },
            )
            .expect_err("circular dependency must fail");
        assert!(matches!(
            cycle_err,
            DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_DEPENDENCY_CYCLE
        ));

        let unmet_err = db
            .transition_session_work_item(
                &session.id,
                "wi-step-2",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("cargo test PASS".to_string())),
                    ..Default::default()
                },
            )
            .expect_err("completing item with open dependency must fail");
        assert!(matches!(
            unmet_err,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_UNMET_DEPENDENCIES
        ));
        assert_eq!(
            db.head_seq().expect("head unchanged after errors"),
            head_before_errors
        );

        let (step1_done, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-step-1",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("cargo test af-desk-db PASS".to_string())),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("complete prerequisite");
        assert_eq!(step1_done.revision, 2);

        let (step2_done, _) = db
            .transition_session_work_item(
                &session.id,
                "wi-step-2",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("cargo test af-desk-server PASS".to_string())),
                    assignee: Some(Some("worker-qa".to_string())),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("complete dependent after prerequisite is terminal");
        assert_eq!(step2_done.revision, 2);
        assert_eq!(step2_done.assignee.as_deref(), Some("worker-qa"));

        let hist_step2 = db
            .list_session_work_item_history(&session.id, Some("wi-step-2"))
            .expect("list step2 history");
        assert_eq!(hist_step2.len(), 2);
        assert_eq!(hist_step2[0].action, "created");
        assert_eq!(hist_step2[0].revision, 1);
        assert_eq!(hist_step2[0].from_status, None);
        assert_eq!(hist_step2[0].to_status, WORK_ITEM_STATUS_OPEN);
        assert_eq!(hist_step2[0].assignee.as_deref(), Some("worker-rust"));
        assert_eq!(hist_step2[0].depends_on, vec!["wi-step-1"]);
        assert_eq!(hist_step2[1].action, "transitioned");
        assert_eq!(hist_step2[1].revision, 2);
        assert_eq!(
            hist_step2[1].from_status.as_deref(),
            Some(WORK_ITEM_STATUS_OPEN)
        );
        assert_eq!(hist_step2[1].to_status, WORK_ITEM_STATUS_VERIFIED_DONE);
        assert_eq!(hist_step2[1].assignee.as_deref(), Some("worker-qa"));
        assert_eq!(
            hist_step2[1].evidence_ref.as_deref(),
            Some("cargo test af-desk-server PASS")
        );

        let all_hist = db
            .list_session_work_item_history(&session.id, None)
            .expect("list all history");
        assert_eq!(all_hist.len(), 4);
    }

    #[test]
    fn stale_revision_idempotency_terminal_revival_and_provider_checklist_guards() {
        use super::{
            ERR_PROVIDER_CHECKLIST_NOT_EVIDENCE, ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT,
            ERR_WORK_ITEM_REVISION_CONFLICT, ERR_WORK_ITEM_TERMINAL_REVIVAL_BLOCKED, WorkItemActor,
        };

        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let bad_create_rev = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-rev-guard".to_string()),
                    title: "Expect existing rev".to_string(),
                    expected_revision: Some(1),
                    ..Default::default()
                },
            )
            .expect_err("expected_revision=1 on non-existent item must fail");
        assert!(matches!(
            bad_create_rev,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
        ));

        let created = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    title: "Idempotent generated id".to_string(),
                    assignee: Some(Some("alice".to_string())),
                    expected_revision: Some(0),
                    idempotency_key: Some("idem-create-1".to_string()),
                    ..Default::default()
                },
            )
            .expect("create with idempotency key");
        assert!(created.created);
        assert!(!created.deduplicated);
        let seq_after_create = db.head_seq().expect("head seq");

        let replayed = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    title: "Idempotent generated id".to_string(),
                    assignee: Some(Some("alice".to_string())),
                    expected_revision: Some(0),
                    idempotency_key: Some("idem-create-1".to_string()),
                    ..Default::default()
                },
            )
            .expect("retry create with same idempotency key");
        assert!(replayed.deduplicated);
        assert_eq!(replayed.item.id, created.item.id);
        assert_eq!(
            db.list_session_work_items(&session.id).expect("list").len(),
            1
        );
        assert_eq!(db.head_seq().expect("seq unchanged"), seq_after_create);
        assert_eq!(
            db.list_session_work_item_history(&session.id, Some(&created.item.id))
                .expect("hist")
                .len(),
            1
        );

        let reuse_conflict = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    title: "Different title same key".to_string(),
                    expected_revision: Some(0),
                    idempotency_key: Some("idem-create-1".to_string()),
                    ..Default::default()
                },
            )
            .expect_err("reusing idempotency key for different payload must fail");
        assert!(matches!(
            reuse_conflict,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT
        ));

        let create_only_conflict = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some(created.item.id.clone()),
                    title: "Overwrite with rev 0".to_string(),
                    expected_revision: Some(0),
                    ..Default::default()
                },
            )
            .expect_err("expected_revision=0 on existing item must fail");
        assert!(matches!(
            create_only_conflict,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
        ));

        let in_prog = db
            .transition_session_work_item_with_outcome(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    expected_revision: Some(1),
                    idempotency_key: Some("idem-trans-1".to_string()),
                    ..Default::default()
                },
            )
            .expect("transition rev 1 -> 2");
        assert!(!in_prog.deduplicated);
        assert_eq!(in_prog.item.revision, 2);
        let seq_after_in_prog = db.head_seq().expect("seq after in_prog");

        let replayed_trans = db
            .transition_session_work_item_with_outcome(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    expected_revision: Some(1),
                    idempotency_key: Some("idem-trans-1".to_string()),
                    ..Default::default()
                },
            )
            .expect("idempotent retry of rev 1 transition must succeed");
        assert!(replayed_trans.deduplicated);
        assert_eq!(replayed_trans.item.revision, 2);
        assert_eq!(db.head_seq().expect("seq unchanged"), seq_after_in_prog);

        let stale_edit = db
            .transition_session_work_item_with_outcome(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    title: Some("Stale device edit".to_string()),
                    expected_revision: Some(1),
                    ..Default::default()
                },
            )
            .expect_err("stale expectedRevision must fail");
        assert!(matches!(
            stale_edit,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
        ));

        for bad_ev in [
            "provider_checklist:all_done",
            "todo_list:completed",
            "TodoWrite:done",
            "provider_todo",
            "checklist_only",
        ] {
            let err = db
                .transition_session_work_item_with_outcome(
                    &session.id,
                    &created.item.id,
                    TransitionSessionWorkItemInput {
                        status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                        evidence_ref: Some(Some(bad_ev.to_string())),
                        expected_revision: Some(2),
                        actor: WorkItemActor::UserHost,
                        ..Default::default()
                    },
                )
                .expect_err("provider checklist evidence must be rejected");
            assert!(
                matches!(err, DbError::InvalidInput { code, .. } if code == ERR_PROVIDER_CHECKLIST_NOT_EVIDENCE),
                "unexpected error for {bad_ev}: {err:?}"
            );
        }
        assert_eq!(db.head_seq().expect("zero side effects"), seq_after_in_prog);

        let done = db
            .transition_session_work_item_with_outcome(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("cargo test PASS".to_string())),
                    expected_revision: Some(2),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("verify with real evidence");
        assert_eq!(done.item.revision, 3);
        let seq_after_done = db.head_seq().expect("seq after done");

        let revive_via_upsert = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some(created.item.id.clone()),
                    title: "Resumed overwrite".to_string(),
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect_err("upsert must not revive terminal item");
        assert!(matches!(
            revive_via_upsert,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_TERMINAL_REVIVAL_BLOCKED
        ));

        let revive_disallow = db
            .transition_session_work_item_with_outcome(
                &session.id,
                &created.item.id,
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    expected_revision: Some(3),
                    allow_reopen: Some(false),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect_err("allow_reopen=false must block terminal revival");
        assert!(matches!(
            revive_disallow,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_TERMINAL_REVIVAL_BLOCKED
        ));

        let stored = db
            .get_session_work_item(&session.id, &created.item.id)
            .expect("get item");
        assert_eq!(stored.status, WORK_ITEM_STATUS_VERIFIED_DONE);
        assert_eq!(stored.evidence_ref.as_deref(), Some("cargo test PASS"));
        assert_eq!(stored.revision, 3);
        assert_eq!(db.head_seq().expect("zero side effects"), seq_after_done);
    }

    #[test]
    fn incremental_schema_upgrade_adds_assignee_depends_and_revision_columns() {
        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        db.with_conn(|conn| {
            conn.execute_batch(
                "DROP TABLE session_work_items;
                 CREATE TABLE session_work_items (
                     id TEXT NOT NULL,
                     session_id TEXT NOT NULL,
                     project_id TEXT,
                     origin_turn_seq INTEGER NOT NULL,
                     title TEXT NOT NULL,
                     verbatim_constraint TEXT,
                     status TEXT NOT NULL,
                     evidence_ref TEXT,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL,
                     PRIMARY KEY (session_id, id),
                     CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
                     CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0))
                 );",
            )?;
            conn.execute(
                "INSERT INTO session_work_items
                 (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
                 VALUES ('wi-old', ?1, NULL, 1, 'Pre-C52 item', 'Preserve', 'open', NULL, '2026-12-04T00:00:00Z', '2026-12-04T00:00:00Z')",
                [&session.id],
            )?;
            super::ensure_work_items_schema(conn)
        })
        .expect("upgrade 10-column composite pk table");

        let item = db
            .get_session_work_item(&session.id, "wi-old")
            .expect("read upgraded item");
        assert_eq!(item.title, "Pre-C52 item");
        assert_eq!(item.assignee, None);
        assert!(item.depends_on.is_empty());
        assert_eq!(item.revision, 1);

        let rev_zero_err = db.with_conn(|conn| {
            conn.execute(
                "UPDATE session_work_items SET revision = 0 WHERE session_id = ?1 AND id = 'wi-old'",
                [&session.id],
            )
            .map_err(DbError::from)
        });
        assert!(
            rev_zero_err.is_err(),
            "upgraded revision column must enforce CHECK (revision >= 1)"
        );
    }

    #[test]
    fn idempotency_fingerprint_distinguishes_omitted_from_explicit_null_and_sentinel_literals() {
        use super::ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT;

        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        db.upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-fp".to_string()),
                title: "Fingerprint check".to_string(),
                assignee: Some(Some("alice".to_string())),
                verbatim_constraint: Some("Keep strict".to_string()),
                ..Default::default()
            },
        )
        .expect("seed item");

        db.transition_session_work_item_with_outcome(
            &session.id,
            "wi-fp",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                assignee: None,
                idempotency_key: Some("fp-trans-assignee".to_string()),
                ..Default::default()
            },
        )
        .expect("transition omitting assignee");

        let clear_assignee_conflict = db
            .transition_session_work_item_with_outcome(
                &session.id,
                "wi-fp",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    assignee: Some(None),
                    idempotency_key: Some("fp-trans-assignee".to_string()),
                    ..Default::default()
                },
            )
            .expect_err("explicit null assignee must not collide with omitted assignee");
        assert!(matches!(
            clear_assignee_conflict,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT
        ));
        assert_eq!(
            db.get_session_work_item(&session.id, "wi-fp")
                .expect("read item")
                .assignee
                .as_deref(),
            Some("alice")
        );

        db.transition_session_work_item_with_outcome(
            &session.id,
            "wi-fp",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_BLOCKED.to_string()),
                verbatim_constraint: None,
                evidence_ref: None,
                idempotency_key: Some("fp-trans-nullable".to_string()),
                ..Default::default()
            },
        )
        .expect("transition omitting constraint and evidence");

        let clear_constraint_conflict = db
            .transition_session_work_item_with_outcome(
                &session.id,
                "wi-fp",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_BLOCKED.to_string()),
                    verbatim_constraint: Some(None),
                    evidence_ref: None,
                    idempotency_key: Some("fp-trans-nullable".to_string()),
                    ..Default::default()
                },
            )
            .expect_err("explicit null verbatimConstraint must conflict with omitted");
        assert!(matches!(
            clear_constraint_conflict,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT
        ));

        let clear_evidence_conflict = db
            .transition_session_work_item_with_outcome(
                &session.id,
                "wi-fp",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_BLOCKED.to_string()),
                    verbatim_constraint: None,
                    evidence_ref: Some(None),
                    idempotency_key: Some("fp-trans-nullable".to_string()),
                    ..Default::default()
                },
            )
            .expect_err("explicit null evidenceRef must conflict with omitted");
        assert!(matches!(
            clear_evidence_conflict,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT
        ));

        db.upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-fp".to_string()),
                title: "Fingerprint check".to_string(),
                assignee: None,
                verbatim_constraint: None,
                idempotency_key: Some("fp-upsert-presence".to_string()),
                ..Default::default()
            },
        )
        .expect("upsert omitting assignee and constraint");

        let upsert_null_assignee_conflict = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-fp".to_string()),
                    title: "Fingerprint check".to_string(),
                    assignee: Some(None),
                    verbatim_constraint: None,
                    idempotency_key: Some("fp-upsert-presence".to_string()),
                    ..Default::default()
                },
            )
            .expect_err("upsert explicit null assignee must conflict with omitted");
        assert!(matches!(
            upsert_null_assignee_conflict,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT
        ));

        let upsert_sentinel_conflict = db
            .upsert_session_work_item(
                &session.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-fp".to_string()),
                    title: "Fingerprint check".to_string(),
                    assignee: None,
                    verbatim_constraint: Some("__omitted__".to_string()),
                    idempotency_key: Some("fp-upsert-presence".to_string()),
                    ..Default::default()
                },
            )
            .expect_err("literal __omitted__ constraint must conflict with omitted field");
        assert!(matches!(
            upsert_sentinel_conflict,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT
        ));
    }

    #[test]
    fn mutation_receipt_store_enforces_per_session_cap_and_preserves_newest() {
        use super::MAX_WORK_ITEM_MUTATION_RECEIPTS_PER_SESSION;

        let db = open_test_db();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let (other_session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create other session");

        db.upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-cap-receipt".to_string()),
                title: "Receipt cap item".to_string(),
                ..Default::default()
            },
        )
        .expect("seed item");
        db.upsert_session_work_item(
            &other_session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-other-receipt".to_string()),
                title: "Other session item".to_string(),
                idempotency_key: Some("other-keep-1".to_string()),
                ..Default::default()
            },
        )
        .expect("seed other session receipt");

        let total_keys = MAX_WORK_ITEM_MUTATION_RECEIPTS_PER_SESSION + 5;
        for idx in 0..total_keys {
            db.transition_session_work_item_with_outcome(
                &session.id,
                "wi-cap-receipt",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    idempotency_key: Some(format!("cap-key-{idx:04}")),
                    ..Default::default()
                },
            )
            .expect("store receipt");
        }

        let stored_count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM session_work_item_mutations WHERE session_id = ?1",
                    [&session.id],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("count receipts");
        assert_eq!(
            stored_count,
            MAX_WORK_ITEM_MUTATION_RECEIPTS_PER_SESSION as i64
        );

        let oldest_exists: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM session_work_item_mutations WHERE session_id = ?1 AND idempotency_key = 'cap-key-0000'",
                    [&session.id],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("check oldest pruned");
        assert_eq!(oldest_exists, 0);

        let newest_key = format!("cap-key-{:04}", total_keys - 1);
        let newest_replay = db
            .transition_session_work_item_with_outcome(
                &session.id,
                "wi-cap-receipt",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    idempotency_key: Some(newest_key),
                    ..Default::default()
                },
            )
            .expect("newest receipt must still deduplicate");
        assert!(newest_replay.deduplicated);

        let other_count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM session_work_item_mutations WHERE session_id = ?1",
                    [&other_session.id],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("other session receipts untouched");
        assert_eq!(other_count, 1);
    }
}
