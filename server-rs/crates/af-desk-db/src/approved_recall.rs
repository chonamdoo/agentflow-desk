use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::conversation_recall::{
    ERR_APPROVAL_REVOKED, ERR_CROSS_SCOPE_RECALL_FORBIDDEN, ERR_IDEMPOTENCY_KEY_CONFLICT,
    ERR_RECALL_BUDGET_EXCEEDED, ERR_SOURCE_REVISION_MISMATCH, OwnerItemSourceRecord, QuoteRef,
    VISIBILITY_SCOPE_PRIVATE_SESSION, ct_eq_sha256_hex, get_owner_item_source_on_conn,
};
use crate::memory_scope::canonical_unit_version;
use crate::migrate::{DbError, DeskDb};
use crate::write::{new_uuid, now_iso, now_millis};

pub const APPROVED_RECALL_TOMBSTONE_NAMESPACE: &str = "recall:approved";
pub const MAX_APPROVED_RECALL_ITEMS: usize = 8;
pub const MAX_APPROVED_RECALL_BYTES: usize = 16 * 1024;
pub const MAX_EXCLUDE_MEMORY_IDS: usize = 64;
pub const TARGET_KIND_NEW_SESSION: &str = "new_session";

pub const STATUS_ACTIVE: &str = "active";
pub const STATUS_REVOKED: &str = "revoked";
pub const STATUS_SUPERSEDED: &str = "superseded";
pub const STATUS_INVALIDATED: &str = "invalidated";

pub const ERR_RECALL_MEMORY_NOT_FOUND: &str = "recall_memory_not_found";
pub const REASON_APPROVAL_SUPERSEDED: &str = "approval_superseded";
pub const REASON_APPROVAL_INVALIDATED: &str = "approval_invalidated";
pub const REASON_EXCLUDED_THIS_REQUEST: &str = "excluded_this_request";
pub const REASON_DUPLICATE_CONTENT: &str = "duplicate_content";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedRecallMemory {
    pub memory_id: String,
    pub approved_by: String,
    pub source_session_id: String,
    pub source_item_id: String,
    pub content_revision: i64,
    pub content_sha256: String,
    pub project_id: Option<String>,
    pub target_kind: String,
    pub visibility_scope: String,
    pub pinned: bool,
    pub approved_at: String,
    pub status: String,
    pub supersedes_id: Option<String>,
    pub status_reason: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct ApproveRecallMemoryInput<'a> {
    pub actor: &'a str,
    pub source: &'a QuoteRef,
    pub pinned: bool,
    pub supersedes_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApproveRecallMemoryOutcome {
    pub memory: ApprovedRecallMemory,
    pub duplicate: bool,
    pub superseded: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokeRecallMemoryOutcome {
    pub memory: ApprovedRecallMemory,
    pub already_revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecalledMemory {
    pub memory: ApprovedRecallMemory,
    pub source: OwnerItemSourceRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedRecallMemory {
    pub memory_id: String,
    pub reason_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecallSelection {
    pub recalled: Vec<RecalledMemory>,
    pub skipped: Vec<SkippedRecallMemory>,
    pub total_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSessionRecallPlan {
    pub selection: RecallSelection,
    pub already_planned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusRepair {
    memory_id: String,
    status: &'static str,
    reason_code: String,
}

pub fn parse_exclude_memory_ids(raw: Option<&serde_json::Value>) -> Result<Vec<String>, DbError> {
    let arr = match raw {
        None | Some(serde_json::Value::Null) => return Ok(Vec::new()),
        Some(serde_json::Value::Array(arr)) => arr,
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "excludeMemoryIds must be an array".to_string(),
            });
        }
    };
    if arr.len() > MAX_EXCLUDE_MEMORY_IDS {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: format!("excludeMemoryIds accepts at most {MAX_EXCLUDE_MEMORY_IDS} ids"),
        });
    }
    let mut out = BTreeSet::new();
    for entry in arr {
        let id = entry
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= 200)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "excludeMemoryIds entries must be non-empty strings".to_string(),
            })?;
        out.insert(id.to_string());
    }
    Ok(out.into_iter().collect())
}

fn ensure_approved_recall_tables_on_conn(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS approved_recall_memories (
            memory_id TEXT PRIMARY KEY,
            approved_by TEXT NOT NULL,
            source_session_id TEXT NOT NULL,
            source_item_id TEXT NOT NULL,
            content_revision INTEGER NOT NULL CHECK (content_revision >= 1),
            content_sha256 TEXT NOT NULL,
            project_id TEXT,
            target_kind TEXT NOT NULL,
            visibility_scope TEXT NOT NULL,
            pinned INTEGER NOT NULL DEFAULT 0,
            approved_at TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('active', 'revoked', 'superseded', 'invalidated')),
            supersedes_id TEXT,
            status_reason TEXT,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS approved_recall_memories_project_idx
            ON approved_recall_memories (project_id, status);
        CREATE TABLE IF NOT EXISTS approved_recall_injections (
            session_id TEXT PRIMARY KEY,
            turn_id TEXT NOT NULL,
            memory_ids TEXT NOT NULL
        );",
    )?;
    Ok(())
}

fn approved_recall_table_exists_on_conn(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'approved_recall_memories')",
        [],
        |r| r.get(0),
    )?)
}

fn injections_table_exists_on_conn(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'approved_recall_injections')",
        [],
        |r| r.get(0),
    )?)
}

const MEMORY_COLUMNS: &str = "memory_id, approved_by, source_session_id, source_item_id, \
     content_revision, content_sha256, project_id, target_kind, visibility_scope, pinned, \
     approved_at, status, supersedes_id, status_reason, updated_at";

fn row_to_memory(r: &rusqlite::Row<'_>) -> rusqlite::Result<ApprovedRecallMemory> {
    Ok(ApprovedRecallMemory {
        memory_id: r.get(0)?,
        approved_by: r.get(1)?,
        source_session_id: r.get(2)?,
        source_item_id: r.get(3)?,
        content_revision: r.get(4)?,
        content_sha256: r.get(5)?,
        project_id: r.get(6)?,
        target_kind: r.get(7)?,
        visibility_scope: r.get(8)?,
        pinned: r.get::<_, i64>(9)? != 0,
        approved_at: r.get(10)?,
        status: r.get(11)?,
        supersedes_id: r.get(12)?,
        status_reason: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

fn load_memory_on_conn(
    conn: &Connection,
    memory_id: &str,
) -> Result<Option<ApprovedRecallMemory>, DbError> {
    if !approved_recall_table_exists_on_conn(conn)? {
        return Ok(None);
    }
    let sql = format!(
        "SELECT {MEMORY_COLUMNS} FROM approved_recall_memories WHERE memory_id = ?1 LIMIT 1"
    );
    let mut memory = conn
        .query_row(&sql, params![memory_id], row_to_memory)
        .optional()?;
    if let Some(m) = memory.as_mut()
        && is_tombstoned_on_conn(conn, &m.memory_id)?
        && m.status == STATUS_ACTIVE
    {
        m.status = STATUS_REVOKED.to_string();
        m.status_reason = Some(ERR_APPROVAL_REVOKED.to_string());
    }
    Ok(memory)
}

pub fn is_tombstoned_on_conn(conn: &Connection, memory_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_memory_tombstones WHERE bot_id = ?1 AND note_id = ?2)",
        params![APPROVED_RECALL_TOMBSTONE_NAMESPACE, memory_id],
        |r| r.get(0),
    )?)
}

fn write_tombstone_on_conn(conn: &Connection, memory_id: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO bot_memory_tombstones (bot_id, note_id, rev, forgotten_at) \
         VALUES (?1, ?2, 1, ?3) \
         ON CONFLICT(bot_id, note_id) DO UPDATE SET \
         forgotten_at = MAX(bot_memory_tombstones.forgotten_at, excluded.forgotten_at)",
        params![APPROVED_RECALL_TOMBSTONE_NAMESPACE, memory_id, now_millis()],
    )?;
    Ok(())
}

fn set_status_on_conn(
    conn: &Connection,
    memory_id: &str,
    status: &str,
    reason_code: Option<&str>,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE approved_recall_memories SET status = ?2, status_reason = ?3, updated_at = ?4 \
         WHERE memory_id = ?1",
        params![memory_id, status, reason_code, now_iso()],
    )?;
    Ok(())
}

fn db_error_reason_code(err: &DbError) -> String {
    match err {
        DbError::NotFound { code, .. }
        | DbError::Conflict { code, .. }
        | DbError::Forbidden { code, .. }
        | DbError::InvalidInput { code, .. }
        | DbError::Gone { code, .. }
        | DbError::InsufficientStorage { code, .. } => (*code).to_string(),
        _ => "database_error".to_string(),
    }
}

fn revalidate_memory_on_conn(
    conn: &Connection,
    memory: &ApprovedRecallMemory,
    target_project_id: Option<&str>,
) -> Result<Result<OwnerItemSourceRecord, StatusRepair>, DbError> {
    let repair = |status: &'static str, reason: &str| StatusRepair {
        memory_id: memory.memory_id.clone(),
        status,
        reason_code: reason.to_string(),
    };
    if is_tombstoned_on_conn(conn, &memory.memory_id)? {
        return Ok(Err(repair(STATUS_REVOKED, ERR_APPROVAL_REVOKED)));
    }
    match memory.status.as_str() {
        STATUS_ACTIVE => {}
        STATUS_SUPERSEDED => return Ok(Err(repair(STATUS_SUPERSEDED, REASON_APPROVAL_SUPERSEDED))),
        STATUS_INVALIDATED => {
            return Ok(Err(repair(STATUS_INVALIDATED, REASON_APPROVAL_INVALIDATED)));
        }
        _ => return Ok(Err(repair(STATUS_REVOKED, ERR_APPROVAL_REVOKED))),
    }
    let source = match get_owner_item_source_on_conn(
        conn,
        &memory.source_session_id,
        &memory.source_item_id,
    ) {
        Ok(source) => source,
        Err(err @ (DbError::NotFound { .. } | DbError::Forbidden { .. })) => {
            return Ok(Err(repair(STATUS_INVALIDATED, &db_error_reason_code(&err))));
        }
        Err(err) => return Err(err),
    };
    let same_project = match (
        source.project_id.as_deref(),
        memory.project_id.as_deref(),
        target_project_id,
    ) {
        (Some(src), Some(mem), Some(tgt)) => src == mem && mem == tgt,
        _ => false,
    };
    if !same_project
        || source.visibility_scope != VISIBILITY_SCOPE_PRIVATE_SESSION
        || memory.visibility_scope != VISIBILITY_SCOPE_PRIVATE_SESSION
        || memory.target_kind != TARGET_KIND_NEW_SESSION
    {
        let source_project_moved = source.project_id.as_deref() != memory.project_id.as_deref();
        let status = if source_project_moved {
            STATUS_INVALIDATED
        } else {
            STATUS_ACTIVE
        };
        return Ok(Err(repair(status, ERR_CROSS_SCOPE_RECALL_FORBIDDEN)));
    }
    if source.content_revision != memory.content_revision
        || !ct_eq_sha256_hex(&source.content_sha256, &memory.content_sha256)
    {
        return Ok(Err(repair(
            STATUS_INVALIDATED,
            ERR_SOURCE_REVISION_MISMATCH,
        )));
    }
    Ok(Ok(source))
}

fn select_from_candidates_on_conn(
    conn: &Connection,
    candidates: Vec<ApprovedRecallMemory>,
    target_project_id: Option<&str>,
    exclude_memory_ids: &[String],
) -> Result<(RecallSelection, Vec<StatusRepair>), DbError> {
    let excluded: BTreeSet<&str> = exclude_memory_ids.iter().map(String::as_str).collect();
    let mut selection = RecallSelection::default();
    let mut repairs = Vec::new();
    let mut seen_sources = BTreeSet::new();
    let mut seen_content = BTreeSet::new();
    for memory in candidates {
        if excluded.contains(memory.memory_id.as_str()) {
            selection.skipped.push(SkippedRecallMemory {
                memory_id: memory.memory_id,
                reason_code: REASON_EXCLUDED_THIS_REQUEST.to_string(),
            });
            continue;
        }
        let source = match revalidate_memory_on_conn(conn, &memory, target_project_id)? {
            Ok(source) => source,
            Err(repair) => {
                selection.skipped.push(SkippedRecallMemory {
                    memory_id: memory.memory_id.clone(),
                    reason_code: repair.reason_code.clone(),
                });
                if repair.status != memory.status {
                    repairs.push(repair);
                }
                continue;
            }
        };
        let content_key = canonical_unit_version(&source.text);
        if !seen_sources.insert((source.session_id.clone(), source.item_id.clone()))
            || !seen_content.insert(content_key)
        {
            selection.skipped.push(SkippedRecallMemory {
                memory_id: memory.memory_id,
                reason_code: REASON_DUPLICATE_CONTENT.to_string(),
            });
            continue;
        }
        let next_bytes = selection.total_bytes.saturating_add(source.text.len());
        if selection.recalled.len() >= MAX_APPROVED_RECALL_ITEMS
            || next_bytes > MAX_APPROVED_RECALL_BYTES
        {
            selection.skipped.push(SkippedRecallMemory {
                memory_id: memory.memory_id,
                reason_code: ERR_RECALL_BUDGET_EXCEEDED.to_string(),
            });
            continue;
        }
        selection.total_bytes = next_bytes;
        selection.recalled.push(RecalledMemory { memory, source });
    }
    Ok((selection, repairs))
}

fn active_candidates_on_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<ApprovedRecallMemory>, DbError> {
    if !approved_recall_table_exists_on_conn(conn)? {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {MEMORY_COLUMNS} FROM approved_recall_memories \
         WHERE project_id = ?1 AND status = 'active' AND target_kind = ?2 \
         ORDER BY pinned DESC, approved_at DESC, memory_id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![project_id, TARGET_KIND_NEW_SESSION], row_to_memory)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn apply_repairs_on_conn(conn: &Connection, repairs: &[StatusRepair]) -> Result<(), DbError> {
    for repair in repairs {
        set_status_on_conn(
            conn,
            &repair.memory_id,
            repair.status,
            Some(&repair.reason_code),
        )?;
    }
    Ok(())
}

pub fn approve_recall_memory_on_conn(
    conn: &Connection,
    input: &ApproveRecallMemoryInput<'_>,
) -> Result<ApproveRecallMemoryOutcome, DbError> {
    ensure_approved_recall_tables_on_conn(conn)?;
    let source =
        get_owner_item_source_on_conn(conn, &input.source.session_id, &input.source.item_id)?;
    let Some(project_id) = source.project_id.clone() else {
        return Err(DbError::Forbidden {
            code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
            message: "Only messages from a project session can be approved as memory.".to_string(),
        });
    };
    if source.visibility_scope != VISIBILITY_SCOPE_PRIVATE_SESSION {
        return Err(DbError::Forbidden {
            code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
            message: "Only private session messages can be approved as memory.".to_string(),
        });
    }
    if source.content_revision != input.source.content_revision
        || !ct_eq_sha256_hex(&source.content_sha256, &input.source.content_sha256)
    {
        return Err(DbError::Conflict {
            code: ERR_SOURCE_REVISION_MISMATCH,
            message: "Referenced message changed after selection; re-select the updated source."
                .to_string(),
        });
    }

    let existing_sql = format!(
        "SELECT {MEMORY_COLUMNS} FROM approved_recall_memories \
         WHERE source_session_id = ?1 AND source_item_id = ?2 AND content_revision = ?3 \
           AND content_sha256 = ?4 AND project_id = ?5 AND target_kind = ?6 AND status = 'active' \
         ORDER BY approved_at ASC, memory_id ASC"
    );
    let existing: Vec<ApprovedRecallMemory> = {
        let mut stmt = conn.prepare(&existing_sql)?;
        let rows = stmt.query_map(
            params![
                source.session_id,
                source.item_id,
                source.content_revision,
                source.content_sha256,
                project_id,
                TARGET_KIND_NEW_SESSION
            ],
            row_to_memory,
        )?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for memory in existing {
        if is_tombstoned_on_conn(conn, &memory.memory_id)? {
            continue;
        }
        if memory.pinned == input.pinned
            && memory.supersedes_id.as_deref()
                == input.supersedes_id.or(memory.supersedes_id.as_deref())
        {
            return Ok(ApproveRecallMemoryOutcome {
                memory,
                duplicate: true,
                superseded: None,
            });
        }
        return Err(DbError::Conflict {
            code: ERR_IDEMPOTENCY_KEY_CONFLICT,
            message: "This message is already approved with a different scope or relation."
                .to_string(),
        });
    }

    let mut superseded = None;
    if let Some(prior_id) = input.supersedes_id {
        let prior = load_memory_on_conn(conn, prior_id)?.ok_or_else(|| DbError::NotFound {
            code: ERR_RECALL_MEMORY_NOT_FOUND,
            message: "Memory to replace was not found.".to_string(),
        })?;
        if prior.project_id.as_deref() != Some(project_id.as_str()) {
            return Err(DbError::Forbidden {
                code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
                message: "Memory to replace belongs to a different project.".to_string(),
            });
        }
        match prior.status.as_str() {
            STATUS_ACTIVE | STATUS_INVALIDATED => {}
            STATUS_SUPERSEDED => {
                return Err(DbError::Conflict {
                    code: ERR_IDEMPOTENCY_KEY_CONFLICT,
                    message: "Memory to replace was already replaced.".to_string(),
                });
            }
            _ => {
                return Err(DbError::Conflict {
                    code: ERR_APPROVAL_REVOKED,
                    message: "Memory to replace was revoked.".to_string(),
                });
            }
        }
        set_status_on_conn(
            conn,
            prior_id,
            STATUS_SUPERSEDED,
            Some(REASON_APPROVAL_SUPERSEDED),
        )?;
        write_tombstone_on_conn(conn, prior_id)?;
        superseded = Some(prior_id.to_string());
    }

    let now = now_iso();
    let memory = ApprovedRecallMemory {
        memory_id: new_uuid(),
        approved_by: input.actor.to_string(),
        source_session_id: source.session_id,
        source_item_id: source.item_id,
        content_revision: source.content_revision,
        content_sha256: source.content_sha256,
        project_id: Some(project_id),
        target_kind: TARGET_KIND_NEW_SESSION.to_string(),
        visibility_scope: VISIBILITY_SCOPE_PRIVATE_SESSION.to_string(),
        pinned: input.pinned,
        approved_at: now.clone(),
        status: STATUS_ACTIVE.to_string(),
        supersedes_id: input.supersedes_id.map(ToString::to_string),
        status_reason: None,
        updated_at: now,
    };
    conn.execute(
        &format!(
            "INSERT INTO approved_recall_memories ({MEMORY_COLUMNS}) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)"
        ),
        params![
            memory.memory_id,
            memory.approved_by,
            memory.source_session_id,
            memory.source_item_id,
            memory.content_revision,
            memory.content_sha256,
            memory.project_id,
            memory.target_kind,
            memory.visibility_scope,
            i64::from(memory.pinned),
            memory.approved_at,
            memory.status,
            memory.supersedes_id,
            memory.status_reason,
            memory.updated_at,
        ],
    )?;
    Ok(ApproveRecallMemoryOutcome {
        memory,
        duplicate: false,
        superseded,
    })
}

pub fn revoke_recall_memory_on_conn(
    conn: &Connection,
    memory_id: &str,
) -> Result<RevokeRecallMemoryOutcome, DbError> {
    ensure_approved_recall_tables_on_conn(conn)?;
    let tombstoned = is_tombstoned_on_conn(conn, memory_id)?;
    let Some(memory) = load_memory_on_conn(conn, memory_id)? else {
        if tombstoned {
            return Err(DbError::Conflict {
                code: ERR_APPROVAL_REVOKED,
                message: "Memory was already revoked.".to_string(),
            });
        }
        return Err(DbError::NotFound {
            code: ERR_RECALL_MEMORY_NOT_FOUND,
            message: "Memory was not found.".to_string(),
        });
    };
    let already_revoked = tombstoned && memory.status == STATUS_REVOKED;
    set_status_on_conn(conn, memory_id, STATUS_REVOKED, Some(ERR_APPROVAL_REVOKED))?;
    write_tombstone_on_conn(conn, memory_id)?;
    let memory = load_memory_on_conn(conn, memory_id)?.ok_or_else(|| DbError::NotFound {
        code: ERR_RECALL_MEMORY_NOT_FOUND,
        message: "Memory was not found.".to_string(),
    })?;
    Ok(RevokeRecallMemoryOutcome {
        memory,
        already_revoked,
    })
}

impl DeskDb {
    pub fn approve_recall_memory(
        &self,
        input: &ApproveRecallMemoryInput<'_>,
    ) -> Result<ApproveRecallMemoryOutcome, DbError> {
        self.with_write_tx(|tx| approve_recall_memory_on_conn(tx, input))
    }

    pub fn revoke_recall_memory(
        &self,
        memory_id: &str,
    ) -> Result<RevokeRecallMemoryOutcome, DbError> {
        self.with_write_tx(|tx| revoke_recall_memory_on_conn(tx, memory_id))
    }

    pub fn get_recall_memory(
        &self,
        memory_id: &str,
    ) -> Result<Option<ApprovedRecallMemory>, DbError> {
        self.with_conn(|conn| load_memory_on_conn(conn, memory_id))
    }

    pub fn list_recall_memories(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<ApprovedRecallMemory>, DbError> {
        self.with_conn(|conn| {
            if !approved_recall_table_exists_on_conn(conn)? {
                return Ok(Vec::new());
            }
            let sql = format!(
                "SELECT {MEMORY_COLUMNS} FROM approved_recall_memories \
                 WHERE (?1 IS NULL OR project_id = ?1) \
                 ORDER BY pinned DESC, approved_at DESC, memory_id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![project_id], row_to_memory)?;
            let mut out = Vec::new();
            for row in rows {
                let mut memory = row?;
                if memory.status == STATUS_ACTIVE && is_tombstoned_on_conn(conn, &memory.memory_id)?
                {
                    memory.status = STATUS_REVOKED.to_string();
                    memory.status_reason = Some(ERR_APPROVAL_REVOKED.to_string());
                }
                out.push(memory);
            }
            Ok(out)
        })
    }

    pub fn preview_new_session_recall(
        &self,
        project_id: &str,
        exclude_memory_ids: &[String],
    ) -> Result<RecallSelection, DbError> {
        self.with_conn(|conn| {
            let candidates = active_candidates_on_conn(conn, project_id)?;
            let (selection, _) = select_from_candidates_on_conn(
                conn,
                candidates,
                Some(project_id),
                exclude_memory_ids,
            )?;
            Ok(selection)
        })
    }

    pub fn plan_new_session_recall(
        &self,
        session_id: &str,
        turn_id: &str,
        exclude_memory_ids: &[String],
    ) -> Result<NewSessionRecallPlan, DbError> {
        self.with_write_tx(|tx| {
            ensure_approved_recall_tables_on_conn(tx)?;
            let already: Option<String> = tx
                .query_row(
                    "SELECT turn_id FROM approved_recall_injections WHERE session_id = ?1",
                    params![session_id],
                    |r| r.get(0),
                )
                .optional()?;
            if already.is_some() {
                return Ok(NewSessionRecallPlan {
                    selection: RecallSelection::default(),
                    already_planned: true,
                });
            }
            let session_row: Option<(Option<String>, Option<String>, Option<String>)> = tx
                .query_row(
                    "SELECT project_id, parent_session_id, forked_from FROM sessions \
                     WHERE id = ?1 LIMIT 1",
                    params![session_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((project_id, parent_session_id, forked_from)) = session_row else {
                return Err(DbError::NotFound {
                    code: "session_not_found",
                    message: format!("Session {session_id} not found"),
                });
            };
            let derived = parent_session_id.is_some_and(|s| !s.trim().is_empty())
                || forked_from.is_some_and(|s| !s.trim().is_empty());
            let prior_turns: i64 = tx.query_row(
                "SELECT COUNT(DISTINCT turn_id) FROM items \
                 WHERE session_id = ?1 AND kind = 'user_message' AND turn_id IS NOT NULL \
                   AND turn_id <> ?2",
                params![session_id, turn_id],
                |r| r.get(0),
            )?;
            let selection = match project_id.as_deref() {
                Some(pid) if !derived && prior_turns == 0 => {
                    let candidates = active_candidates_on_conn(tx, pid)?;
                    let (selection, repairs) = select_from_candidates_on_conn(
                        tx,
                        candidates,
                        Some(pid),
                        exclude_memory_ids,
                    )?;
                    apply_repairs_on_conn(tx, &repairs)?;
                    selection
                }
                _ => RecallSelection::default(),
            };
            let ids: Vec<&str> = selection
                .recalled
                .iter()
                .map(|r| r.memory.memory_id.as_str())
                .collect();
            tx.execute(
                "INSERT INTO approved_recall_injections (session_id, turn_id, memory_ids) \
                 VALUES (?1, ?2, ?3)",
                params![session_id, turn_id, serde_json::to_string(&ids)?],
            )?;
            Ok(NewSessionRecallPlan {
                selection,
                already_planned: false,
            })
        })
    }

    pub fn load_turn_recall_memories(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<RecallSelection, DbError> {
        self.with_write_tx(|tx| {
            if !injections_table_exists_on_conn(tx)? {
                return Ok(RecallSelection::default());
            }
            let raw: Option<String> = tx
                .query_row(
                    "SELECT memory_ids FROM approved_recall_injections \
                     WHERE session_id = ?1 AND turn_id = ?2",
                    params![session_id, turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(raw_ids) = raw else {
                return Ok(RecallSelection::default());
            };
            let ids: Vec<String> = serde_json::from_str(&raw_ids)?;
            if ids.is_empty() {
                return Ok(RecallSelection::default());
            }
            let target_project: Option<String> = tx
                .query_row(
                    "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                    params![session_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            let mut candidates = Vec::with_capacity(ids.len());
            let mut missing = Vec::new();
            for id in ids {
                let sql = format!(
                    "SELECT {MEMORY_COLUMNS} FROM approved_recall_memories WHERE memory_id = ?1"
                );
                match tx.query_row(&sql, params![id], row_to_memory).optional()? {
                    Some(memory) => candidates.push(memory),
                    None => missing.push(SkippedRecallMemory {
                        memory_id: id,
                        reason_code: ERR_RECALL_MEMORY_NOT_FOUND.to_string(),
                    }),
                }
            }
            let (mut selection, repairs) =
                select_from_candidates_on_conn(tx, candidates, target_project.as_deref(), &[])?;
            apply_repairs_on_conn(tx, &repairs)?;
            selection.skipped.extend(missing);
            Ok(selection)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use serde_json::json;

    use super::*;
    use crate::conversation_recall::compute_content_sha256;
    use crate::storage_maintenance::{
        VerifiedOfflineServerLock, restore_offline_verified_backup_staged,
    };
    use crate::test_support::migrations_dir;
    use crate::write_sessions::TurnOrigin;

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn open_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db")
    }

    fn temp_dir(label: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("af-cr2-{label}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn seed_project(db: &DeskDb, slug: &str) -> String {
        let (proj, _) = db
            .create_project(&json!({
                "name": format!("CR2 {slug}"),
                "slug": slug,
                "path": format!("/tmp/af-cr2-{slug}")
            }))
            .expect("create project");
        proj.id
    }

    fn seed_session(db: &DeskDb, project_id: Option<&str>, extra: serde_json::Value) -> String {
        let mut body = json!({
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/af-cr2-session"
        });
        if let Some(pid) = project_id {
            body["projectId"] = json!(pid);
        }
        if let (Some(dst), Some(src)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        db.create_session(&body).expect("create session").0.id
    }

    fn owner_message(db: &DeskDb, sid: &str, text: &str) -> (String, String) {
        let turn = db
            .append_session_turn_message(
                sid,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Owner,
            )
            .expect("owner message");
        (
            turn["itemId"].as_str().expect("itemId").to_string(),
            turn["turnId"].as_str().expect("turnId").to_string(),
        )
    }

    fn quote_ref(sid: &str, iid: &str, text: &str) -> QuoteRef {
        QuoteRef {
            session_id: sid.to_string(),
            item_id: iid.to_string(),
            content_revision: 1,
            content_sha256: compute_content_sha256(text),
        }
    }

    fn approve(db: &DeskDb, qref: &QuoteRef, pinned: bool) -> ApprovedRecallMemory {
        db.approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: qref,
            pinned,
            supersedes_id: None,
        })
        .expect("approve")
        .memory
    }

    fn new_session_with_first_turn(
        db: &DeskDb,
        project_id: &str,
        exclude: &[String],
    ) -> (String, String, NewSessionRecallPlan) {
        let sid = seed_session(db, Some(project_id), json!({}));
        let (_, turn_id) = owner_message(db, &sid, "fresh request");
        let plan = db
            .plan_new_session_recall(&sid, &turn_id, exclude)
            .expect("plan");
        (sid, turn_id, plan)
    }

    fn recalled_ids(selection: &RecallSelection) -> Vec<String> {
        selection
            .recalled
            .iter()
            .map(|r| r.memory.memory_id.clone())
            .collect()
    }

    #[test]
    fn approved_memory_recalls_once_in_new_session_first_turn_only() {
        let db = open_db();
        let pid = seed_project(&db, "recall-once");
        let src = seed_session(&db, Some(&pid), json!({}));
        let text = "Always run the formatter before committing.";
        let (iid, _) = owner_message(&db, &src, text);
        let memory = approve(&db, &quote_ref(&src, &iid, text), false);

        let (sid, turn_id, plan) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(
            recalled_ids(&plan.selection),
            vec![memory.memory_id.clone()]
        );
        let loaded = db.load_turn_recall_memories(&sid, &turn_id).expect("load");
        assert_eq!(loaded.recalled.len(), 1);
        assert_eq!(loaded.recalled[0].source.text, text);

        let replan = db
            .plan_new_session_recall(&sid, &turn_id, &[])
            .expect("replan");
        assert!(replan.already_planned);
        assert!(replan.selection.recalled.is_empty());

        let (_, second_turn) = owner_message(&db, &sid, "second request");
        assert!(
            db.plan_new_session_recall(&sid, &second_turn, &[])
                .expect("p")
                .already_planned
        );
        let second = db
            .load_turn_recall_memories(&sid, &second_turn)
            .expect("load2");
        assert!(second.recalled.is_empty());

        let resumed = seed_session(&db, Some(&pid), json!({}));
        let (_, t1) = owner_message(&db, &resumed, "first");
        let (_, t2) = owner_message(&db, &resumed, "second");
        let late = db
            .plan_new_session_recall(&resumed, &t2, &[])
            .expect("late plan");
        assert!(late.selection.recalled.is_empty());
        assert!(
            db.load_turn_recall_memories(&resumed, &t1)
                .expect("t1")
                .recalled
                .is_empty()
        );
    }

    #[test]
    fn one_shot_quote_alone_never_becomes_memory() {
        let db = open_db();
        let pid = seed_project(&db, "quote-only");
        let src = seed_session(&db, Some(&pid), json!({}));
        owner_message(&db, &src, "Only for this request.");
        let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
        assert!(plan.selection.recalled.is_empty());
        assert!(
            db.list_recall_memories(Some(&pid))
                .expect("list")
                .is_empty()
        );
    }

    #[test]
    fn revoked_memory_is_not_recalled_and_normal_memory_is_kept() {
        let db = open_db();
        let pid = seed_project(&db, "revoke");
        let src = seed_session(&db, Some(&pid), json!({}));
        let (keep_iid, _) = owner_message(&db, &src, "Keep this rule.");
        let (drop_iid, _) = owner_message(&db, &src, "Drop this rule.");
        let keep = approve(&db, &quote_ref(&src, &keep_iid, "Keep this rule."), false);
        let dropped = approve(&db, &quote_ref(&src, &drop_iid, "Drop this rule."), true);

        let (planned_sid, planned_turn, before) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(
            recalled_ids(&before.selection),
            vec![dropped.memory_id.clone(), keep.memory_id.clone()]
        );

        let revoked = db.revoke_recall_memory(&dropped.memory_id).expect("revoke");
        assert_eq!(revoked.memory.status, STATUS_REVOKED);
        assert!(!revoked.already_revoked);
        let again = db
            .revoke_recall_memory(&dropped.memory_id)
            .expect("revoke again");
        assert!(again.already_revoked);

        let cached = db
            .load_turn_recall_memories(&planned_sid, &planned_turn)
            .expect("planned before revoke");
        assert_eq!(recalled_ids(&cached), vec![keep.memory_id.clone()]);
        assert!(
            cached
                .skipped
                .iter()
                .any(|s| s.memory_id == dropped.memory_id && s.reason_code == ERR_APPROVAL_REVOKED)
        );

        let (_, _, after) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(recalled_ids(&after.selection), vec![keep.memory_id.clone()]);

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE approved_recall_memories SET status = 'active' WHERE memory_id = ?1",
                params![dropped.memory_id],
            )?;
            Ok(())
        })
        .expect("simulate stale cache row");
        let (_, _, stale) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(recalled_ids(&stale.selection), vec![keep.memory_id.clone()]);
        let healed = db
            .get_recall_memory(&dropped.memory_id)
            .expect("get")
            .expect("row");
        assert_eq!(healed.status, STATUS_REVOKED);
    }

    #[test]
    fn source_change_delete_or_project_move_invalidates_and_requires_reapproval() {
        let db = open_db();
        let pid = seed_project(&db, "invalidate");
        let other = seed_project(&db, "invalidate-other");
        let src = seed_session(&db, Some(&pid), json!({}));
        let (edit_iid, _) = owner_message(&db, &src, "Original wording.");
        let (del_iid, _) = owner_message(&db, &src, "Will be deleted.");
        let moved_src = seed_session(&db, Some(&pid), json!({}));
        let (moved_iid, _) = owner_message(&db, &moved_src, "Will move projects.");
        let edited = approve(&db, &quote_ref(&src, &edit_iid, "Original wording."), false);
        let deleted = approve(&db, &quote_ref(&src, &del_iid, "Will be deleted."), false);
        let moved = approve(
            &db,
            &quote_ref(&moved_src, &moved_iid, "Will move projects."),
            false,
        );

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE items SET data = json_set(json_set(data, '$.input.text', 'Changed wording.'), '$.contentRevision', 2) \
                 WHERE session_id = ?1 AND id = ?2",
                params![src, edit_iid],
            )?;
            conn.execute(
                "DELETE FROM items WHERE session_id = ?1 AND id = ?2",
                params![src, del_iid],
            )?;
            conn.execute(
                "UPDATE sessions SET project_id = ?1 WHERE id = ?2",
                params![other, moved_src],
            )?;
            Ok(())
        })
        .expect("mutate sources");

        let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
        assert!(plan.selection.recalled.is_empty());
        let reasons: Vec<(String, String)> = plan
            .selection
            .skipped
            .iter()
            .map(|s| (s.memory_id.clone(), s.reason_code.clone()))
            .collect();
        assert!(reasons.contains(&(
            edited.memory_id.clone(),
            ERR_SOURCE_REVISION_MISMATCH.to_string()
        )));
        assert!(reasons.contains(&(
            deleted.memory_id.clone(),
            "source_item_not_found".to_string()
        )));
        assert!(reasons.contains(&(
            moved.memory_id.clone(),
            ERR_CROSS_SCOPE_RECALL_FORBIDDEN.to_string()
        )));
        for id in [&edited.memory_id, &deleted.memory_id, &moved.memory_id] {
            assert_eq!(
                db.get_recall_memory(id).expect("get").expect("row").status,
                STATUS_INVALIDATED
            );
        }

        let stale_ref = quote_ref(&src, &edit_iid, "Original wording.");
        let err = db
            .approve_recall_memory(&ApproveRecallMemoryInput {
                actor: "desktop_owner:local-human",
                source: &stale_ref,
                pinned: false,
                supersedes_id: None,
            })
            .expect_err("stale revision");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: ERR_SOURCE_REVISION_MISMATCH,
                ..
            }
        ));
        let fresh_ref = QuoteRef {
            content_revision: 2,
            content_sha256: compute_content_sha256("Changed wording."),
            ..stale_ref
        };
        let reapproved = db
            .approve_recall_memory(&ApproveRecallMemoryInput {
                actor: "desktop_owner:local-human",
                source: &fresh_ref,
                pinned: false,
                supersedes_id: Some(&edited.memory_id),
            })
            .expect("re-approve");
        assert_eq!(
            reapproved.superseded.as_deref(),
            Some(edited.memory_id.as_str())
        );
        let (_, _, replan) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(
            recalled_ids(&replan.selection),
            vec![reapproved.memory.memory_id]
        );
        assert_eq!(replan.selection.recalled[0].source.text, "Changed wording.");
    }

    #[test]
    fn exclusion_budget_duplicates_supersede_and_scope_rules_hold() {
        let db = open_db();
        let pid = seed_project(&db, "budget");
        let other = seed_project(&db, "budget-other");
        let src = seed_session(&db, Some(&pid), json!({}));
        let src2 = seed_session(&db, Some(&pid), json!({}));
        let (a_iid, _) = owner_message(&db, &src, "Same sentence.");
        let (b_iid, _) = owner_message(&db, &src2, "Same sentence.  ");
        let a = approve(&db, &quote_ref(&src, &a_iid, "Same sentence."), false);
        let b = approve(&db, &quote_ref(&src2, &b_iid, "Same sentence.  "), false);
        let dup = approve(&db, &quote_ref(&src, &a_iid, "Same sentence."), false);
        assert_eq!(dup.memory_id, a.memory_id);

        let conflict = db
            .approve_recall_memory(&ApproveRecallMemoryInput {
                actor: "desktop_owner:local-human",
                source: &quote_ref(&src, &a_iid, "Same sentence."),
                pinned: true,
                supersedes_id: None,
            })
            .expect_err("conflicting re-approval");
        assert!(matches!(
            conflict,
            DbError::Conflict {
                code: ERR_IDEMPOTENCY_KEY_CONFLICT,
                ..
            }
        ));

        let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(plan.selection.recalled.len(), 1);
        assert!(
            plan.selection
                .skipped
                .iter()
                .any(|s| s.reason_code == REASON_DUPLICATE_CONTENT)
        );

        let (_, _, excluded) =
            new_session_with_first_turn(&db, &pid, &[a.memory_id.clone(), b.memory_id.clone()]);
        assert!(excluded.selection.recalled.is_empty());
        let (_, _, after_exclusion) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(after_exclusion.selection.recalled.len(), 1);

        let big = "x".repeat(MAX_APPROVED_RECALL_BYTES - 4);
        let (big_iid, _) = owner_message(&db, &src, &big);
        let big_mem = approve(&db, &quote_ref(&src, &big_iid, &big), true);
        let (_, _, budget) = new_session_with_first_turn(&db, &pid, &[]);
        assert_eq!(
            recalled_ids(&budget.selection),
            vec![big_mem.memory_id.clone()]
        );
        assert!(budget.selection.total_bytes <= MAX_APPROVED_RECALL_BYTES);
        assert!(
            budget
                .selection
                .skipped
                .iter()
                .any(|s| s.reason_code == ERR_RECALL_BUDGET_EXCEEDED)
        );

        let other_sid = seed_session(&db, Some(&other), json!({}));
        let (_, other_turn) = owner_message(&db, &other_sid, "other project");
        let foreign = db
            .plan_new_session_recall(&other_sid, &other_turn, &[])
            .expect("other");
        assert!(foreign.selection.recalled.is_empty());

        let child = seed_session(&db, Some(&pid), json!({ "parentSessionId": src }));
        let (_, child_turn) = owner_message(&db, &child, "child");
        assert!(
            db.plan_new_session_recall(&child, &child_turn, &[])
                .expect("child")
                .selection
                .recalled
                .is_empty()
        );

        let no_project = seed_session(&db, None, json!({}));
        let (np_iid, np_turn) = owner_message(&db, &no_project, "No project rule.");
        let err = db
            .approve_recall_memory(&ApproveRecallMemoryInput {
                actor: "desktop_owner:local-human",
                source: &quote_ref(&no_project, &np_iid, "No project rule."),
                pinned: false,
                supersedes_id: None,
            })
            .expect_err("no project");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
                ..
            }
        ));
        assert!(
            db.plan_new_session_recall(&no_project, &np_turn, &[])
                .expect("np")
                .selection
                .recalled
                .is_empty()
        );

        db.revoke_recall_memory(&a.memory_id).expect("revoke a");
        let (c_iid, _) = owner_message(&db, &src2, "Replacement sentence.");
        let err = db
            .approve_recall_memory(&ApproveRecallMemoryInput {
                actor: "desktop_owner:local-human",
                source: &quote_ref(&src2, &c_iid, "Replacement sentence."),
                pinned: true,
                supersedes_id: Some(&a.memory_id),
            })
            .expect_err("supersede revoked");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: ERR_APPROVAL_REVOKED,
                ..
            }
        ));
        assert!(matches!(
            db.revoke_recall_memory("missing-memory")
                .expect_err("missing"),
            DbError::NotFound {
                code: ERR_RECALL_MEMORY_NOT_FOUND,
                ..
            }
        ));
    }

    fn offline_lock(dir: &Path) -> VerifiedOfflineServerLock {
        let lock_path = dir.join("desk.server.lock");
        fs::write(&lock_path, format!("{}\n", std::process::id())).expect("lock");
        VerifiedOfflineServerLock::verify_owned_lock_file(&lock_path).expect("verify lock")
    }

    fn restore(dir: &Path, db_path: &Path, backup: &Path) {
        let lock = offline_lock(dir);
        restore_offline_verified_backup_staged(
            &lock,
            db_path,
            backup,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("offline restore");
        let _ = fs::remove_file(dir.join("desk.server.lock"));
    }

    #[test]
    fn revoked_memory_stays_revoked_across_multi_step_old_backup_restore_and_reopen() {
        let dir = temp_dir("restore");
        let db_path = dir.join("agentflow.db");
        let oldest = dir.join("backup-oldest.db");
        let middle = dir.join("backup-middle.db");

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open");
        let pid = seed_project(&db, "restore");
        let src = seed_session(&db, Some(&pid), json!({}));
        let (keep_iid, _) = owner_message(&db, &src, "Restore keep.");
        let (gone_iid, _) = owner_message(&db, &src, "Restore revoked.");
        let keep = approve(&db, &quote_ref(&src, &keep_iid, "Restore keep."), false);
        let gone = approve(&db, &quote_ref(&src, &gone_iid, "Restore revoked."), false);
        db.vacuum_into_verified(&oldest).expect("oldest backup");
        let (late_iid, _) = owner_message(&db, &src, "Restore late.");
        approve(&db, &quote_ref(&src, &late_iid, "Restore late."), false);
        db.vacuum_into_verified(&middle).expect("middle backup");
        db.revoke_recall_memory(&gone.memory_id).expect("revoke");
        db.close().expect("close");
        drop(db);

        restore(&dir, &db_path, &middle);
        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen 1");
        let (_, _, plan) = new_session_with_first_turn(&reopened, &pid, &[]);
        let ids = recalled_ids(&plan.selection);
        assert!(!ids.contains(&gone.memory_id));
        assert!(ids.contains(&keep.memory_id));
        assert_eq!(
            reopened
                .get_recall_memory(&gone.memory_id)
                .expect("get")
                .expect("row")
                .status,
            STATUS_REVOKED
        );
        reopened.close().expect("close 1");
        drop(reopened);

        restore(&dir, &db_path, &oldest);
        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen 2");
        let (_, _, plan) = new_session_with_first_turn(&reopened, &pid, &[]);
        assert_eq!(recalled_ids(&plan.selection), vec![keep.memory_id.clone()]);
        assert!(
            plan.selection
                .skipped
                .iter()
                .any(|s| s.memory_id == gone.memory_id && s.reason_code == ERR_APPROVAL_REVOKED)
        );
        assert!(
            reopened
                .list_recall_memories(Some(&pid))
                .expect("list")
                .iter()
                .any(|m| m.memory_id == gone.memory_id && m.status == STATUS_REVOKED)
        );
        reopened.close().expect("close 2");
        drop(reopened);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exclude_ids_parse_rejects_non_arrays_and_non_strings() {
        assert!(parse_exclude_memory_ids(None).expect("none").is_empty());
        assert_eq!(
            parse_exclude_memory_ids(Some(&json!(["b", "a", "a"]))).expect("ids"),
            vec!["a".to_string(), "b".to_string()]
        );
        assert!(parse_exclude_memory_ids(Some(&json!("a"))).is_err());
        assert!(parse_exclude_memory_ids(Some(&json!([1]))).is_err());
        assert!(
            parse_exclude_memory_ids(Some(&json!(vec!["x"; MAX_EXCLUDE_MEMORY_IDS + 1]))).is_err()
        );
    }
}
