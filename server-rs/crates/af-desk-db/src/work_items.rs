use af_redact::redact_sensitive_text_untruncated;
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

const ALLOWED_STATUSES: [&str; 5] = [
    WORK_ITEM_STATUS_OPEN,
    WORK_ITEM_STATUS_IN_PROGRESS,
    WORK_ITEM_STATUS_BLOCKED,
    WORK_ITEM_STATUS_VERIFIED_DONE,
    WORK_ITEM_STATUS_DROPPED_BY_USER,
];
const MAX_TITLE_CHARS: usize = 400;
const MAX_VERBATIM_CONSTRAINT_CHARS: usize = 2_000;
const MAX_EVIDENCE_REF_CHARS: usize = 1_000;
const MAX_WORK_ITEM_ID_CHARS: usize = 128;

/// Caller authority governing work-item policy enforcement between human REST/UI calls and agent MCP calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkItemActor {
    #[default]
    UserHost,
    AgentMcp,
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
    pub verbatim_constraint: Option<String>,
    pub status: String,
    pub evidence_ref: Option<String>,
    pub created_at: String,
    pub updated_at: String,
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
    pub verbatim_constraint: Option<String>,
    pub status: Option<String>,
    pub evidence_ref: Option<String>,
    pub actor: WorkItemActor,
}

/// Input payload for transitioning a session work item's status and recording completion evidence.
#[derive(Debug, Clone, Default)]
pub struct TransitionSessionWorkItemInput {
    pub status: Option<String>,
    pub evidence_ref: Option<Option<String>>,
    pub title: Option<String>,
    pub verbatim_constraint: Option<Option<String>>,
    pub actor: WorkItemActor,
}

/// Result of upserting a session work item, distinguishing creation from update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertSessionWorkItemOutcome {
    pub item: SessionWorkItemRecord,
    pub created: bool,
    pub seq: i64,
}

fn table_has_legacy_single_id_pk(conn: &Connection) -> Result<bool, DbError> {
    let mut stmt = conn.prepare("PRAGMA table_info(session_work_items)")?;
    let cols: Vec<(String, i64)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, i64>(5)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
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
    if table_has_legacy_single_id_pk(conn)? {
        with_write_tx(conn, |tx| {
            tx.execute_batch(
                "CREATE TABLE session_work_items_v2 (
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
                );
                INSERT INTO session_work_items_v2
                    (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
                SELECT id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at
                FROM session_work_items;
                DROP TABLE session_work_items;
                ALTER TABLE session_work_items_v2 RENAME TO session_work_items;",
            )?;
            Ok(())
        })?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_session_work_items_session_order
            ON session_work_items (session_id, origin_turn_seq ASC, created_at ASC, id ASC);
        CREATE INDEX IF NOT EXISTS idx_session_work_items_session_status
            ON session_work_items (session_id, status);",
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
    if candidate
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return Err(DbError::InvalidInput {
            code: ERR_EVIDENCE_REQUIRED_FOR_COMPLETION,
            message: "Transitioning a work item to verified_done requires a fresh, non-empty evidenceRef (command, test, commit, file reference, or user_confirmed)."
                .to_string(),
        });
    }
    Ok(candidate)
}

fn row_to_work_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionWorkItemRecord> {
    Ok(SessionWorkItemRecord {
        id: row.get(0)?,
        session_id: row.get(1)?,
        project_id: row.get(2)?,
        origin_turn_seq: row.get(3)?,
        title: row.get(4)?,
        verbatim_constraint: row.get(5)?,
        status: row.get(6)?,
        evidence_ref: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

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
        "SELECT id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at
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
    conn.query_row(
        "SELECT id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at
         FROM session_work_items
         WHERE session_id = ?1 AND id = ?2
         LIMIT 1",
        params![session_id, item_id],
        row_to_work_item,
    )
    .optional()
    .map_err(DbError::from)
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
    requested_constraint: Option<String>,
    has_constraint_field: bool,
    requested_evidence: Option<String>,
    has_evidence_field: bool,
    origin_turn_seq: Option<i64>,
    project_id: Option<String>,
    actor: WorkItemActor,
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
    Ok(ValidatedUpsertInput {
        title,
        requested_id,
        requested_status,
        requested_constraint,
        has_constraint_field: input.verbatim_constraint.is_some(),
        requested_evidence,
        has_evidence_field: input.evidence_ref.is_some(),
        origin_turn_seq: input.origin_turn_seq,
        project_id: input.project_id,
        actor: input.actor,
    })
}

fn upsert_session_work_item_on_tx(
    tx: &Connection,
    session: &crate::models::SessionRecord,
    validated: ValidatedUpsertInput,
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

        tx.execute(
            "UPDATE session_work_items
             SET project_id = ?2,
                 origin_turn_seq = ?3,
                 title = ?4,
                 verbatim_constraint = ?5,
                 status = ?6,
                 evidence_ref = ?7,
                 updated_at = ?8
             WHERE session_id = ?9 AND id = ?1",
            params![
                item_id,
                next_project_id,
                next_origin_seq,
                validated.title,
                next_constraint,
                next_status,
                next_evidence,
                now,
                session_id,
            ],
        )?;
        let updated = get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?
            .ok_or_else(|| DbError::NotFound {
                code: "work_item_not_found",
                message: format!("Work item '{item_id}' not found"),
            })?;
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

    tx.execute(
        "INSERT INTO session_work_items
         (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            session_id,
            project_id,
            origin_turn_seq,
            validated.title,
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

    /// Lists only unfinished (`in_progress`, `blocked`, `open`) work items for a session in priority order.
    pub fn list_open_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionWorkItemRecord>, DbError> {
        let sql = format!(
            "SELECT id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at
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

    /// Creates or updates a session work item while enforcing completion evidence, per-session limits, and caller boundaries.
    pub fn upsert_session_work_item(
        &self,
        session_id: &str,
        input: UpsertSessionWorkItemInput,
    ) -> Result<UpsertSessionWorkItemOutcome, DbError> {
        let validated = validate_upsert_input(input)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                ensure_session_writable_for_work_items(tx, &session)?;
                upsert_session_work_item_on_tx(tx, &session, validated)
            })
        })
    }

    /// Atomically creates or updates a batch of session work items in a single SQLite transaction.
    pub fn upsert_session_work_items_batch(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
    ) -> Result<Vec<UpsertSessionWorkItemOutcome>, DbError> {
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
        let validated_items: Vec<ValidatedUpsertInput> = inputs
            .into_iter()
            .map(validate_upsert_input)
            .collect::<Result<Vec<_>, _>>()?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                ensure_session_writable_for_work_items(tx, &session)?;
                let mut outcomes = Vec::with_capacity(validated_items.len());
                for item in validated_items {
                    outcomes.push(upsert_session_work_item_on_tx(tx, &session, item)?);
                }
                Ok(outcomes)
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
        let requested_status = match input.status.as_deref() {
            Some(s) => Some(validate_status(s)?),
            None => None,
        };
        let requested_title = match input.title.as_deref() {
            Some(t) => Some(normalize_required_title(t)?),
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
        let provided_constraint = match &input.verbatim_constraint {
            Some(explicit) => Some(normalize_optional_text(
                explicit.as_deref(),
                MAX_VERBATIM_CONSTRAINT_CHARS,
                ERR_WORK_ITEM_CONSTRAINT_TOO_LONG,
                "verbatimConstraint",
            )?),
            None => None,
        };

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                ensure_session_writable_for_work_items(tx, &session)?;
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
                let raw_provided_evidence = provided_evidence
                    .as_ref()
                    .and_then(|opt| opt.as_deref());
                enforce_actor_status_and_evidence_policy(
                    input.actor,
                    next_status,
                    raw_provided_evidence,
                )?;
                let next_evidence =
                    resolve_next_evidence(Some(&existing), next_status, provided_evidence.clone())?;

                let next_title = requested_title.unwrap_or(existing.title);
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
                    None => existing.verbatim_constraint,
                };
                let now = now_iso();

                tx.execute(
                    "UPDATE session_work_items
                     SET title = ?2,
                         verbatim_constraint = ?3,
                         status = ?4,
                         evidence_ref = ?5,
                         updated_at = ?6
                     WHERE session_id = ?7 AND id = ?1",
                    params![
                        item_id,
                        next_title,
                        next_constraint,
                        next_status,
                        next_evidence,
                        now,
                        session_id,
                    ],
                )?;
                let updated =
                    get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?.ok_or_else(
                        || DbError::NotFound {
                            code: "work_item_not_found",
                            message: format!("Work item '{item_id}' not found"),
                        },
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
                Ok((updated, seq))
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
            .create_session(&json!({
                "provider": "claude",
                "role": "pm",
                "cwd": "/tmp",
                "title": "Work item test"
            }))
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
            .create_session(&json!({
                "provider": "claude",
                "role": "worker",
                "cwd": "/tmp"
            }))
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
            .create_session(&json!({
                "provider": "claude",
                "role": "worker",
                "cwd": "/tmp"
            }))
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
            .create_session(&json!({
                "provider": "claude",
                "role": "worker",
                "cwd": "/tmp"
            }))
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
            .create_session(&json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }))
            .expect("create sess a");
        let (sess_b, _) = db
            .create_session(&json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }))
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
            .create_session(&json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }))
            .expect("create sess a");
        let (sess_b, _) = db
            .create_session(&json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }))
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
    }

    #[test]
    fn archived_session_and_archived_project_reject_writes_while_preserving_reads() {
        use super::ERR_SESSION_ARCHIVED;

        let db = open_test_db();
        let (sess_direct, _) = db
            .create_session(&json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }))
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
            .create_session(&json!({
                "provider": "claude",
                "role": "worker",
                "cwd": "/tmp/af-archived-proj-work-items",
                "projectId": project.id
            }))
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
            .create_session(&json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }))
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
            .create_session(&json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }))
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
    fn session_snapshot_reports_project_archived_for_archived_project_sessions() {
        let db = open_test_db();
        let (proj, _) = db
            .create_project(&json!({
                "name": "Archived Snapshot Project",
                "path": "/tmp/archived-snapshot-project"
            }))
            .expect("create project");
        let (session, _) = db
            .create_session(&json!({
                "provider": "claude",
                "projectId": proj.id,
                "cwd": "/tmp/archived-snapshot-project"
            }))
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
}
