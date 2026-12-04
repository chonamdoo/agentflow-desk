use af_redact::redact_sensitive_text_untruncated;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::read::get_session_on_conn;
use crate::validation::truncate_utf8_chars;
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
/// Deterministic error code returned when attempting `verified_done` without evidence.
pub const ERR_EVIDENCE_REQUIRED_FOR_COMPLETION: &str = "evidence_required_for_completion";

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
}

/// Input payload for transitioning a session work item's status and recording completion evidence.
#[derive(Debug, Clone, Default)]
pub struct TransitionSessionWorkItemInput {
    pub status: Option<String>,
    pub evidence_ref: Option<Option<String>>,
    pub title: Option<String>,
    pub verbatim_constraint: Option<Option<String>>,
}

/// Result of upserting a session work item, distinguishing creation from update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertSessionWorkItemOutcome {
    pub item: SessionWorkItemRecord,
    pub created: bool,
    pub seq: i64,
}

pub(crate) fn ensure_work_items_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_work_items (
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
        );
        CREATE INDEX IF NOT EXISTS idx_session_work_items_session_order
            ON session_work_items (session_id, origin_turn_seq ASC, created_at ASC, id ASC);
        CREATE INDEX IF NOT EXISTS idx_session_work_items_session_status
            ON session_work_items (session_id, status);",
    )?;
    Ok(())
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
    Ok(truncate_utf8_chars(trimmed, MAX_TITLE_CHARS).to_string())
}

fn normalize_optional_text(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let val = raw.map(str::trim).filter(|s| !s.is_empty())?;
    let redacted = redact_sensitive_text_untruncated(val);
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(truncate_utf8_chars(trimmed, max_chars).to_string())
    }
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
            message: "Work item id must be 1..=128 ASCII alphanumeric, '-', '_', '.', or ':' characters"
                .to_string(),
        });
    }
    Ok(Some(trimmed.to_string()))
}

fn enforce_completion_evidence(status: &str, evidence_ref: Option<&str>) -> Result<(), DbError> {
    if status == WORK_ITEM_STATUS_VERIFIED_DONE
        && evidence_ref.map(str::trim).is_none_or(str::is_empty)
    {
        return Err(DbError::InvalidInput {
            code: ERR_EVIDENCE_REQUIRED_FOR_COMPLETION,
            message: "Transitioning a work item to verified_done requires a non-empty evidenceRef (command, test, commit, file reference, or user_confirmed)."
                .to_string(),
        });
    }
    Ok(())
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

pub(crate) fn list_session_work_items_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<SessionWorkItemRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at
         FROM session_work_items
         WHERE session_id = ?1
         ORDER BY origin_turn_seq ASC, created_at ASC, id ASC",
    )?;
    let rows = stmt
        .query_map([session_id], row_to_work_item)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn get_work_item_by_id_on_conn(
    conn: &Connection,
    item_id: &str,
) -> Result<Option<SessionWorkItemRecord>, DbError> {
    conn.query_row(
        "SELECT id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at
         FROM session_work_items
         WHERE id = ?1
         LIMIT 1",
        [item_id],
        row_to_work_item,
    )
    .optional()
    .map_err(DbError::from)
}

fn default_origin_turn_seq_on_conn(conn: &Connection, session_id: &str) -> Result<i64, DbError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
        [session_id],
        |r| r.get(0),
    )?;
    Ok(count.max(1))
}

impl DeskDb {
    /// Lists all work items for a session in deterministic `(origin_turn_seq, created_at, id)` order.
    pub fn list_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionWorkItemRecord>, DbError> {
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            list_session_work_items_on_conn(conn, session_id)
        })
    }

    /// Lists only unfinished (`open`, `in_progress`, `blocked`) work items for a session in deterministic order.
    pub fn list_open_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionWorkItemRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at
                 FROM session_work_items
                 WHERE session_id = ?1
                   AND status IN ('open', 'in_progress', 'blocked')
                 ORDER BY origin_turn_seq ASC, created_at ASC, id ASC",
            )?;
            let rows = stmt
                .query_map([session_id], row_to_work_item)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Creates or updates a session work item while blocking self-reported `verified_done` without evidence.
    pub fn upsert_session_work_item(
        &self,
        session_id: &str,
        input: UpsertSessionWorkItemInput,
    ) -> Result<UpsertSessionWorkItemOutcome, DbError> {
        let title = normalize_required_title(&input.title)?;
        let requested_id = normalize_optional_id(input.id.as_deref())?;
        let requested_status = match input.status.as_deref() {
            Some(s) => Some(validate_status(s)?),
            None => None,
        };
        let requested_constraint =
            normalize_optional_text(input.verbatim_constraint.as_deref(), MAX_VERBATIM_CONSTRAINT_CHARS);
        let requested_evidence =
            normalize_optional_text(input.evidence_ref.as_deref(), MAX_EVIDENCE_REF_CHARS);
        if let Some(seq) = input.origin_turn_seq
            && seq < 0
        {
            return Err(DbError::InvalidInput {
                code: "invalid_origin_turn_seq",
                message: "originTurnSeq must be a non-negative integer".to_string(),
            });
        }

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                let now = now_iso();

                if let Some(ref item_id) = requested_id
                    && let Some(existing) = get_work_item_by_id_on_conn(tx, item_id)?
                {
                    if existing.session_id != session_id {
                        return Err(DbError::Conflict {
                            code: "work_item_id_conflict",
                            message: format!(
                                "Work item '{item_id}' belongs to a different session"
                            ),
                        });
                    }
                    let next_status = requested_status.unwrap_or(existing.status.as_str());
                    let next_evidence = if input.evidence_ref.is_some() {
                        requested_evidence.clone()
                    } else {
                        existing.evidence_ref.clone()
                    };
                    enforce_completion_evidence(next_status, next_evidence.as_deref())?;
                    let next_constraint = if input.verbatim_constraint.is_some() {
                        requested_constraint.clone()
                    } else {
                        existing.verbatim_constraint.clone()
                    };
                    let next_origin_seq = input.origin_turn_seq.unwrap_or(existing.origin_turn_seq);
                    let next_project_id = input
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
                         WHERE id = ?1 AND session_id = ?9",
                        params![
                            item_id,
                            next_project_id,
                            next_origin_seq,
                            title,
                            next_constraint,
                            next_status,
                            next_evidence,
                            now,
                            session_id,
                        ],
                    )?;
                    let updated = get_work_item_by_id_on_conn(tx, item_id)?.ok_or_else(|| {
                        DbError::NotFound {
                            code: "work_item_not_found",
                            message: format!("Work item '{item_id}' not found"),
                        }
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

                let status = requested_status.unwrap_or(WORK_ITEM_STATUS_OPEN);
                enforce_completion_evidence(status, requested_evidence.as_deref())?;
                let id = requested_id.unwrap_or_else(|| format!("wi-{}", new_uuid()));
                let origin_turn_seq = match input.origin_turn_seq {
                    Some(seq) => seq,
                    None => default_origin_turn_seq_on_conn(tx, session_id)?,
                };
                let project_id = input
                    .project_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .or(session.project_id);

                tx.execute(
                    "INSERT INTO session_work_items
                     (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        id,
                        session_id,
                        project_id,
                        origin_turn_seq,
                        title,
                        requested_constraint,
                        status,
                        requested_evidence,
                        now,
                        now,
                    ],
                )?;
                let created_item = get_work_item_by_id_on_conn(tx, &id)?.ok_or_else(|| {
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
            })
        })
    }

    /// Transitions an existing session work item's status and optional evidence/fields while enforcing completion evidence.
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

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_session_on_conn(tx, session_id)?;
                let existing = get_work_item_by_id_on_conn(tx, item_id)?
                    .filter(|row| row.session_id == session_id)
                    .ok_or_else(|| DbError::NotFound {
                        code: "work_item_not_found",
                        message: format!(
                            "Work item '{item_id}' not found in session '{session_id}'"
                        ),
                    })?;

                let next_status = requested_status.unwrap_or(existing.status.as_str());
                let next_evidence = match &input.evidence_ref {
                    Some(explicit) => {
                        normalize_optional_text(explicit.as_deref(), MAX_EVIDENCE_REF_CHARS)
                    }
                    None => existing.evidence_ref.clone(),
                };
                enforce_completion_evidence(next_status, next_evidence.as_deref())?;

                let next_title = requested_title.unwrap_or(existing.title);
                let next_constraint = match &input.verbatim_constraint {
                    Some(explicit) => normalize_optional_text(
                        explicit.as_deref(),
                        MAX_VERBATIM_CONSTRAINT_CHARS,
                    ),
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
                     WHERE id = ?1 AND session_id = ?7",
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
                let updated = get_work_item_by_id_on_conn(tx, item_id)?.ok_or_else(|| {
                    DbError::NotFound {
                        code: "work_item_not_found",
                        message: format!("Work item '{item_id}' not found"),
                    }
                })?;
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
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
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
        assert_eq!(listed[0].id, "wi-1");
        assert_eq!(listed[1].id, "wi-2");

        let snap = db.session_snapshot(&session.id, None).expect("snapshot");
        assert_eq!(snap.work_items.len(), 2);
        assert_eq!(snap.work_items[0].id, "wi-1");
        assert_eq!(snap.work_items[1].id, "wi-2");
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
    }
}
