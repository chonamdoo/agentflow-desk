use std::collections::{BTreeMap, HashMap, HashSet};

use af_protocol::{
    WorkItemActor as ProtocolWorkItemActor, WorkItemConflictCode, WorkItemProtectionPolicy,
};
use af_redact::{redact_sensitive_text_untruncated, sha256_hex};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::SessionsDb;
use crate::session_read::get_session_on_conn;
use af_desk_db_core::DbError;
use af_desk_db_core::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

pub use af_desk_db_core::{
    SessionWorkItemDoneReport, SessionWorkItemRecord, WORK_ITEM_STATUS_BLOCKED,
    WORK_ITEM_STATUS_DROPPED_BY_USER, WORK_ITEM_STATUS_IN_PROGRESS, WORK_ITEM_STATUS_OPEN,
    WORK_ITEM_STATUS_VERIFIED_DONE,
};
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
pub const ERR_WORK_ITEM_REVISION_CONFLICT: &str =
    WorkItemConflictCode::WorkItemRevisionConflict.code();
pub const ERR_WORK_ITEM_HUMAN_PROTECTED: &str = WorkItemConflictCode::WorkItemHumanProtected.code();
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

/// Caller authority governing work-item policy enforcement between human REST/UI calls and agent MCP calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkItemActor {
    #[default]
    UserHost,
    AgentMcp,
}

impl WorkItemActor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserHost => "user_host",
            Self::AgentMcp => "agent_mcp",
        }
    }

    fn last_editor_str(self) -> &'static str {
        match self {
            Self::UserHost => "human",
            Self::AgentMcp => "agent",
        }
    }
}

pub type WorkItemProtectionsMap = BTreeMap<String, SessionWorkItemProtectionRecord>;
pub type WorkItemOutcomeWithList<T> = (T, Vec<SessionWorkItemRecord>, WorkItemProtectionsMap);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemProtectionRecord {
    pub pinned: bool,
    pub human_protected: bool,
    pub last_editor: String,
    pub ai_edit_allowed: bool,
    pub last_human_edit_at: Option<String>,
}

impl SessionWorkItemProtectionRecord {
    fn for_create(
        actor: WorkItemActor,
        pinned: Option<bool>,
        human_protected: Option<bool>,
        ai_edit_allowed: Option<bool>,
        now: &str,
    ) -> Result<Self, DbError> {
        match actor {
            WorkItemActor::UserHost => {
                let (protected, ai_allowed) = match (human_protected, ai_edit_allowed) {
                    (Some(hp), Some(ai)) => (hp, ai),
                    (Some(hp), None) => (hp, !hp),
                    (None, Some(ai)) => (!ai, ai),
                    (None, None) => (true, false),
                };
                Ok(Self {
                    pinned: pinned.unwrap_or(false),
                    human_protected: protected,
                    last_editor: actor.last_editor_str().to_string(),
                    ai_edit_allowed: ai_allowed,
                    last_human_edit_at: Some(now.to_string()),
                })
            }
            WorkItemActor::AgentMcp => {
                if pinned.is_some() || human_protected.is_some() || ai_edit_allowed.is_some() {
                    return Err(DbError::Forbidden {
                        code: ERR_WORK_ITEM_HUMAN_PROTECTED,
                        message:
                            "Agent MCP calls cannot modify work item protection or pinning flags"
                                .to_string(),
                    });
                }
                Ok(Self {
                    pinned: false,
                    human_protected: false,
                    last_editor: actor.last_editor_str().to_string(),
                    ai_edit_allowed: true,
                    last_human_edit_at: None,
                })
            }
        }
    }

    fn for_update(
        &self,
        actor: WorkItemActor,
        pinned: Option<bool>,
        human_protected: Option<bool>,
        ai_edit_allowed: Option<bool>,
        content_changed: bool,
        now: &str,
    ) -> Result<Self, DbError> {
        match actor {
            WorkItemActor::UserHost => {
                let next_pinned = pinned.unwrap_or(self.pinned);
                let (next_protected, next_ai_allowed) = match (human_protected, ai_edit_allowed) {
                    (Some(hp), Some(ai)) => (hp, ai),
                    (Some(hp), None) => (hp, !hp),
                    (None, Some(ai)) => (!ai, ai),
                    (None, None) => {
                        if content_changed {
                            (true, false)
                        } else {
                            (self.human_protected, self.ai_edit_allowed)
                        }
                    }
                };
                Ok(Self {
                    pinned: next_pinned,
                    human_protected: next_protected,
                    last_editor: actor.last_editor_str().to_string(),
                    ai_edit_allowed: next_ai_allowed,
                    last_human_edit_at: Some(now.to_string()),
                })
            }
            WorkItemActor::AgentMcp => Ok(Self {
                pinned: self.pinned,
                human_protected: self.human_protected,
                last_editor: actor.last_editor_str().to_string(),
                ai_edit_allowed: self.ai_edit_allowed,
                last_human_edit_at: self.last_human_edit_at.clone(),
            }),
        }
    }

    fn to_policy(&self, revision: i64, terminal_locked: bool) -> WorkItemProtectionPolicy {
        let parsed_editor = match self.last_editor.as_str() {
            "human" => ProtocolWorkItemActor::Human,
            "system" => ProtocolWorkItemActor::System,
            _ => ProtocolWorkItemActor::Agent,
        };
        let effective_last_editor = if self.ai_edit_allowed && !self.pinned && !self.human_protected
        {
            ProtocolWorkItemActor::System
        } else {
            parsed_editor
        };
        WorkItemProtectionPolicy {
            pinned: self.pinned,
            human_protected: self.human_protected,
            last_editor: effective_last_editor,
            revision: u64::try_from(revision.max(1)).unwrap_or(u64::MAX),
            terminal_locked,
        }
    }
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
    pub pinned: Option<bool>,
    pub human_protected: Option<bool>,
    pub ai_edit_allowed: Option<bool>,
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
    pub pinned: Option<bool>,
    pub human_protected: Option<bool>,
    pub ai_edit_allowed: Option<bool>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection: Option<SessionWorkItemProtectionRecord>,
}

/// Result of transitioning a session work item, including idempotent replay metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionSessionWorkItemOutcome {
    pub item: SessionWorkItemRecord,
    pub seq: i64,
    #[serde(default)]
    pub deduplicated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection: Option<SessionWorkItemProtectionRecord>,
}

/// Result of an atomic batch work-item upsert, including idempotent replay metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchUpsertSessionWorkItemsOutcome {
    pub outcomes: Vec<UpsertSessionWorkItemOutcome>,
    #[serde(default)]
    pub deduplicated: bool,
    #[serde(default)]
    pub protections: BTreeMap<String, SessionWorkItemProtectionRecord>,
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

const WORK_ITEMS_PROTECTION_BACKFILL_SQL: &str = "UPDATE session_work_items
SET
    human_protected = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN 1
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN 0
        ELSE 1
    END,
    ai_edit_allowed = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN 0
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN 1
        ELSE 0
    END,
    last_editor = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN COALESCE(
            (SELECT CASE h.actor
                WHEN 'agent_mcp' THEN 'agent'
                WHEN 'user_host' THEN 'human'
                ELSE 'system'
            END
            FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
            ORDER BY h.revision DESC, h.id DESC
            LIMIT 1),
            'human'
        )
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN 'agent'
        ELSE 'human'
    END,
    last_human_edit_at = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN COALESCE(
            (SELECT h.created_at
            FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
            ORDER BY h.revision DESC, h.id DESC
            LIMIT 1),
            updated_at
        )
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN NULL
        ELSE updated_at
    END
WHERE last_human_edit_at IS NULL AND ai_edit_allowed = 0;";

struct SavepointGuard<'a> {
    conn: &'a Connection,
    name: &'static str,
    owns_outer_tx: bool,
    committed: bool,
}

impl<'a> SavepointGuard<'a> {
    fn start(conn: &'a Connection, name: &'static str) -> Result<Self, DbError> {
        let owns_outer_tx = conn.is_autocommit();
        if owns_outer_tx {
            conn.execute_batch("BEGIN IMMEDIATE;")?;
        } else {
            conn.execute_batch(&format!("SAVEPOINT {name};"))?;
        }
        Ok(Self {
            conn,
            name,
            owns_outer_tx,
            committed: false,
        })
    }

    fn commit(mut self) -> Result<(), DbError> {
        if self.owns_outer_tx {
            self.conn.execute_batch("COMMIT;")?;
        } else {
            self.conn
                .execute_batch(&format!("RELEASE SAVEPOINT {};", self.name))?;
        }
        self.committed = true;
        Ok(())
    }
}

impl Drop for SavepointGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            if self.owns_outer_tx {
                let _ = self.conn.execute_batch("ROLLBACK;");
            } else {
                let _ = self.conn.execute_batch(&format!(
                    "ROLLBACK TO SAVEPOINT {0}; RELEASE SAVEPOINT {0};",
                    self.name
                ));
            }
        }
    }
}

pub fn ensure_work_items_schema(conn: &Connection) -> Result<(), DbError> {
    let sp = SavepointGuard::start(conn, "work_items_protection_migration")?;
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
            pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
            human_protected INTEGER NOT NULL DEFAULT 1 CHECK (human_protected IN (0, 1)),
            last_editor TEXT NOT NULL DEFAULT 'human' CHECK (last_editor IN ('human', 'agent', 'system')),
            ai_edit_allowed INTEGER NOT NULL DEFAULT 0 CHECK (ai_edit_allowed IN (0, 1)),
            last_human_edit_at TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (session_id, id),
            CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
            CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0)),
            CHECK (revision >= 1)
        );",
    )?;
    let mut needs_protection_backfill = false;
    if table_has_legacy_single_id_pk(conn)? {
        let legacy_cols: HashSet<String> = work_item_table_columns(conn)?
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        if !legacy_cols.contains("human_protected")
            || !legacy_cols.contains("last_editor")
            || !legacy_cols.contains("ai_edit_allowed")
            || !legacy_cols.contains("last_human_edit_at")
        {
            needs_protection_backfill = true;
        }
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
        let pinned_expr = if legacy_cols.contains("pinned") {
            "CASE WHEN pinned IN (0, 1) THEN pinned ELSE 0 END"
        } else {
            "0"
        };
        let human_protected_expr = if legacy_cols.contains("human_protected") {
            "CASE WHEN human_protected IN (0, 1) THEN human_protected ELSE 1 END"
        } else {
            "1"
        };
        let last_editor_expr = if legacy_cols.contains("last_editor") {
            "CASE WHEN last_editor IN ('human', 'agent', 'system') THEN last_editor ELSE 'human' END"
        } else {
            "'human'"
        };
        let ai_edit_allowed_expr = if legacy_cols.contains("ai_edit_allowed") {
            "CASE WHEN ai_edit_allowed IN (0, 1) THEN ai_edit_allowed ELSE 0 END"
        } else {
            "0"
        };
        let last_human_edit_at_expr = if legacy_cols.contains("last_human_edit_at") {
            "last_human_edit_at"
        } else {
            "NULL"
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
                pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
                human_protected INTEGER NOT NULL DEFAULT 1 CHECK (human_protected IN (0, 1)),
                last_editor TEXT NOT NULL DEFAULT 'human' CHECK (last_editor IN ('human', 'agent', 'system')),
                ai_edit_allowed INTEGER NOT NULL DEFAULT 0 CHECK (ai_edit_allowed IN (0, 1)),
                last_human_edit_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (session_id, id),
                CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
                CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0)),
                CHECK (revision >= 1)
            );
            INSERT INTO session_work_items
                (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, done_report_evidence, done_report_at, revision, pinned, human_protected, last_editor, ai_edit_allowed, last_human_edit_at, created_at, updated_at)
            SELECT id, session_id, project_id, origin_turn_seq, title, {assignee_expr}, {depends_expr}, verbatim_constraint, status, evidence_ref, {done_report_evidence_expr}, {done_report_at_expr}, {revision_expr}, {pinned_expr}, {human_protected_expr}, {last_editor_expr}, {ai_edit_allowed_expr}, {last_human_edit_at_expr}, created_at, updated_at
            FROM session_work_items_legacy;
            DROP TABLE session_work_items_legacy;"
        );
        conn.execute_batch(&migrate_sql)?;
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
    if !existing_cols.contains("pinned") {
        conn.execute_batch(
            "ALTER TABLE session_work_items ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1));",
        )?;
    }
    if !existing_cols.contains("human_protected") {
        conn.execute_batch(
            "ALTER TABLE session_work_items ADD COLUMN human_protected INTEGER NOT NULL DEFAULT 1 CHECK (human_protected IN (0, 1));",
        )?;
        needs_protection_backfill = true;
    }
    if !existing_cols.contains("last_editor") {
        conn.execute_batch(
            "ALTER TABLE session_work_items ADD COLUMN last_editor TEXT NOT NULL DEFAULT 'human' CHECK (last_editor IN ('human', 'agent', 'system'));",
        )?;
        needs_protection_backfill = true;
    }
    if !existing_cols.contains("ai_edit_allowed") {
        conn.execute_batch(
            "ALTER TABLE session_work_items ADD COLUMN ai_edit_allowed INTEGER NOT NULL DEFAULT 0 CHECK (ai_edit_allowed IN (0, 1));",
        )?;
        needs_protection_backfill = true;
    }
    if !existing_cols.contains("last_human_edit_at") {
        conn.execute_batch("ALTER TABLE session_work_items ADD COLUMN last_human_edit_at TEXT;")?;
        needs_protection_backfill = true;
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
        CREATE INDEX IF NOT EXISTS idx_session_work_items_session_protected
            ON session_work_items (session_id, pinned, human_protected);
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
    if needs_protection_backfill {
        conn.execute_batch(WORK_ITEMS_PROTECTION_BACKFILL_SQL)?;
    }
    sp.commit()?;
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
    if raw.chars().count() > MAX_DONE_EVIDENCE_CHARS {
        return Err(DbError::InvalidInput {
            code: ERR_WORK_ITEM_EVIDENCE_TOO_LONG,
            message: format!("doneEvidence must be at most {MAX_DONE_EVIDENCE_CHARS} characters"),
        });
    }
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

struct ProtectionOverrideInput {
    pinned: Option<bool>,
    human_protected: Option<bool>,
    ai_edit_allowed: Option<bool>,
}

impl ProtectionOverrideInput {
    fn has_any(&self) -> bool {
        self.pinned.is_some() || self.human_protected.is_some() || self.ai_edit_allowed.is_some()
    }
}

fn enforce_agent_protection_policy(
    actor: WorkItemActor,
    existing: &SessionWorkItemRecord,
    protection: &SessionWorkItemProtectionRecord,
    expected_revision: Option<i64>,
    next_status: &str,
    evidence_ref: Option<&str>,
    overrides: &ProtectionOverrideInput,
) -> Result<(), DbError> {
    if actor != WorkItemActor::AgentMcp {
        return Ok(());
    }
    if overrides.has_any() {
        return Err(DbError::Forbidden {
            code: ERR_WORK_ITEM_HUMAN_PROTECTED,
            message: "Agent MCP calls cannot modify work item protection or pinning flags"
                .to_string(),
        });
    }
    let forge_user_confirmed = evidence_ref
        .map(str::trim)
        .is_some_and(|ev| ev.eq_ignore_ascii_case(WORK_ITEM_USER_CONFIRMED_EVIDENCE));
    let policy = protection.to_policy(existing.revision, existing.is_terminal());
    let actual_expected = expected_revision.and_then(|r| u64::try_from(r).ok());
    match policy.check_mutation(
        ProtocolWorkItemActor::Agent,
        actual_expected,
        false,
        Some(next_status),
        forge_user_confirmed,
    ) {
        Ok(()) => Ok(()),
        Err(WorkItemConflictCode::WorkItemHumanProtected) => Err(DbError::Forbidden {
            code: ERR_WORK_ITEM_HUMAN_PROTECTED,
            message: format!(
                "Work item '{}' is protected by human edit or pinning and cannot be mutated by AgentMcp",
                existing.id
            ),
        }),
        Err(WorkItemConflictCode::WorkItemTerminalLocked) => Err(DbError::Forbidden {
            code: ERR_MCP_TERMINAL_STATUS_LOCKED,
            message: "Agent MCP calls cannot reopen or mutate a terminal work item".to_string(),
        }),
        Err(WorkItemConflictCode::WorkItemRevisionConflict) => Err(DbError::Conflict {
            code: ERR_WORK_ITEM_REVISION_CONFLICT,
            message: format!(
                "Stale work item edit for '{}': current revision is {}",
                existing.id, existing.revision
            ),
        }),
        Err(other) => Err(DbError::Forbidden {
            code: other.code(),
            message: format!("Work item '{}' cannot be mutated by AgentMcp", existing.id),
        }),
    }
}

fn row_to_work_item_protection(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<SessionWorkItemProtectionRecord> {
    let pinned: i64 = row.get(0)?;
    let human_protected: i64 = row.get(1)?;
    let last_editor: String = row.get(2)?;
    let ai_edit_allowed: i64 = row.get(3)?;
    let last_human_edit_at: Option<String> = row.get(4)?;
    Ok(SessionWorkItemProtectionRecord {
        pinned: pinned != 0,
        human_protected: human_protected != 0,
        last_editor,
        ai_edit_allowed: ai_edit_allowed != 0,
        last_human_edit_at,
    })
}

fn get_work_item_protection_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
) -> Result<Option<SessionWorkItemProtectionRecord>, DbError> {
    conn.query_row(
        "SELECT pinned, human_protected, last_editor, ai_edit_allowed, last_human_edit_at
         FROM session_work_items
         WHERE session_id = ?1 AND id = ?2
         LIMIT 1",
        params![session_id, item_id],
        row_to_work_item_protection,
    )
    .optional()
    .map_err(DbError::from)
}

fn list_session_work_item_protections_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<BTreeMap<String, SessionWorkItemProtectionRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, pinned, human_protected, last_editor, ai_edit_allowed, last_human_edit_at
         FROM session_work_items
         WHERE session_id = ?1
         ORDER BY id ASC",
    )?;
    let mut out = BTreeMap::new();
    let rows = stmt.query_map([session_id], |row| {
        let id: String = row.get(0)?;
        let pinned: i64 = row.get(1)?;
        let human_protected: i64 = row.get(2)?;
        let last_editor: String = row.get(3)?;
        let ai_edit_allowed: i64 = row.get(4)?;
        let last_human_edit_at: Option<String> = row.get(5)?;
        Ok((
            id,
            SessionWorkItemProtectionRecord {
                pinned: pinned != 0,
                human_protected: human_protected != 0,
                last_editor,
                ai_edit_allowed: ai_edit_allowed != 0,
                last_human_edit_at,
            },
        ))
    })?;
    for row in rows {
        let (id, protection) = row?;
        out.insert(id, protection);
    }
    Ok(out)
}

fn optional_text_lossy(row: &rusqlite::Row<'_>, idx: usize) -> Option<String> {
    row.get_ref(idx)
        .ok()
        .and_then(|value| value.as_str().ok())
        .map(ToOwned::to_owned)
}

fn row_to_work_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionWorkItemRecord> {
    let depends_raw: Option<String> = row.get(6)?;
    let revision: i64 = row.get(10)?;
    let done_report_evidence = optional_text_lossy(row, 13);
    let done_report_at = optional_text_lossy(row, 14);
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

pub fn list_session_work_items_on_conn(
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
    session: &af_desk_db_core::models::SessionRecord,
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
    pinned: Option<bool>,
    human_protected: Option<bool>,
    ai_edit_allowed: Option<bool>,
    actor: WorkItemActor,
}

fn insert_protection_flags_for_fingerprint(
    value: &mut serde_json::Value,
    pinned: Option<bool>,
    human_protected: Option<bool>,
    ai_edit_allowed: Option<bool>,
) {
    if (pinned.is_some() || human_protected.is_some() || ai_edit_allowed.is_some())
        && let Some(map) = value.as_object_mut()
    {
        map.insert("pinned".to_string(), json!(pinned));
        map.insert("humanProtected".to_string(), json!(human_protected));
        map.insert("aiEditAllowed".to_string(), json!(ai_edit_allowed));
    }
}

impl ValidatedUpsertInput {
    fn fingerprint_json(&self) -> serde_json::Value {
        let mut fp = json!({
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
        });
        insert_protection_flags_for_fingerprint(
            &mut fp,
            self.pinned,
            self.human_protected,
            self.ai_edit_allowed,
        );
        fp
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
        pinned: input.pinned,
        human_protected: input.human_protected,
        ai_edit_allowed: input.ai_edit_allowed,
        actor: input.actor,
    })
}

fn upsert_session_work_item_on_tx(
    tx: &Connection,
    session: &af_desk_db_core::models::SessionRecord,
    validated: ValidatedUpsertInput,
    history_idempotency_key: Option<&str>,
) -> Result<UpsertSessionWorkItemOutcome, DbError> {
    let session_id = session.id.as_str();
    let now = now_iso();

    if let Some(ref item_id) = validated.requested_id
        && let Some(existing) = get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?
    {
        let existing_protection = get_work_item_protection_on_conn(tx, session_id, item_id)?
            .ok_or_else(|| DbError::NotFound {
                code: "work_item_not_found",
                message: format!("Work item '{item_id}' not found"),
            })?;
        let next_status = validated
            .requested_status
            .unwrap_or(existing.status.as_str());
        match validated.expected_revision {
            Some(expected_rev) if expected_rev == existing.revision => {}
            Some(expected_rev) => {
                return Err(DbError::Conflict {
                    code: ERR_WORK_ITEM_REVISION_CONFLICT,
                    message: format!(
                        "Stale work item edit for '{item_id}': expected revision {expected_rev}, current revision is {}",
                        existing.revision
                    ),
                });
            }
            None => {
                return Err(DbError::Conflict {
                    code: ERR_WORK_ITEM_REVISION_CONFLICT,
                    message: format!(
                        "Missing expectedRevision for existing work item '{item_id}': current revision is {}",
                        existing.revision
                    ),
                });
            }
        }
        if validated.actor == WorkItemActor::AgentMcp && existing.is_terminal() {
            return Err(DbError::Forbidden {
                code: ERR_MCP_TERMINAL_STATUS_LOCKED,
                message: "Agent MCP calls cannot reopen or mutate a terminal work item".to_string(),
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
        enforce_agent_protection_policy(
            validated.actor,
            &existing,
            &existing_protection,
            validated.expected_revision,
            next_status,
            validated.requested_evidence.as_deref(),
            &ProtectionOverrideInput {
                pinned: validated.pinned,
                human_protected: validated.human_protected,
                ai_edit_allowed: validated.ai_edit_allowed,
            },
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

        let content_changed = next_project_id != existing.project_id
            || next_origin_seq != existing.origin_turn_seq
            || validated.title != existing.title
            || next_assignee != existing.assignee
            || next_depends_on != existing.depends_on
            || next_constraint != existing.verbatim_constraint
            || next_status != existing.status
            || next_evidence != existing.evidence_ref
            || next_done_report != existing.done_report;
        let next_protection = existing_protection.for_update(
            validated.actor,
            validated.pinned,
            validated.human_protected,
            validated.ai_edit_allowed,
            content_changed,
            &now,
        )?;
        let protection_changed = next_protection.pinned != existing_protection.pinned
            || next_protection.human_protected != existing_protection.human_protected
            || next_protection.ai_edit_allowed != existing_protection.ai_edit_allowed;

        if !content_changed && !protection_changed {
            let seq = current_head_seq_on_conn(tx)?;
            return Ok(UpsertSessionWorkItemOutcome {
                item: existing,
                created: false,
                seq,
                deduplicated: true,
                protection: Some(existing_protection),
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
                 pinned = ?12,
                 human_protected = ?13,
                 last_editor = ?14,
                 ai_edit_allowed = ?15,
                 last_human_edit_at = ?16,
                 updated_at = ?17
             WHERE session_id = ?18 AND id = ?1",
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
                i64::from(next_protection.pinned),
                i64::from(next_protection.human_protected),
                next_protection.last_editor,
                i64::from(next_protection.ai_edit_allowed),
                next_protection.last_human_edit_at,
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
            protection: Some(next_protection),
        });
    }

    if validated.requested_id.is_some() {
        if validated.expected_revision != Some(0) {
            return Err(DbError::Conflict {
                code: ERR_WORK_ITEM_REVISION_CONFLICT,
                message: match validated.expected_revision {
                    Some(expected_rev) => format!(
                        "Stale work item edit: expected revision {expected_rev}, current revision is 0 (work item does not exist)"
                    ),
                    None => {
                        "Missing expectedRevision for caller-chosen work item create: expected 0"
                            .to_string()
                    }
                },
            });
        }
    } else if let Some(expected_rev) = validated.expected_revision
        && expected_rev != 0
    {
        return Err(DbError::Conflict {
            code: ERR_WORK_ITEM_REVISION_CONFLICT,
            message: format!(
                "Stale work item edit: expected revision {expected_rev}, current revision is 0 (work item does not exist)"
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
    let initial_protection = SessionWorkItemProtectionRecord::for_create(
        validated.actor,
        validated.pinned,
        validated.human_protected,
        validated.ai_edit_allowed,
        &now,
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
         (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, done_report_evidence, done_report_at, revision, pinned, human_protected, last_editor, ai_edit_allowed, last_human_edit_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL, 1, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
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
            i64::from(initial_protection.pinned),
            i64::from(initial_protection.human_protected),
            initial_protection.last_editor,
            i64::from(initial_protection.ai_edit_allowed),
            initial_protection.last_human_edit_at,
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
        protection: Some(initial_protection),
    })
}

fn get_work_item_protection_if_revision_matches_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
    expected_revision: i64,
) -> Result<Option<SessionWorkItemProtectionRecord>, DbError> {
    conn.query_row(
        "SELECT pinned, human_protected, last_editor, ai_edit_allowed, last_human_edit_at
         FROM session_work_items
         WHERE session_id = ?1 AND id = ?2 AND revision = ?3
         LIMIT 1",
        params![session_id, item_id, expected_revision],
        row_to_work_item_protection,
    )
    .optional()
    .map_err(DbError::from)
}

fn fill_missing_outcome_protection_on_tx(
    tx: &Connection,
    session_id: &str,
    item_id: &str,
    expected_revision: i64,
    slot: &mut Option<SessionWorkItemProtectionRecord>,
) -> Result<(), DbError> {
    if slot.is_none() {
        *slot = get_work_item_protection_if_revision_matches_on_conn(
            tx,
            session_id,
            item_id,
            expected_revision,
        )?;
    }
    Ok(())
}

fn fill_missing_batch_protections_on_tx(
    tx: &Connection,
    session_id: &str,
    batch: &mut BatchUpsertSessionWorkItemsOutcome,
) -> Result<(), DbError> {
    for outcome in &mut batch.outcomes {
        if let Some(existing) = batch.protections.get(&outcome.item.id) {
            if outcome.protection.is_none() {
                outcome.protection = Some(existing.clone());
            }
            continue;
        }
        fill_missing_outcome_protection_on_tx(
            tx,
            session_id,
            &outcome.item.id,
            outcome.item.revision,
            &mut outcome.protection,
        )?;
        if let Some(ref prot) = outcome.protection {
            batch
                .protections
                .insert(outcome.item.id.clone(), prot.clone());
        }
    }
    Ok(())
}

fn upsert_with_receipt_on_tx(
    tx: &Connection,
    session_id: &str,
    validated: ValidatedUpsertInput,
    fingerprint: &str,
) -> Result<UpsertSessionWorkItemOutcome, DbError> {
    let session = get_session_on_conn(tx, session_id)?;
    ensure_session_writable_for_work_items(tx, &session)?;
    let actor = validated.actor;
    let idempotency_key = validated.idempotency_key.clone();
    if let Some(ref key) = idempotency_key
        && let Some(mut cached) = lookup_mutation_receipt_on_tx::<UpsertSessionWorkItemOutcome>(
            tx,
            session_id,
            key,
            "upsert",
            actor,
            fingerprint,
        )?
    {
        cached.deduplicated = true;
        fill_missing_outcome_protection_on_tx(
            tx,
            session_id,
            &cached.item.id,
            cached.item.revision,
            &mut cached.protection,
        )?;
        return Ok(cached);
    }
    let outcome =
        upsert_session_work_item_on_tx(tx, &session, validated, idempotency_key.as_deref())?;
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
                request_fingerprint: fingerprint,
                response: &outcome,
                seq: outcome.seq,
                created_at: &now,
            },
        )?;
    }
    Ok(outcome)
}

fn batch_upsert_with_receipt_on_tx(
    tx: &Connection,
    session_id: &str,
    validated_items: Vec<ValidatedUpsertInput>,
    norm_batch_key: Option<&str>,
    batch_actor: WorkItemActor,
    fingerprint: &str,
) -> Result<BatchUpsertSessionWorkItemsOutcome, DbError> {
    let session = get_session_on_conn(tx, session_id)?;
    ensure_session_writable_for_work_items(tx, &session)?;
    if let Some(key) = norm_batch_key
        && let Some(mut cached) = lookup_mutation_receipt_on_tx::<BatchUpsertSessionWorkItemsOutcome>(
            tx,
            session_id,
            key,
            "batch_upsert",
            batch_actor,
            fingerprint,
        )?
    {
        cached.deduplicated = true;
        for item_outcome in &mut cached.outcomes {
            item_outcome.deduplicated = true;
        }
        fill_missing_batch_protections_on_tx(tx, session_id, &mut cached)?;
        return Ok(cached);
    }
    let mut outcomes = Vec::with_capacity(validated_items.len());
    let mut mutated_ids = Vec::with_capacity(validated_items.len());
    let mut protections = BTreeMap::new();
    for item in validated_items {
        let outcome = upsert_session_work_item_on_tx(tx, &session, item, norm_batch_key)?;
        if let Some(ref prot) = outcome.protection {
            protections.insert(outcome.item.id.clone(), prot.clone());
        }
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
        protections,
    };
    if let Some(key) = norm_batch_key {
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
                request_fingerprint: fingerprint,
                response: &result,
                seq: last_seq,
                created_at: &now,
            },
        )?;
    }
    Ok(result)
}

struct PreparedTransitionInput {
    requested_status: Option<&'static str>,
    requested_title: Option<String>,
    provided_assignee: Option<Option<String>>,
    provided_depends_on: Option<Vec<String>>,
    provided_evidence: Option<Option<String>>,
    provided_done_evidence: Option<String>,
    provided_constraint: Option<Option<String>>,
    expected_revision: Option<i64>,
    idempotency_key: Option<String>,
    allow_reopen: Option<bool>,
    pinned: Option<bool>,
    human_protected: Option<bool>,
    ai_edit_allowed: Option<bool>,
    actor: WorkItemActor,
    fingerprint: String,
}

fn prepare_transition_input(
    item_id: &str,
    input: TransitionSessionWorkItemInput,
) -> Result<PreparedTransitionInput, DbError> {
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
                    message: "doneEvidence is only accepted on agent MCP transitions".to_string(),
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
    let mut fp = json!({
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
        fp["doneEvidence"] = json!(evidence);
    }
    insert_protection_flags_for_fingerprint(
        &mut fp,
        input.pinned,
        input.human_protected,
        input.ai_edit_allowed,
    );
    let fingerprint = sha256_hex(fp.to_string().as_bytes());
    Ok(PreparedTransitionInput {
        requested_status,
        requested_title,
        provided_assignee,
        provided_depends_on,
        provided_evidence,
        provided_done_evidence,
        provided_constraint,
        expected_revision,
        idempotency_key,
        allow_reopen: input.allow_reopen,
        pinned: input.pinned,
        human_protected: input.human_protected,
        ai_edit_allowed: input.ai_edit_allowed,
        actor: input.actor,
        fingerprint,
    })
}

fn transition_with_receipt_on_tx(
    tx: &Connection,
    session_id: &str,
    item_id: &str,
    prepared: PreparedTransitionInput,
) -> Result<TransitionSessionWorkItemOutcome, DbError> {
    let session = get_session_on_conn(tx, session_id)?;
    ensure_session_writable_for_work_items(tx, &session)?;
    if let Some(ref key) = prepared.idempotency_key
        && let Some(mut cached) = lookup_mutation_receipt_on_tx::<TransitionSessionWorkItemOutcome>(
            tx,
            session_id,
            key,
            "transition",
            prepared.actor,
            &prepared.fingerprint,
        )?
    {
        cached.deduplicated = true;
        fill_missing_outcome_protection_on_tx(
            tx,
            session_id,
            &cached.item.id,
            cached.item.revision,
            &mut cached.protection,
        )?;
        return Ok(cached);
    }
    let existing =
        get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?.ok_or_else(|| {
            DbError::NotFound {
                code: "work_item_not_found",
                message: format!("Work item '{item_id}' not found in session '{session_id}'"),
            }
        })?;
    let existing_protection = get_work_item_protection_on_conn(tx, session_id, item_id)?
        .ok_or_else(|| DbError::NotFound {
            code: "work_item_not_found",
            message: format!("Work item '{item_id}' not found in session '{session_id}'"),
        })?;

    let next_status = prepared
        .requested_status
        .unwrap_or(existing.status.as_str());
    match prepared.expected_revision {
        Some(expected_rev) if expected_rev == existing.revision => {}
        Some(expected_rev) => {
            return Err(DbError::Conflict {
                code: ERR_WORK_ITEM_REVISION_CONFLICT,
                message: format!(
                    "Stale work item transition for '{item_id}': expected revision {expected_rev}, current revision is {}",
                    existing.revision
                ),
            });
        }
        None => {
            return Err(DbError::Conflict {
                code: ERR_WORK_ITEM_REVISION_CONFLICT,
                message: format!(
                    "Missing expectedRevision for work item transition '{item_id}': current revision is {}",
                    existing.revision
                ),
            });
        }
    }
    if prepared.actor == WorkItemActor::AgentMcp && existing.is_terminal() {
        return Err(DbError::Forbidden {
            code: ERR_MCP_TERMINAL_STATUS_LOCKED,
            message: "Agent MCP calls cannot reopen or mutate a terminal work item".to_string(),
        });
    }
    if existing.is_terminal()
        && !is_terminal_status(next_status)
        && prepared.allow_reopen == Some(false)
    {
        return Err(DbError::Conflict {
            code: ERR_WORK_ITEM_TERMINAL_REVIVAL_BLOCKED,
            message: format!(
                "Work item '{item_id}' is already terminal ('{}') and reopen is disallowed",
                existing.status
            ),
        });
    }
    let raw_provided_evidence = prepared
        .provided_evidence
        .as_ref()
        .and_then(|opt| opt.as_deref());
    enforce_actor_status_and_evidence_policy(prepared.actor, next_status, raw_provided_evidence)?;
    enforce_agent_protection_policy(
        prepared.actor,
        &existing,
        &existing_protection,
        prepared.expected_revision,
        next_status,
        raw_provided_evidence,
        &ProtectionOverrideInput {
            pinned: prepared.pinned,
            human_protected: prepared.human_protected,
            ai_edit_allowed: prepared.ai_edit_allowed,
        },
    )?;
    if let Some(ref done_ev) = prepared.provided_done_evidence {
        enforce_actor_status_and_evidence_policy(
            prepared.actor,
            next_status,
            Some(done_ev.as_str()),
        )?;
        if next_status != WORK_ITEM_STATUS_IN_PROGRESS {
            return Err(DbError::InvalidInput {
                code: "invalid_work_item_evidence",
                message: "doneEvidence is only allowed when status is in_progress".to_string(),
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
    let next_evidence = resolve_next_evidence(
        Some(&existing),
        next_status,
        prepared.provided_evidence.clone(),
    )?;

    let next_title = prepared
        .requested_title
        .clone()
        .unwrap_or_else(|| existing.title.clone());
    let next_assignee = match &prepared.provided_assignee {
        Some(explicit) => explicit.clone(),
        None => existing.assignee.clone(),
    };
    let next_depends_on = match &prepared.provided_depends_on {
        Some(explicit) => explicit.clone(),
        None => existing.depends_on.clone(),
    };
    let next_constraint = match &prepared.provided_constraint {
        Some(explicit) => {
            if prepared.actor == WorkItemActor::AgentMcp
                && *explicit != existing.verbatim_constraint
            {
                return Err(DbError::Forbidden {
                    code: ERR_MCP_CONSTRAINT_IMMUTABLE,
                    message:
                        "Agent MCP calls cannot modify an existing work item's verbatimConstraint"
                            .to_string(),
                });
            }
            explicit.clone()
        }
        None => existing.verbatim_constraint.clone(),
    };

    let now = now_iso();
    let next_done_report = match prepared.provided_done_evidence.as_ref() {
        Some(evidence) => Some(SessionWorkItemDoneReport {
            evidence: evidence.clone(),
            reported_at: now.clone(),
        }),
        None if prepared.actor == WorkItemActor::UserHost
            && prepared.requested_status.is_none()
            && next_title == existing.title =>
        {
            existing.done_report.clone()
        }
        None => None,
    };
    let content_changed = next_title != existing.title
        || next_assignee != existing.assignee
        || next_depends_on != existing.depends_on
        || next_constraint != existing.verbatim_constraint
        || next_status != existing.status
        || next_evidence != existing.evidence_ref
        || next_done_report != existing.done_report;
    let next_protection = existing_protection.for_update(
        prepared.actor,
        prepared.pinned,
        prepared.human_protected,
        prepared.ai_edit_allowed,
        content_changed,
        &now,
    )?;
    let protection_changed = next_protection.pinned != existing_protection.pinned
        || next_protection.human_protected != existing_protection.human_protected
        || next_protection.ai_edit_allowed != existing_protection.ai_edit_allowed;

    if !content_changed && !protection_changed {
        let seq = current_head_seq_on_conn(tx)?;
        let outcome = TransitionSessionWorkItemOutcome {
            item: existing,
            seq,
            deduplicated: true,
            protection: Some(existing_protection),
        };
        if let Some(ref key) = prepared.idempotency_key {
            store_mutation_receipt_on_tx(
                tx,
                MutationReceiptRecord {
                    session_id,
                    idempotency_key: key,
                    operation: "transition",
                    actor: prepared.actor,
                    request_fingerprint: &prepared.fingerprint,
                    response: &outcome,
                    seq,
                    created_at: &now,
                },
            )?;
        }
        return Ok(outcome);
    }

    let next_depends_json = encode_depends_on_json(&next_depends_on);
    let next_done_report_evidence = next_done_report.as_ref().map(|r| r.evidence.as_str());
    let next_done_report_at = next_done_report.as_ref().map(|r| r.reported_at.as_str());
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
             pinned = ?10,
             human_protected = ?11,
             last_editor = ?12,
             ai_edit_allowed = ?13,
             last_human_edit_at = ?14,
             updated_at = ?15
         WHERE session_id = ?16 AND id = ?1",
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
            i64::from(next_protection.pinned),
            i64::from(next_protection.human_protected),
            next_protection.last_editor,
            i64::from(next_protection.ai_edit_allowed),
            next_protection.last_human_edit_at,
            now,
            session_id,
        ],
    )?;
    validate_session_dependencies_on_tx(tx, session_id, &[item_id.to_string()])?;
    let updated =
        get_work_item_by_session_and_id_on_conn(tx, session_id, item_id)?.ok_or_else(|| {
            DbError::NotFound {
                code: "work_item_not_found",
                message: format!("Work item '{item_id}' not found"),
            }
        })?;
    insert_work_item_history_on_tx(
        tx,
        &updated,
        "transitioned",
        prepared.actor,
        Some(existing.status.as_str()),
        prepared.idempotency_key.as_deref(),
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
        protection: Some(next_protection),
    };
    if let Some(ref key) = prepared.idempotency_key {
        store_mutation_receipt_on_tx(
            tx,
            MutationReceiptRecord {
                session_id,
                idempotency_key: key,
                operation: "transition",
                actor: prepared.actor,
                request_fingerprint: &prepared.fingerprint,
                response: &outcome,
                seq,
                created_at: &now,
            },
        )?;
    }
    Ok(outcome)
}

fn prepare_batch_upsert(
    inputs: Vec<UpsertSessionWorkItemInput>,
    batch_idempotency_key: Option<&str>,
) -> Result<
    (
        Vec<ValidatedUpsertInput>,
        Option<String>,
        WorkItemActor,
        String,
    ),
    DbError,
> {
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
    Ok((validated_items, norm_batch_key, batch_actor, fingerprint))
}

impl SessionsDb<'_> {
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

    pub fn list_session_work_items_with_protections(
        &self,
        session_id: &str,
    ) -> Result<(Vec<SessionWorkItemRecord>, WorkItemProtectionsMap), DbError> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let _ = get_session_on_conn(&tx, session_id)?;
            let items = list_session_work_items_on_conn(&tx, session_id)?;
            let protections = list_session_work_item_protections_on_conn(&tx, session_id)?;
            Ok((items, protections))
        })
    }

    pub fn get_session_work_item_detail_with_history(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<
        (
            SessionWorkItemRecord,
            SessionWorkItemProtectionRecord,
            Vec<SessionWorkItemHistoryEntry>,
        ),
        DbError,
    > {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let _ = get_session_on_conn(&tx, session_id)?;
            let item = get_work_item_by_session_and_id_on_conn(&tx, session_id, item_id)?
                .ok_or_else(|| DbError::NotFound {
                    code: "work_item_not_found",
                    message: format!("Work item '{item_id}' not found in session '{session_id}'"),
                })?;
            let protection = get_work_item_protection_on_conn(&tx, session_id, item_id)?
                .ok_or_else(|| DbError::NotFound {
                    code: "work_item_not_found",
                    message: format!("Work item '{item_id}' not found in session '{session_id}'"),
                })?;
            let history = list_session_work_item_history_on_conn(&tx, session_id, Some(item_id))?;
            Ok((item, protection, history))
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
        let fingerprint = sha256_hex(validated.fingerprint_json().to_string().as_bytes());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                upsert_with_receipt_on_tx(tx, session_id, validated, &fingerprint)
            })
        })
    }

    pub fn upsert_session_work_item_with_list(
        &self,
        session_id: &str,
        input: UpsertSessionWorkItemInput,
    ) -> Result<WorkItemOutcomeWithList<UpsertSessionWorkItemOutcome>, DbError> {
        let validated = validate_upsert_input(input)?;
        let fingerprint = sha256_hex(validated.fingerprint_json().to_string().as_bytes());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let outcome = upsert_with_receipt_on_tx(tx, session_id, validated, &fingerprint)?;
                let work_items = list_session_work_items_on_conn(tx, session_id)?;
                let protections = list_session_work_item_protections_on_conn(tx, session_id)?;
                Ok((outcome, work_items, protections))
            })
        })
    }

    /// Atomically creates or updates a batch of session work items with optional batch-level idempotency deduplication.
    pub fn upsert_session_work_items_batch_with_idempotency(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
        batch_idempotency_key: Option<&str>,
    ) -> Result<BatchUpsertSessionWorkItemsOutcome, DbError> {
        let (validated_items, norm_batch_key, batch_actor, fingerprint) =
            prepare_batch_upsert(inputs, batch_idempotency_key)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                batch_upsert_with_receipt_on_tx(
                    tx,
                    session_id,
                    validated_items,
                    norm_batch_key.as_deref(),
                    batch_actor,
                    &fingerprint,
                )
            })
        })
    }

    pub fn upsert_session_work_items_batch_with_list(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
        batch_idempotency_key: Option<&str>,
    ) -> Result<WorkItemOutcomeWithList<BatchUpsertSessionWorkItemsOutcome>, DbError> {
        let (validated_items, norm_batch_key, batch_actor, fingerprint) =
            prepare_batch_upsert(inputs, batch_idempotency_key)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let batch = batch_upsert_with_receipt_on_tx(
                    tx,
                    session_id,
                    validated_items,
                    norm_batch_key.as_deref(),
                    batch_actor,
                    &fingerprint,
                )?;
                let work_items = list_session_work_items_on_conn(tx, session_id)?;
                let protections = list_session_work_item_protections_on_conn(tx, session_id)?;
                Ok((batch, work_items, protections))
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
        let prepared = prepare_transition_input(item_id, input)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                transition_with_receipt_on_tx(tx, session_id, item_id, prepared)
            })
        })
    }

    pub fn transition_session_work_item_with_list(
        &self,
        session_id: &str,
        item_id: &str,
        input: TransitionSessionWorkItemInput,
    ) -> Result<WorkItemOutcomeWithList<TransitionSessionWorkItemOutcome>, DbError> {
        let prepared = prepare_transition_input(item_id, input)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let outcome = transition_with_receipt_on_tx(tx, session_id, item_id, prepared)?;
                let work_items = list_session_work_items_on_conn(tx, session_id)?;
                let protections = list_session_work_item_protections_on_conn(tx, session_id)?;
                Ok((outcome, work_items, protections))
            })
        })
    }
}
