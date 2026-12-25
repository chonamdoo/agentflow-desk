pub mod conflicts;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::limit_resume::{
    LimitFailure, LimitResumeReason, USAGE_LIMIT_CODE, clear_limit_resume_on_conn,
    close_limit_resume_on_conn, record_limit_resume_on_conn, take_limit_resume_on_conn,
};
use crate::migrate::{DbError, DeskDb};
use crate::models::{
    InboxItemRecord, QueuedMessageRecord, SessionRecord, SessionWireRole,
    serialize_session_record_value,
};
use crate::read::{
    extract_item_search_text, extract_item_search_text_from_raw, get_inbox_item_on_conn,
    get_session_on_conn,
};
use crate::role_sessions::open_role_session_ids_newest_first;
use crate::settings::{is_known_provider_id, is_registered_provider_id, normalize_provider_id};
use crate::tool_call_items::cancel_open_tool_calls_on_conn;
use crate::worktree_claims::{
    CreatedWorktree, SessionWorktreeBinding, ensure_paths_not_retiring,
    ensure_session_worktree_available_on_conn, record_worktree_identity_on_conn,
    worktree_was_replaced_on_conn,
};
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};
use crate::write_usage::UsageInitiatorKind;

type StaleWorktreeRow = (String, Option<String>, String, String, Option<String>);

const MAX_RECORDED_PROVIDER_TURN_IDS: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCompactionCounts {
    #[serde(default)]
    pub auto_compact_count: u64,
    #[serde(default)]
    pub manual_compact_count: u64,
    #[serde(default)]
    pub desk_compact_count: u64,
    #[serde(default)]
    pub provider_compact_count: u64,
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub idle_compact_count: u64,
    #[serde(default)]
    pub has_unrecorded_history: bool,
    #[serde(default)]
    pub last_through_seq: Option<i64>,
    #[serde(default)]
    pub recorded_provider_turn_ids: Vec<String>,
    #[serde(default)]
    pub last_reason: Option<String>,
    #[serde(default)]
    pub last_threshold_owner: Option<String>,
    #[serde(default)]
    pub last_threshold_tokens: Option<i64>,
    #[serde(default)]
    pub last_context_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub manual_handoff_pending: bool,
}

const fn is_zero_count(count: &u64) -> bool {
    *count == 0
}

pub(crate) fn bot_conv_compact_counts_key(bot_id: &str, conversation_id: &str) -> String {
    format!(
        "bot_conv_compact_counts:{}:{}",
        bot_id.trim(),
        conversation_id.trim()
    )
}

pub(crate) fn bot_routine_compact_counts_key(bot_id: &str, conversation_id: &str) -> String {
    format!(
        "bot_routine_compact_counts:{}:{}",
        bot_id.trim(),
        conversation_id.trim()
    )
}

pub(crate) fn table_exists_on_conn(conn: &Connection, table: &str) -> Result<bool, DbError> {
    let hit: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |r| r.get(0),
    )?;
    Ok(hit)
}

pub(crate) fn canonical_bot_id_on_conn(conn: &Connection, bot_id: &str) -> Result<String, DbError> {
    let trimmed = bot_id.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if !table_exists_on_conn(conn, "bots")? {
        return Ok(trimmed.to_string());
    }
    let found: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 ORDER BY bot_id = ?1 DESC LIMIT 1",
            [trimmed],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or_else(|| trimmed.to_string()))
}

pub(crate) fn read_compaction_counts_by_key_on_conn(
    conn: &Connection,
    key: &str,
) -> Result<SessionCompactionCounts, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| serde_json::from_str::<SessionCompactionCounts>(&s).ok())
        .unwrap_or_default())
}

pub(crate) fn write_compaction_counts_by_key_on_conn(
    tx: &Connection,
    key: &str,
    counts: &SessionCompactionCounts,
    now_ms: i64,
) -> Result<(), DbError> {
    let encoded = serde_json::to_string(counts)?;
    tx.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, encoded, now_ms],
    )?;
    Ok(())
}

pub(crate) fn read_session_compaction_counts_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<SessionCompactionCounts, DbError> {
    let key = format!("session_compact_counts:{}", session_id.trim());
    read_compaction_counts_by_key_on_conn(conn, &key)
}

fn is_manual_compact_noop_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    let row: Option<(Option<String>, String, Option<String>)> = conn
        .query_row(
            "SELECT resume_token, status, archived_at FROM sessions WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((resume_token, status, archived_at)) = row else {
        return Ok(false);
    };
    if archived_at.is_some() || status == "archived" {
        return Ok(false);
    }
    if resume_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return Ok(false);
    }
    Ok(read_session_compaction_counts_on_conn(conn, session_id)?.manual_handoff_pending)
}

fn push_recorded_provider_turn_id(counts: &mut SessionCompactionCounts, turn_id: &str) -> bool {
    let trimmed = turn_id.trim();
    if trimmed.is_empty() {
        return true;
    }
    if counts
        .recorded_provider_turn_ids
        .iter()
        .any(|existing| existing == trimmed)
    {
        return false;
    }
    counts.recorded_provider_turn_ids.push(trimmed.to_string());
    if counts.recorded_provider_turn_ids.len() > MAX_RECORDED_PROVIDER_TURN_IDS {
        let excess = counts.recorded_provider_turn_ids.len() - MAX_RECORDED_PROVIDER_TURN_IDS;
        counts.recorded_provider_turn_ids.drain(0..excess);
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionModeKind {
    Code,
    General,
    Ideation,
    Doc,
}

impl SessionModeKind {
    pub const ALL: [Self; 4] = [Self::Code, Self::General, Self::Ideation, Self::Doc];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "code" => Some(Self::Code),
            "general" => Some(Self::General),
            "ideation" => Some(Self::Ideation),
            "doc" => Some(Self::Doc),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::General => "general",
            Self::Ideation => "ideation",
            Self::Doc => "doc",
        }
    }

    pub const fn is_everyday(self) -> bool {
        matches!(self, Self::General | Self::Ideation | Self::Doc)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EverydayLens {
    FreeBrainstorm,
    DevilsAdvocate,
    Decision2x2,
    WritingPlanning,
    LifeCareerOps,
}

impl EverydayLens {
    pub const ALL: [Self; 5] = [
        Self::FreeBrainstorm,
        Self::DevilsAdvocate,
        Self::Decision2x2,
        Self::WritingPlanning,
        Self::LifeCareerOps,
    ];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "free_brainstorm" => Some(Self::FreeBrainstorm),
            "devils_advocate" => Some(Self::DevilsAdvocate),
            "decision_2x2" => Some(Self::Decision2x2),
            "writing_planning" => Some(Self::WritingPlanning),
            "life_career_ops" => Some(Self::LifeCareerOps),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::FreeBrainstorm => "free_brainstorm",
            Self::DevilsAdvocate => "devils_advocate",
            Self::Decision2x2 => "decision_2x2",
            Self::WritingPlanning => "writing_planning",
            Self::LifeCareerOps => "life_career_ops",
        }
    }
}

fn raw_session_mode_value<'a>(
    input: &'a Value,
    raw_start_meta: Option<&'a Value>,
) -> Option<&'a Value> {
    input
        .get("sessionMode")
        .or_else(|| input.get("session_mode"))
        .or_else(|| {
            raw_start_meta.and_then(|m| {
                m.get("sessionMode")
                    .or_else(|| m.get("session_mode"))
                    .or_else(|| {
                        m.get("meta").and_then(|inner| {
                            inner
                                .get("sessionMode")
                                .or_else(|| inner.get("session_mode"))
                        })
                    })
            })
        })
}

fn raw_everyday_lens_value<'a>(
    input: &'a Value,
    raw_start_meta: Option<&'a Value>,
) -> Option<&'a Value> {
    input.get("lens").or_else(|| {
        raw_start_meta.and_then(|m| {
            m.get("lens")
                .or_else(|| m.get("meta").and_then(|inner| inner.get("lens")))
        })
    })
}

fn parse_create_session_mode(
    input: &Value,
    raw_start_meta: Option<&Value>,
) -> Result<Option<SessionModeKind>, DbError> {
    match raw_session_mode_value(input, raw_start_meta) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            SessionModeKind::from_wire_str(raw)
                .map(Some)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_session_mode",
                    message: format!("Unknown sessionMode: {}", raw.trim()),
                })
        }
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_session_mode",
            message: "Field 'sessionMode' must be a string".to_string(),
        }),
    }
}

fn parse_create_everyday_lens(
    input: &Value,
    raw_start_meta: Option<&Value>,
) -> Result<Option<EverydayLens>, DbError> {
    match raw_everyday_lens_value(input, raw_start_meta) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            EverydayLens::from_wire_str(raw)
                .map(Some)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_lens",
                    message: format!("Unknown everyday lens: {}", raw.trim()),
                })
        }
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_lens",
            message: "Field 'lens' must be a string or null".to_string(),
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenBusyMode {
    Queue,
    Reject,
    Steer,
    Interrupt,
}

impl WhenBusyMode {
    pub const ALL: [Self; 4] = [Self::Queue, Self::Reject, Self::Steer, Self::Interrupt];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw {
            "queue" => Some(Self::Queue),
            "reject" => Some(Self::Reject),
            "steer" => Some(Self::Steer),
            "interrupt" => Some(Self::Interrupt),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Reject => "reject",
            Self::Steer => "steer",
            Self::Interrupt => "interrupt",
        }
    }
}

fn upsert_item_search_text_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
    text: &str,
) -> Result<(), DbError> {
    if text.is_empty() {
        conn.execute(
            "DELETE FROM item_search WHERE session_id = ?1 AND item_id = ?2",
            params![session_id, item_id],
        )?;
        return Ok(());
    }
    let existing_id: Option<i64> = conn
        .query_row(
            "SELECT id FROM item_search WHERE session_id = ?1 AND item_id = ?2 LIMIT 1",
            params![session_id, item_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing_id {
        conn.execute(
            "UPDATE item_search SET text = ?2 WHERE id = ?1 AND text IS NOT ?2",
            params![id, text],
        )?;
        return Ok(());
    }
    let item_rowid: Option<i64> = conn
        .query_row(
            "SELECT rowid FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session_id, item_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(rowid) = item_rowid else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO item_search (id, session_id, item_id, text) \
         SELECT CASE WHEN EXISTS (SELECT 1 FROM item_search WHERE id = ?1) \
                     THEN (SELECT COALESCE(MAX(id), 0) + 1 FROM item_search) \
                     ELSE ?1 END, \
                ?2, ?3, ?4",
        params![rowid, session_id, item_id, text],
    )?;
    Ok(())
}

fn upsert_item_search_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
    kind: &str,
    item: &Value,
) -> Result<(), DbError> {
    let text = extract_item_search_text(kind, item);
    upsert_item_search_text_on_conn(conn, session_id, item_id, &text)
}

pub fn sync_item_search_by_id_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
) -> Result<(), DbError> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT kind, data FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session_id, item_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((kind, raw_data)) = row else {
        conn.execute(
            "DELETE FROM item_search WHERE session_id = ?1 AND item_id = ?2",
            params![session_id, item_id],
        )?;
        return Ok(());
    };
    let text = extract_item_search_text_from_raw(&kind, &raw_data);
    upsert_item_search_text_on_conn(conn, session_id, item_id, &text)
}

pub struct RegisterArtifactParams<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub name: &'a str,
    pub media_type: &'a str,
    pub rel_path: &'a str,
    pub size_bytes: i64,
    pub sha256: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
}

pub(crate) fn register_artifact_on_conn(
    conn: &Connection,
    input: &RegisterArtifactParams<'_>,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO artifacts \
         (id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, NULL, ?10)",
        params![
            input.id, input.kind, input.name, input.media_type, input.rel_path,
            input.size_bytes, input.sha256, input.project_id, input.session_id, now_iso(),
        ],
    )?;
    Ok(())
}

fn stamp_genui_block_ids(mut entry: Value, item_id: &str) -> Value {
    let fence_index = entry.get("fenceIndex").and_then(Value::as_u64).unwrap_or(0);
    let block_id = format!("{item_id}:{fence_index}");
    if let Some(surface) = entry.get_mut("a2ui").and_then(Value::as_object_mut) {
        surface.insert("surfaceId".to_string(), Value::String(block_id.clone()));
    }
    entry["blockId"] = Value::String(block_id);
    entry
}

pub type QueuedSessionTurnWithAttachments = (String, String, String, Vec<Value>);

pub struct CompleteSessionTurnParams<'a> {
    pub session_id: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub assistant_text: &'a str,
    pub resume_token: Option<&'a str>,
    pub file_evidence: Option<Value>,
    pub genui_blocks: Vec<Value>,
    pub expected_provider: Option<&'a str>,
    pub expected_account_id: Option<Option<&'a str>>,
}

pub struct FailSessionTurnParams<'a> {
    pub session_id: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub error_code: &'a str,
    pub error_message: &'a str,
    pub file_evidence: Option<Value>,
    pub limit: LimitFailure,
}

/// Returns `true` when a turn failure code indicates the provider thread may be mid-loop, poisoned, or unresumable and its `resume_token` must be rotated.
pub fn is_resume_poisoning_failure_code(error_code: Option<&str>) -> bool {
    matches!(
        error_code.map(str::trim),
        Some(
            "turn_timeout"
                | "cli_missing_result"
                | "cli_wait_failed"
                | "cli_startup_timeout"
                | "session_not_found"
                | "context_full"
        )
    )
}

pub fn is_retryable_failure_code(error_code: &str) -> bool {
    !matches!(
        error_code.trim(),
        "auth_required"
            | "usage_limit_reached"
            | "aborted"
            | "endpoint_host_not_allowed"
            | "unsupported_model"
            | "unsupported_provider"
            | "provider_disabled"
            | "model_not_allowed"
            | "protected_path"
            | "account_unavailable"
            | "credential_forwarding_forbidden"
            | "completion_spoofing_forbidden"
            | "permission_escalation_denied"
            | "provider_contract_unsupported"
    )
}

pub(crate) fn normalize_worktree_path_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.trim_end_matches(['/', '\\']);
    if stripped.is_empty() {
        Some("/".to_string())
    } else {
        Some(stripped.to_string())
    }
}

fn worktree_path_matches_with_symlink_aliases(
    candidate: &str,
    norm_target: &str,
    target_canon: Option<&std::path::Path>,
    target_basename: Option<&std::ffi::OsStr>,
) -> bool {
    let Some(kc) = normalize_worktree_path_key(candidate) else {
        return false;
    };
    if kc == norm_target {
        return true;
    }
    let Some(canon_target) = target_canon else {
        return false;
    };
    let candidate_path = std::path::Path::new(&kc);
    if target_basename.is_some()
        && candidate_path.file_name() != target_basename
        && !candidate_path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    {
        return false;
    }
    std::fs::canonicalize(candidate_path).is_ok_and(|cc| cc == canon_target)
}

fn worktree_path_matches_precomputed(
    candidate: &str,
    norm_target: &str,
    target_canon: Option<&std::path::Path>,
    target_basename: Option<&std::ffi::OsStr>,
) -> bool {
    let Some(kc) = normalize_worktree_path_key(candidate) else {
        return false;
    };
    if kc == norm_target {
        return true;
    }
    let Some(canon_target) = target_canon else {
        return false;
    };
    if target_basename.is_some() && std::path::Path::new(&kc).file_name() != target_basename {
        return false;
    }
    std::fs::canonicalize(&kc).is_ok_and(|cc| cc == canon_target)
}

fn normalize_lexical_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            std::path::Component::Prefix(p) => out.push(p.as_os_str()),
            std::path::Component::RootDir => out.push(comp.as_os_str()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() && !out.is_absolute() {
                    out.push(comp.as_os_str());
                }
            }
            std::path::Component::Normal(seg) => out.push(seg),
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

pub(crate) fn resolve_existing_prefix_canonical(path: &Path) -> Option<PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Some(canon);
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(canon) = std::fs::canonicalize(cur) {
            let mut out = canon;
            for seg in tail.into_iter().rev() {
                out.push(seg);
            }
            return Some(out);
        }
        let name = cur.file_name()?;
        tail.push(name.to_os_string());
        cur = cur.parent()?;
    }
}

pub(crate) fn project_path_covers_cwd(base: &str, candidate: &str) -> bool {
    let (Some(lex_base), Some(lex_candidate)) = (
        normalize_lexical_path(base),
        normalize_lexical_path(candidate),
    ) else {
        return false;
    };
    if lex_candidate == lex_base || lex_candidate.starts_with(&lex_base) {
        return true;
    }
    match (
        resolve_existing_prefix_canonical(&lex_base),
        resolve_existing_prefix_canonical(&lex_candidate),
    ) {
        (Some(canon_base), Some(canon_candidate)) => {
            canon_candidate == canon_base || canon_candidate.starts_with(&canon_base)
        }
        _ => false,
    }
}

impl DeskDb {
    pub fn project_id_covering_path(&self, candidate: &str) -> Result<Option<String>, DbError> {
        let folders = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, path FROM projects \
                 UNION SELECT project_id, worktree_path FROM sessions \
                 WHERE project_id IS NOT NULL AND worktree_path IS NOT NULL",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        Ok(folders
            .into_iter()
            .filter(|(_, folder)| project_path_covers_cwd(folder, candidate))
            .max_by_key(|(_, folder)| Path::new(folder).components().count())
            .map(|(project_id, _)| project_id))
    }
}

pub(crate) fn worktree_paths_match(a: &str, b: &str) -> bool {
    let (Some(ka), Some(kb)) = (
        normalize_worktree_path_key(a),
        normalize_worktree_path_key(b),
    ) else {
        return false;
    };
    if ka == kb {
        return true;
    }
    match (std::fs::canonicalize(&ka), std::fs::canonicalize(&kb)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn has_parent_dir_component(path: &std::path::Path) -> bool {
    path.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

fn resolve_subdir_within_worktree(wt: &str, candidate_cwd: &str) -> Option<String> {
    let cwd_path = std::path::Path::new(candidate_cwd);
    if !cwd_path.is_absolute() || has_parent_dir_component(cwd_path) {
        return None;
    }
    let canon_wt = std::fs::canonicalize(wt).ok()?;
    let canon_cwd = std::fs::canonicalize(cwd_path).ok()?;
    if !canon_cwd.is_dir() || canon_cwd == canon_wt {
        return None;
    }
    let rel = canon_cwd.strip_prefix(&canon_wt).ok()?;
    let rel_count = rel
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count();
    if rel_count == 0 {
        return None;
    }
    let norm_comps: Vec<std::path::Component<'_>> = cwd_path
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    if norm_comps.len() <= rel_count {
        return None;
    }
    let split_idx = norm_comps.len() - rel_count;
    let mut cwd_root = std::path::PathBuf::new();
    for comp in &norm_comps[..split_idx] {
        cwd_root.push(comp.as_os_str());
    }
    if std::fs::canonicalize(&cwd_root).ok().as_ref() != Some(&canon_wt) {
        return None;
    }
    let mut cur = cwd_root;
    for comp in &norm_comps[split_idx..] {
        let std::path::Component::Normal(seg) = comp else {
            return None;
        };
        cur.push(seg);
        let meta = std::fs::symlink_metadata(&cur).ok()?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return None;
        }
    }
    Some(
        std::path::Path::new(wt)
            .join(rel)
            .to_string_lossy()
            .to_string(),
    )
}

pub fn worktree_path_covers_cwd(worktree: &str, cwd: &str) -> bool {
    if worktree_paths_match(worktree, cwd) {
        return true;
    }
    let (Some(kwt), Some(kc)) = (
        normalize_worktree_path_key(worktree),
        normalize_worktree_path_key(cwd),
    ) else {
        return false;
    };
    let cwd_path = std::path::Path::new(&kc);
    if !has_parent_dir_component(cwd_path) && cwd_path.starts_with(std::path::Path::new(&kwt)) {
        return true;
    }
    match (std::fs::canonicalize(&kwt), std::fs::canonicalize(&kc)) {
        (Ok(canon_wt), Ok(canon_cwd)) => canon_cwd.starts_with(&canon_wt),
        _ => false,
    }
}

/// Returns `true` when a stored session `cwd` is blank or the relative `"."` placeholder that should defer to the session's project path.
pub fn is_placeholder_session_cwd(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty() || trimmed == "."
}

pub fn resolve_leader_project_workspace_path(data_dir: &Path, project_id: &str) -> PathBuf {
    crate::rooms::resolve_isolated_workspace_path(data_dir, "leaders", project_id)
}

pub fn resolve_session_cwd_from_project(
    worktree_path: Option<&str>,
    session_cwd: &str,
    project_path: Option<&str>,
) -> String {
    let trimmed_cwd = session_cwd.trim();
    if let Some(wt) = worktree_path.map(str::trim).filter(|s| !s.is_empty()) {
        if !is_placeholder_session_cwd(trimmed_cwd)
            && let Some(rebased) = resolve_subdir_within_worktree(wt, trimmed_cwd)
        {
            return rebased;
        }
        return wt.to_string();
    }
    if !is_placeholder_session_cwd(trimmed_cwd) {
        return trimmed_cwd.to_string();
    }
    if let Some(proj) = project_path.map(str::trim).filter(|s| !s.is_empty()) {
        return proj.to_string();
    }
    ".".to_string()
}

/// Normalizes a session provider ID or alias (`claude-code` -> `claude`, `antigravity` -> `agy`) when valid.
pub fn normalize_session_provider_id(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let normalized = normalize_provider_id(&lower);
    is_known_provider_id(normalized).then(|| normalized.to_string())
}

pub fn new_session_provider_id(raw: &str) -> Result<String, DbError> {
    normalize_session_provider_id(raw)
        .filter(|id| is_registered_provider_id(id))
        .ok_or_else(|| unknown_session_provider(raw))
}

pub fn patched_session_provider_id(raw: &str, stored: &str) -> Result<String, DbError> {
    match normalize_session_provider_id(raw) {
        Some(id) if normalize_session_provider_id(stored).as_ref() == Some(&id) => Ok(id),
        _ => new_session_provider_id(raw),
    }
}

fn unknown_session_provider(raw: &str) -> DbError {
    DbError::InvalidInput {
        code: "unknown_provider",
        message: format!("Unknown provider: {}", raw.trim()),
    }
}

fn patch_optional_nullable_text(
    patch: &Value,
    keys: &[&str],
    current: Option<String>,
    strict_code: Option<&'static str>,
) -> Result<Option<String>, DbError> {
    for key in keys {
        if let Some(val) = patch.get(*key) {
            return match val {
                Value::Null => Ok(None),
                Value::String(s) => {
                    let trimmed = s.trim();
                    Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
                }
                _ => {
                    if let Some(code) = strict_code {
                        Err(DbError::InvalidInput {
                            code,
                            message: format!("Field '{key}' must be a string or null"),
                        })
                    } else {
                        Ok(current)
                    }
                }
            };
        }
    }
    Ok(current)
}

fn json_text(value: Option<&Value>) -> Option<String> {
    value.and_then(|v| {
        if v.is_null() {
            None
        } else {
            serde_json::to_string(v).ok()
        }
    })
}

fn is_false(flag: &bool) -> bool {
    !*flag
}

fn default_true() -> bool {
    true
}

fn is_true(flag: &bool) -> bool {
    *flag
}

pub const NEXT_ITEM_POSITION_SQL: &str =
    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1";

pub struct PriorFlagNarrow<'a> {
    pub key: &'a str,
    pub narrow: &'a dyn Fn(&str) -> Option<String>,
}

pub type SessionTurnPublishHook<'a> = &'a mut dyn FnMut() -> std::io::Result<()>;

pub type SessionTurnNarrowContext<'a, 'b, 'c, 'd> = (
    Option<&'a crate::pm_swarm::RoleTurnGuard>,
    &'b PriorFlagNarrow<'c>,
    Option<SessionTurnPublishHook<'d>>,
    bool,
);

struct InitialTurnConflict<'a> {
    force: Option<&'a conflicts::Force>,
    owner: Option<&'a str>,
}

type SessionTurnInnerContext<'a, 'b, 'c, 'd> = (
    Option<&'a crate::pm_swarm::RoleTurnGuard>,
    Option<&'b PriorFlagNarrow<'c>>,
    Option<SessionTurnPublishHook<'d>>,
    Option<InitialTurnConflict<'a>>,
    Option<&'a str>,
    bool,
);

fn narrow_prior_flag_on_tx(tx: &Connection, prior: &PriorFlagNarrow<'_>) -> Result<(), DbError> {
    let previous: Option<String> = tx
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1",
            [prior.key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(next) = previous.as_deref().and_then(prior.narrow) {
        crate::write::set_policy_flag_on_tx(
            tx,
            prior.key,
            &next,
            chrono::Utc::now().timestamp_millis(),
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnOrigin {
    Owner,
    Host,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum TurnEffortPatch {
    #[default]
    Unchanged,
    Clear,
    Set(String),
}

impl TurnEffortPatch {
    fn apply(&self, conn: &Connection, session_id: &str) -> Result<(), DbError> {
        match self {
            Self::Unchanged => Ok(()),
            Self::Clear => {
                conn.execute(
                    "UPDATE sessions SET effort = NULL WHERE id = ?1",
                    params![session_id],
                )?;
                Ok(())
            }
            Self::Set(effort) => {
                conn.execute(
                    "UPDATE sessions SET effort = ?2 WHERE id = ?1",
                    params![session_id, effort],
                )?;
                Ok(())
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionResumeAnchor {
    pub resume_token: String,
    pub floor_position: i64,
    pub seen_turn_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnModel {
    pub provider: String,
    pub model: String,
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub clear_effort: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub subscription_only: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub preserve_account_if_same_provider: bool,
}

impl ChatTurnModel {
    pub fn picks_host_login(&self) -> bool {
        self.account_id.is_none() && !self.preserve_account_if_same_provider
    }

    pub fn account_after<'a>(
        &'a self,
        provider: &str,
        account_id: Option<&'a str>,
    ) -> Option<&'a str> {
        let keeps = self.preserve_account_if_same_provider && self.provider == provider;
        self.account_id.as_deref().or(account_id.filter(|_| keeps))
    }

    fn apply(
        &self,
        conn: &Connection,
        session_id: &str,
        keeps_chat_account: bool,
    ) -> Result<(), DbError> {
        let clear_flag: i64 = if self.effort.is_none() && self.clear_effort {
            1
        } else {
            0
        };
        let preserve_account_flag: i64 = i64::from(
            keeps_chat_account
                || (self.preserve_account_if_same_provider && self.account_id.is_none()),
        );
        let prev_identity: Option<(String, Option<String>)> = conn
            .query_row(
                "SELECT provider, account_id FROM sessions WHERE id = ?1 LIMIT 1",
                [session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let provider_changed = prev_identity
            .as_ref()
            .is_some_and(|(prev_provider, _)| *prev_provider != self.provider);
        let identity_changed = prev_identity.is_some_and(|(prev_provider, prev_account)| {
            if preserve_account_flag == 1 && prev_provider == self.provider {
                false
            } else {
                prev_provider != self.provider || prev_account != self.account_id
            }
        });
        conn.execute(
            "UPDATE sessions SET
                resume_token = CASE
                    WHEN ?7 = 1 AND provider = ?2 THEN resume_token
                    WHEN ?7 = 0 AND provider = ?2 AND account_id IS ?3 THEN resume_token
                    ELSE NULL
                END,
                effort = CASE
                    WHEN ?5 IS NOT NULL THEN ?5
                    WHEN ?6 = 1 THEN NULL
                    WHEN provider = ?2 AND model = ?4 THEN effort
                    ELSE NULL
                END,
                account_id = CASE
                    WHEN ?7 = 1 AND provider = ?2 THEN account_id
                    ELSE ?3
                END,
                provider = ?2, model = ?4 WHERE id = ?1",
            params![
                session_id,
                self.provider,
                self.account_id,
                self.model,
                self.effort,
                clear_flag,
                preserve_account_flag
            ],
        )?;
        if identity_changed {
            let reseed_key = format!("session_account_reseed:{session_id}");
            let now = now_iso();
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, '1', ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![reseed_key, now],
            )?;
            if !provider_changed {
                forget_session_login_on_conn(conn, session_id, &self.provider)?;
            }
        }
        Ok(())
    }
}

fn session_login_key(session_id: &str, provider: &str) -> String {
    let provider = crate::settings::normalize_provider_id(provider);
    format!("session_login:{session_id}:{provider}")
}

const UNKNOWN_SESSION_LOGIN: &str = "null";

pub(crate) const BOT_TURN_LOGIN_PREFIX: &str = "bot_turn_login:";

fn write_bot_turn_login_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
    provider: &str,
    account_id: Option<&str>,
) -> Result<(), DbError> {
    crate::write::set_policy_flag_on_tx(
        conn,
        &format!("{BOT_TURN_LOGIN_PREFIX}{session_id}:{turn_id}"),
        &json!({ "provider": provider, "accountId": account_id }).to_string(),
        chrono::Utc::now().timestamp_millis(),
    )
}

fn forget_session_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<(), DbError> {
    write_session_login_on_conn(
        conn,
        &session_login_key(session_id, provider),
        UNKNOWN_SESSION_LOGIN,
    )
}

fn write_session_login_on_conn(conn: &Connection, key: &str, login: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, login, now_iso()],
    )?;
    Ok(())
}

fn has_completed_turn_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status = 'completed')",
        [session_id],
        |row| row.get(0),
    )?)
}

fn remember_picked_host_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<(), DbError> {
    let kept = has_completed_turn_on_conn(conn, session_id)?;
    let login = json!({ "accountId": null, "answered": kept });
    let key = session_login_key(session_id, provider);
    write_session_login_on_conn(conn, &key, &login.to_string())
}

pub(crate) fn session_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<Option<Option<String>>, DbError> {
    Ok(recorded_session_login_on_conn(conn, session_id, provider)?
        .map(|login| login.filter(|account| !account.starts_with("default:"))))
}

fn recorded_session_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<Option<Option<String>>, DbError> {
    let parse = |raw: String| serde_json::from_str::<Value>(&raw).ok();
    let account_of = |login: Value| login["accountId"].as_str().map(ToString::to_string);
    let flag = |key: String| {
        conn.query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [key],
            |row| row.get::<_, String>(0),
        )
        .optional()
    };
    if let Some(raw) = flag(session_login_key(session_id, provider))? {
        if raw == UNKNOWN_SESSION_LOGIN {
            return Ok(None);
        }
        return Ok(parse(raw).map(account_of));
    }
    let current: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT provider, resume_token FROM sessions WHERE id = ?1",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((chat_provider, Some(token))) = current
        && crate::settings::normalize_provider_id(&chat_provider) == provider
        && let Some(issued) = flag(format!("session_resume_account:{session_id}"))?.and_then(parse)
        && issued["resumeToken"].as_str() == Some(token.as_str())
    {
        return Ok(Some(account_of(issued)));
    }
    let last_used: Option<Option<String>> = conn
        .query_row(
            "SELECT account_id FROM usage_ledger \
             WHERE session_id = ?1 AND provider = ?2 \
             ORDER BY updated_at DESC, ts DESC, rowid DESC \
             LIMIT 1",
            params![session_id, provider],
            |row| row.get(0),
        )
        .optional()?;
    Ok(last_used)
}

pub(crate) fn turn_model_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<ChatTurnModel>, DbError> {
    let raw: Option<String> = conn.query_row(
        "SELECT json_extract(data, '$.subscriptionModel') FROM items
         WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' ORDER BY position LIMIT 1",
        params![session_id, turn_id], |row| row.get(0),
    ).optional()?.flatten();
    Ok(raw.as_deref().map(serde_json::from_str).transpose()?)
}

fn turn_effort_patch_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<TurnEffortPatch, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT json_extract(data, '$.turnEffortPatch') FROM items
             WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' ORDER BY position LIMIT 1",
            params![session_id, turn_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or(TurnEffortPatch::Unchanged))
}

struct MutableSessionRow {
    role: String,
    root_thread_id: Option<String>,
    title: Option<String>,
    status: String,
    provider: String,
    account_id: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    autonomy: String,
    progress: Option<String>,
    plan_mode: bool,
    archived_at: Option<String>,
    start_meta: Option<String>,
}

fn ensure_session_mutable(
    conn: &Connection,
    session_id: &str,
) -> Result<MutableSessionRow, DbError> {
    ensure_session_mutable_inner(conn, session_id, false)
}

fn ensure_session_mutable_inner(
    conn: &Connection,
    session_id: &str,
    allow_archived_role: bool,
) -> Result<MutableSessionRow, DbError> {
    let mut stmt = conn.prepare(
        "SELECT role, root_thread_id, title, status, provider, account_id, model, effort, \
         autonomy, progress, plan_mode, archived_at, start_meta FROM sessions \
         WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
    )?;
    let row = stmt
        .query_row([session_id], |r| {
            Ok(MutableSessionRow {
                role: r.get(0)?,
                root_thread_id: r.get(1)?,
                title: r.get(2)?,
                status: r.get(3)?,
                provider: r.get(4)?,
                account_id: r.get(5)?,
                model: r.get(6)?,
                effort: r.get(7)?,
                autonomy: r.get(8)?,
                progress: r.get(9)?,
                plan_mode: r.get::<_, i64>(10)? != 0,
                archived_at: r.get(11)?,
                start_meta: r.get(12)?,
            })
        })
        .optional()?;
    let Some(session) = row else {
        return Err(DbError::NotFound {
            code: "session_not_found",
            message: format!("Session {session_id} not found"),
        });
    };
    crate::models::validate_session_role(&session.role)?;
    if !allow_archived_role
        && session.archived_at.is_some()
        && matches!(session.role.as_str(), "orchestrator" | "pm")
    {
        return Err(DbError::Conflict {
            code: "role_session_archived",
            message: format!("Role session {session_id} is archived"),
        });
    }
    Ok(session)
}

const TURN_QUEUE_PREFIX: &str = "turn-";
const HOME_BOUND_TURN_FLAG_PREFIX: &str = "home_bound_turn:";

fn home_bound_turn_flag_key(sid: &str, turn_id: &str) -> String {
    format!("{HOME_BOUND_TURN_FLAG_PREFIX}{sid}:{turn_id}")
}

fn clear_home_bound_turn_flag_on_tx(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
) -> Result<(), DbError> {
    tx.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [home_bound_turn_flag_key(sid, turn_id)],
    )?;
    Ok(())
}

pub fn queued_owner_turn_id(id: &str) -> Option<&str> {
    id.strip_prefix(TURN_QUEUE_PREFIX)
}

fn queued_owner_message_id(turn_id: &str) -> String {
    format!("{TURN_QUEUE_PREFIX}{turn_id}")
}

pub(crate) fn load_queued_messages_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<QueuedMessageRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, session_id, input, sender, created_at, 1 AS source, rowid AS ordinal, 0 AS immutable
         FROM queued_messages WHERE session_id = ?1
         UNION ALL
         SELECT t.id, t.session_id, json_extract(i.data, '$.input'), 'user', t.started_at, 0, t.rowid,
                EXISTS(SELECT 1 FROM desk_flags df WHERE df.key = 'home_bound_turn:' || t.session_id || ':' || t.id)
         FROM turns t JOIN items i ON i.rowid = (
             SELECT u.rowid FROM items u WHERE u.session_id = t.session_id AND u.turn_id = t.id
             AND u.kind = 'user_message' ORDER BY u.position, u.rowid LIMIT 1)
         WHERE t.session_id = ?1 AND t.status = 'queued' AND t.kind = 'messages'
         AND json_extract(i.data, '$.input.origin') = 'owner'
         ORDER BY created_at, source, ordinal",
    )?;
    let rows = stmt
        .query_map([session_id], |r| {
            let raw_input: String = r.get(2)?;
            let input = serde_json::from_str(&raw_input).unwrap_or(Value::String(raw_input));
            Ok(QueuedMessageRecord {
                id: if r.get::<_, i64>(5)? == 0 {
                    queued_owner_message_id(&r.get::<_, String>(0)?)
                } else {
                    r.get(0)?
                },
                session_id: r.get(1)?,
                input,
                sender: r.get(3)?,
                created_at: r.get(4)?,
                editable: (r.get::<_, i64>(7)? != 0).then_some(false),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn record_delivered_input(
    tx: &Connection,
    sid: &str,
    thread_id: &str,
    turn_id: &str,
    item: &Value,
) -> Result<(), DbError> {
    append_event_on_conn(
        tx,
        Some(sid),
        "agent.item.completed",
        &json!({
            "type": "item.completed",
            "sessionId": sid,
            "threadId": thread_id,
            "turnId": turn_id,
            "item": item,
        }),
    )?;
    Ok(())
}

fn record_turn_dequeue(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
    reason: &str,
) -> Result<(), DbError> {
    append_event_on_conn(
        tx,
        Some(sid),
        "message.dequeued",
        &json!({"sessionId": sid, "messageId": queued_owner_message_id(turn_id), "reason": reason}),
    )?;
    Ok(())
}

fn record_dropped_turns(tx: &Connection, sid: &str, now: &str) -> Result<(), DbError> {
    for message in load_queued_messages_on_conn(tx, sid)? {
        if let Some(turn_id) = queued_owner_turn_id(&message.id) {
            tx.execute(
                "UPDATE items SET status = 'cancelled', updated_at = ?3,
                 data = json_set(data, '$.status', 'cancelled')
                 WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message'
                 AND json_extract(data, '$.input.origin') = 'owner'
                 AND EXISTS (SELECT 1 FROM turns WHERE session_id = ?1 AND id = ?2
                              AND status = 'queued' AND kind = 'messages')",
                params![sid, turn_id, now],
            )?;
            record_turn_dequeue(tx, sid, turn_id, "dropped")?;
            clear_home_bound_turn_flag_on_tx(tx, sid, turn_id)?;
        }
    }
    tx.execute(
        "DELETE FROM desk_flags WHERE key IN (
             SELECT 'home_bound_turn:' || session_id || ':' || id
             FROM turns WHERE session_id = ?1 AND status = 'queued')",
        [sid],
    )?;
    Ok(())
}

fn queued_owner_item_on_tx(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
    allow_archived_role: bool,
) -> Result<(String, Value), DbError> {
    let session = ensure_session_mutable_inner(tx, sid, allow_archived_role)?;
    let is_archived = session.archived_at.is_some() || session.status == "archived";
    if is_archived
        && !(allow_archived_role && matches!(session.role.as_str(), "orchestrator" | "pm"))
    {
        return Err(DbError::Conflict {
            code: "session_archived",
            message: format!("Session {sid} is archived"),
        });
    }
    let row: Option<(String, String, String)> = tx
        .query_row(
            "SELECT t.status, i.id, i.data FROM turns t JOIN items i
             ON i.session_id = t.session_id AND i.turn_id = t.id
             WHERE t.session_id = ?1 AND t.id = ?2 AND t.kind = 'messages'
             AND i.kind = 'user_message' ORDER BY i.position, i.rowid LIMIT 1",
            params![sid, turn_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let missing = || DbError::NotFound {
        code: "queue_item_not_found",
        message: "Queued message not found".to_string(),
    };
    let (status, item_id, data) = row.ok_or_else(missing)?;
    let item: Value = serde_json::from_str(&data)?;
    if item.pointer("/input/origin").and_then(Value::as_str) != Some("owner") {
        return Err(missing());
    }
    if status != "queued" {
        return Err(DbError::Conflict {
            code: "already_sent",
            message: "Message is no longer queued".to_string(),
        });
    }
    Ok((item_id, item))
}

fn interrupt_running_turn_on_tx(
    tx: &Connection,
    sid: &str,
    now: &str,
) -> Result<Option<(String, String)>, DbError> {
    let running: Option<(String, String)> = tx
        .query_row(
            "SELECT id, thread_id FROM turns \
             WHERE session_id = ?1 AND status IN ('running', 'starting') \
             ORDER BY started_at DESC, rowid DESC LIMIT 1",
            [sid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    tx.execute(
        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2) \
         WHERE session_id = ?1 AND status IN ('running', 'starting')",
        params![sid, now],
    )?;
    finalize_aborted_subagents_on_conn(tx, Some(sid), now)?;
    if let Some((turn_id, thread_id)) = &running {
        append_event_on_conn(
            tx,
            Some(sid),
            "agent.turn.completed",
            &json!({
                "type": "turn.completed",
                "sessionId": sid,
                "threadId": thread_id,
                "turnId": turn_id,
                "turn": {
                    "id": turn_id,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "status": "interrupted",
                    "completedAt": now
                },
                "interrupted": true
            }),
        )?;
    }
    Ok(running)
}

impl DeskDb {
    pub fn queued_owner_input(&self, sid: &str, turn_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let (_, mut item) = queued_owner_item_on_tx(conn, sid, turn_id, false)?;
            Ok(item["input"].take())
        })
    }

    pub fn put_queued_owner_turn_first(
        &self,
        sid: &str,
        turn_id: &str,
    ) -> Result<QueuedSessionTurnWithAttachments, DbError> {
        self.with_write_tx(|tx| {
            queued_owner_item_on_tx(tx, sid, turn_id, false)?;
            ensure_session_worktree_available_on_conn(tx, sid)?;
            interrupt_running_turn_on_tx(tx, sid, &now_iso())?;
            Ok(())
        })?;
        self.queued_session_turn_with_attachments(sid, Some(turn_id))?
            .ok_or_else(|| DbError::Conflict {
                code: "already_sent",
                message: "Message is no longer queued".to_string(),
            })
    }

    pub fn change_queued_owner_turn(
        &self,
        sid: &str,
        turn_id: &str,
        replacement: Option<&str>,
    ) -> Result<Vec<QueuedMessageRecord>, DbError> {
        self.with_write_tx(|tx| {
            let (item_id, mut item) =
                queued_owner_item_on_tx(tx, sid, turn_id, replacement.is_none())?;
            let now = now_iso();
            if let Some(text) = replacement {
                let bound: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM desk_flags WHERE key = ?1",
                        [home_bound_turn_flag_key(sid, turn_id)],
                        |row| row.get(0),
                    )
                    .optional()?;
                if bound.is_some() {
                    return Err(DbError::Conflict {
                        code: "bound_turn_immutable",
                        message: "Bound queued turn text cannot be edited".to_string(),
                    });
                }
                let has_attachments = item.pointer("/input/attachments").and_then(Value::as_array)
                    .is_some_and(|files| !files.is_empty());
                if (text.trim().is_empty() && !has_attachments) || text.encode_utf16().count() > 200_000 {
                    return Err(DbError::InvalidInput {
                        code: "invalid_message",
                        message: "Provide valid queued message text".to_string(),
                    });
                }
                item["input"]["text"] = json!(text);
                append_event_on_conn(tx, Some(sid), "message.edited",
                    &json!({"sessionId":sid,"messageId":queued_owner_message_id(turn_id),"text":text,"at":now}))?;
            } else {
                tx.execute(
                    "UPDATE turns SET status = 'interrupted', completed_at = ?3
                     WHERE session_id = ?1 AND id = ?2 AND status = 'queued'",
                    params![sid, turn_id, now],
                )?;
                tx.execute(
                    "UPDATE sessions SET status = 'idle', updated_at = ?2 WHERE id = ?1
                     AND status = 'queued' AND NOT EXISTS (SELECT 1 FROM turns
                     WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued'))",
                    params![sid, now],
                )?;
                item["input"] = json!({"text":"","attachments":[],"origin":"owner"});
                if let Some(fields) = item.as_object_mut() {
                    fields.remove(crate::material_refs::MATERIAL_REF_KEY);
                }
                item["status"] = json!("cancelled");
                record_turn_dequeue(tx, sid, turn_id, "deleted")?;
                clear_home_bound_turn_flag_on_tx(tx, sid, turn_id)?;
            }
            tx.execute(
                "UPDATE items SET data = ?4, updated_at = ?5, status = json_extract(?4, '$.status')
                 WHERE session_id = ?1 AND turn_id = ?2 AND id = ?3",
                params![sid, turn_id, item_id, serde_json::to_string(&item)?, now],
            )?;
            sync_item_search_by_id_on_conn(tx, sid, &item_id)?;
            load_queued_messages_on_conn(tx, sid)
        })
    }
}

const SESSION_OPEN_INBOX_EXISTS_SQL: &str = "\
    EXISTS ( \
        SELECT 1 FROM inbox_items \
        WHERE inbox_items.session_id = sessions.id \
          AND (inbox_items.status = 'open' \
               OR (inbox_items.resolved_at IS NULL \
                   AND inbox_items.status NOT IN ('resolved', 'dismissed'))) \
    )";

const SESSION_NO_OPEN_WORK_SQL: &str = "\
    archived_at IS NULL \
    AND NOT EXISTS (SELECT 1 FROM turns WHERE turns.session_id = sessions.id) \
    AND NOT EXISTS (SELECT 1 FROM items WHERE items.session_id = sessions.id) \
    AND NOT EXISTS ( \
        SELECT 1 FROM inbox_items \
        WHERE inbox_items.session_id = sessions.id \
          AND (inbox_items.status = 'open' \
               OR (inbox_items.resolved_at IS NULL \
                   AND inbox_items.status NOT IN ('resolved', 'dismissed'))) \
    )";

/// Repairs non-archived sessions stuck in `"waiting"` without active turns or open inbox items.
pub fn repair_empty_waiting_sessions_on_conn(conn: &Connection) -> Result<usize, rusqlite::Error> {
    let sql = format!(
        "UPDATE sessions SET status = 'idle' \
         WHERE status = 'waiting' \
           AND archived_at IS NULL \
           AND NOT EXISTS ( \
               SELECT 1 FROM turns \
               WHERE turns.session_id = sessions.id \
                 AND turns.status IN ('running', 'starting', 'queued') \
           ) \
           AND NOT {SESSION_OPEN_INBOX_EXISTS_SQL}"
    );
    conn.execute(&sql, [])
}

pub(crate) fn finalize_aborted_subagents_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    now: &str,
) -> Result<(), DbError> {
    let scope = if session_id.is_some() {
        "AND items.session_id = ?2"
    } else {
        ""
    };
    let mut statement = conn.prepare(&format!(
        "UPDATE items
         SET status = parent.child_status, data = json_set(data, '$.status', parent.child_status), updated_at = ?1
         FROM (
             SELECT session_id AS sid, id AS tid,
                    CASE status WHEN 'failed' THEN 'failed' ELSE 'cancelled' END AS child_status
             FROM turns WHERE status IN ('failed', 'interrupted')
         ) AS parent
         WHERE items.session_id = parent.sid AND items.turn_id = parent.tid
           AND items.kind = 'subagent' AND items.status = 'in_progress' AND json_valid(items.data)
           {scope}
         RETURNING session_id, thread_id, turn_id, data"
    ))?;
    let mut rows = statement.query(rusqlite::params_from_iter(
        std::iter::once(now).chain(session_id),
    ))?;
    while let Some(row) = rows.next()? {
        let sid: String = row.get(0)?;
        let thread_id: String = row.get(1)?;
        let turn_id: String = row.get(2)?;
        let item: Value = serde_json::from_str(&row.get::<_, String>(3)?)?;
        append_event_on_conn(
            conn,
            Some(&sid),
            "agent.item.completed",
            &json!({
                "type": "item.completed",
                "sessionId": sid,
                "threadId": thread_id,
                "turnId": turn_id,
                "item": item
            }),
        )?;
    }
    cancel_open_tool_calls_on_conn(conn, session_id, now)
}

/// Transitions orphaned `'running'`/`'starting'` turns to `'interrupted'` and active sessions to `'idle'` on startup.
pub fn repair_orphaned_running_turns_on_conn(conn: &Connection) -> Result<usize, DbError> {
    let tx = conn.unchecked_transaction()?;
    let now = now_iso();
    let turns_changed = tx.execute(
        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?1) \
         WHERE status IN ('running', 'starting')",
        [&now],
    )?;
    let sessions_changed = tx.execute(
        "UPDATE sessions SET \
         status = CASE \
             WHEN EXISTS ( \
                 SELECT 1 FROM turns \
                 WHERE turns.session_id = sessions.id AND turns.status = 'queued' \
             ) THEN 'queued' \
             ELSE 'idle' \
         END, \
         updated_at = ?1 \
         WHERE archived_at IS NULL AND status IN ('running', 'starting')",
        [&now],
    )?;
    finalize_aborted_subagents_on_conn(&tx, None, &now)?;
    tx.commit()?;
    Ok(turns_changed + sessions_changed)
}

/// Archives duplicate empty non-archived `pm`/`orchestrator` sessions, keeping the newest active one per scope.
pub fn repair_duplicate_empty_role_sessions_on_conn(
    conn: &Connection,
) -> Result<usize, rusqlite::Error> {
    let mut group_stmt = conn.prepare(
        "SELECT role, project_id FROM sessions \
         WHERE role IN ('pm', 'orchestrator') AND archived_at IS NULL \
         GROUP BY role, project_id HAVING COUNT(*) > 1",
    )?;
    let groups: Vec<(String, Option<String>)> = group_stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(group_stmt);

    let now = now_iso();
    let mut archived_count = 0usize;
    let update_sql = format!(
        "UPDATE sessions SET archived_at = ?2, ended_at = COALESCE(ended_at, ?2), \
         status = 'archived', updated_at = ?2 WHERE id = ?1 AND {SESSION_NO_OPEN_WORK_SQL}"
    );
    let mut update_stmt = conn.prepare(&update_sql)?;
    let mut member_stmt = conn.prepare(
        "SELECT id FROM sessions \
         WHERE role = ?1 AND ((?2 IS NULL AND project_id IS NULL) OR project_id = ?2) \
           AND archived_at IS NULL \
         ORDER BY \
           (CASE WHEN EXISTS (SELECT 1 FROM turns WHERE turns.session_id = sessions.id) \
                      OR EXISTS (SELECT 1 FROM items WHERE items.session_id = sessions.id) \
                      OR EXISTS (SELECT 1 FROM inbox_items WHERE inbox_items.session_id = sessions.id AND inbox_items.status = 'open') \
                 THEN 1 ELSE 0 END) DESC, \
           created_at DESC, id DESC",
    )?;
    for (role, project_id) in groups {
        let ids: Vec<String> = member_stmt
            .query_map(params![role, project_id], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for dup_id in ids.into_iter().skip(1) {
            let changed = update_stmt.execute(params![dup_id, now])?;
            if changed > 0 {
                archived_count += changed;
                if let Ok(updated) = get_session_on_conn(conn, &dup_id)
                    && let Ok(updated_val) = serialize_session_record_value(&updated)
                {
                    let _ = append_event_on_conn(
                        conn,
                        Some(&dup_id),
                        "session.updated",
                        &json!({ "session": updated_val, "archived": true }),
                    );
                }
            }
        }
    }
    Ok(archived_count)
}

fn active_role_session_id_on_conn(
    conn: &Connection,
    role: &str,
    project_id: Option<&str>,
) -> Result<Option<String>, rusqlite::Error> {
    Ok(open_role_session_ids_newest_first(conn, role, project_id)?
        .into_iter()
        .next())
}

fn extract_initial_prompt_text(input: &Value) -> Option<&str> {
    input
        .get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| input.get("text"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn derive_first_line_title(text: &str) -> Option<String> {
    let first_line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let truncated = crate::validation::truncate_utf8_chars(first_line, 72).trim_end();
    (!truncated.is_empty()).then(|| truncated.to_string())
}

pub fn extract_message_text(body: &Value) -> String {
    body.get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| body.get("text"))
        .or_else(|| body.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn extract_message_attachments(body: &Value) -> Vec<Value> {
    body.get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn extract_client_message_id(body: &Value) -> Result<Option<String>, DbError> {
    let Some(raw) = body
        .get("clientMessageId")
        .or_else(|| body.get("client_message_id"))
        .or_else(|| body.get("input").and_then(|v| v.get("clientMessageId")))
        .or_else(|| body.get("input").and_then(|v| v.get("client_message_id")))
    else {
        return Ok(None);
    };
    match raw {
        Value::Null => Ok(None),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.len() > 256 {
                return Err(DbError::InvalidInput {
                    code: "invalid_client_message_id",
                    message: "clientMessageId must be at most 256 characters".to_string(),
                });
            }
            Ok(Some(trimmed.to_string()))
        }
        _ => Err(DbError::InvalidInput {
            code: "invalid_client_message_id",
            message: "clientMessageId must be a string".to_string(),
        }),
    }
}

struct ExistingClientMessageTurn {
    item_id: String,
    thread_id: String,
    turn_id: String,
    status: String,
    data_raw: String,
}

fn find_turn_by_client_message_id_on_conn(
    tx: &Connection,
    session_id: &str,
    client_message_id: &str,
) -> Result<Option<ExistingClientMessageTurn>, DbError> {
    tx.query_row(
        "SELECT i.id, i.thread_id, i.turn_id, COALESCE(t.status, 'completed'), i.data \
         FROM items i \
         LEFT JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id \
         WHERE i.session_id = ?1 \
           AND i.kind = 'user_message' \
           AND json_extract(i.data, '$.clientMessageId') = ?2 \
         ORDER BY i.position ASC, i.rowid ASC \
         LIMIT 1",
        params![session_id, client_message_id],
        |r| {
            Ok(ExistingClientMessageTurn {
                item_id: r.get(0)?,
                thread_id: r.get(1)?,
                turn_id: r.get(2)?,
                status: r.get(3)?,
                data_raw: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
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

pub(crate) fn normalize_started_by_value(raw: &Value) -> Value {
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

pub fn normalize_forked_from_value(raw: &Value) -> Option<Value> {
    match raw {
        Value::Null => None,
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| {
                json!({
                    "sessionId": trimmed,
                    "checkpoint": Value::Null,
                    "kind": "fork",
                })
            })
        }
        Value::Object(obj) => {
            let session_id = obj
                .get("sessionId")
                .or_else(|| obj.get("session_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_string();
            let mut normalized = obj.clone();
            normalized.insert("sessionId".to_string(), Value::String(session_id));
            normalized.remove("session_id");
            if !normalized.contains_key("checkpoint") {
                normalized.insert("checkpoint".to_string(), Value::Null);
            }
            if let Some(started_by) = normalized.get("startedBy").cloned() {
                if started_by.is_null() {
                    normalized.remove("startedBy");
                } else {
                    normalized.insert(
                        "startedBy".to_string(),
                        normalize_started_by_value(&started_by),
                    );
                }
            }
            Some(Value::Object(normalized))
        }
        _ => None,
    }
}

fn apply_session_compaction_fields(
    map: &mut serde_json::Map<String, Value>,
    input: &Value,
) -> Result<(), DbError> {
    let raw_threshold = input
        .get("autoCompactThresholdPercent")
        .or_else(|| input.get("compactionThresholdPercent"));
    let raw_mode = input.get("autoCompactMode");
    let validated_threshold: Option<Option<u8>> = if let Some(val) = raw_threshold {
        if val.is_null() {
            Some(None)
        } else {
            let Some(pct) = val.as_i64().filter(|v| (1..=100).contains(v)) else {
                return Err(DbError::InvalidInput {
                    code: "invalid_compaction_threshold",
                    message:
                        "autoCompactThresholdPercent must be an integer between 1 and 100 or null"
                            .to_string(),
                });
            };
            Some(Some(pct as u8))
        }
    } else {
        None
    };
    let validated_mode: Option<Option<&'static str>> = if let Some(val) = raw_mode {
        if val.is_null() {
            Some(None)
        } else {
            match val.as_str().map(str::trim) {
                Some("inherit") => Some(Some("inherit")),
                Some("provider") => Some(Some("provider")),
                Some("custom") => Some(Some("custom")),
                _ => {
                    return Err(DbError::InvalidInput {
                        code: "invalid_compaction_threshold",
                        message:
                            "autoCompactMode must be one of inherit, provider, custom, or null"
                                .to_string(),
                    });
                }
            }
        }
    } else {
        None
    };
    if matches!(
        validated_mode,
        Some(Some("provider") | Some("inherit") | None)
    ) && matches!(validated_threshold, Some(Some(_)))
    {
        return Err(DbError::InvalidInput {
            code: "invalid_compaction_threshold",
            message: "autoCompactThresholdPercent cannot be set unless autoCompactMode is custom or omitted".to_string(),
        });
    }
    if matches!(validated_mode, Some(Some("custom"))) && matches!(validated_threshold, Some(None)) {
        return Err(DbError::InvalidInput {
            code: "invalid_compaction_threshold",
            message:
                "autoCompactMode \"custom\" requires autoCompactThresholdPercent between 1 and 100"
                    .to_string(),
        });
    }
    if let Some(mode_opt) = validated_mode {
        match mode_opt {
            Some("provider") => {
                map.insert(
                    "autoCompactMode".to_string(),
                    Value::String("provider".to_string()),
                );
                map.remove("autoCompactThresholdPercent");
            }
            Some("inherit") | None => {
                map.remove("autoCompactMode");
                map.remove("autoCompactThresholdPercent");
            }
            Some("custom") => {
                map.insert(
                    "autoCompactMode".to_string(),
                    Value::String("custom".to_string()),
                );
            }
            _ => {}
        }
    }
    if let Some(pct_opt) = validated_threshold {
        match pct_opt {
            Some(pct) => {
                map.insert(
                    "autoCompactMode".to_string(),
                    Value::String("custom".to_string()),
                );
                map.insert("autoCompactThresholdPercent".to_string(), json!(pct));
            }
            None => {
                map.remove("autoCompactThresholdPercent");
                if map.get("autoCompactMode").and_then(Value::as_str) != Some("provider") {
                    map.remove("autoCompactMode");
                }
            }
        }
    }
    if map.get("autoCompactMode").and_then(Value::as_str) == Some("custom") {
        let has_valid_pct = map
            .get("autoCompactThresholdPercent")
            .and_then(Value::as_i64)
            .is_some_and(|v| (1..=100).contains(&v));
        if !has_valid_pct {
            return Err(DbError::InvalidInput {
                code: "invalid_compaction_threshold",
                message:
                    "autoCompactMode \"custom\" requires autoCompactThresholdPercent between 1 and 100"
                        .to_string(),
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct SessionGitRefs<'a> {
    pub branch: Option<&'a str>,
    pub base_branch: Option<&'a str>,
}

fn normalize_git_ref_field(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn has_git_dir_ancestor(dir: &Path) -> bool {
    dir.ancestors()
        .any(|ancestor| ancestor.join(".git").exists())
}

const GIT_ENV_STRIP_KEYS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
];

fn run_isolated_git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(dir)
        .stdin(std::process::Stdio::null())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    for key in GIT_ENV_STRIP_KEYS {
        cmd.env_remove(key);
    }
    let out = cmd
        .arg("-c")
        .arg("core.fsmonitor=false")
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn inspect_git_branch_or_head(dir: &Path) -> Option<String> {
    if !dir.is_dir() || !has_git_dir_ancestor(dir) {
        return None;
    }
    if let Some(branch) = run_isolated_git_stdout(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        && branch != "HEAD"
    {
        return Some(branch);
    }
    run_isolated_git_stdout(dir, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
}

pub(crate) fn create_session_on_conn(
    tx: &Connection,
    input: &Value,
    initiator: UsageInitiatorKind,
) -> Result<(SessionRecord, i64), DbError> {
    create_session_on_conn_with_data_dir(tx, input, None, initiator)
}

pub(crate) fn create_session_on_conn_with_data_dir(
    tx: &Connection,
    input: &Value,
    data_dir: Option<&Path>,
    initiator: UsageInitiatorKind,
) -> Result<(SessionRecord, i64), DbError> {
    create_session_on_conn_with_git_refs(
        tx,
        input,
        data_dir,
        &SessionGitRefs::default(),
        initiator,
        None,
    )
}

fn create_session_on_conn_with_git_refs(
    tx: &Connection,
    input: &Value,
    data_dir: Option<&Path>,
    git_refs: &SessionGitRefs<'_>,
    initiator: UsageInitiatorKind,
    created: Option<&CreatedWorktree>,
) -> Result<(SessionRecord, i64), DbError> {
    let id = match input
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(raw) if raw.encode_utf16().count() > 200 => {
            return Err(DbError::InvalidInput {
                code: "invalid_session_id",
                message: "Session id must be 200 UTF-16 code units or fewer".to_string(),
            });
        }
        Some(raw) => raw.to_string(),
        None => new_uuid(),
    };
    let raw_start_meta = input.get("startMeta").or_else(|| input.get("start_meta"));
    let parsed_session_mode = parse_create_session_mode(input, raw_start_meta)?;
    let parsed_lens = parse_create_everyday_lens(input, raw_start_meta)?;
    let is_everyday = parsed_session_mode.is_some_and(SessionModeKind::is_everyday);
    if !is_everyday && parsed_lens.is_some() {
        return Err(DbError::InvalidInput {
            code: "invalid_session_mode",
            message: "lens is only supported for everyday session modes (general, ideation, doc)"
                .to_string(),
        });
    }

    let project_id = input
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if is_everyday && project_id.is_some() {
        return Err(DbError::InvalidInput {
            code: "invalid_session_mode",
            message: "Everyday sessions must not bind a repository project (set projectId to null)"
                .to_string(),
        });
    }
    let default_role = if is_everyday {
        "agent"
    } else if project_id.is_some() {
        "pm"
    } else {
        "worker"
    };
    let role = match input.get("role") {
        None | Some(Value::Null) => default_role.to_string(),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                default_role.to_string()
            } else if is_everyday && !trimmed.eq_ignore_ascii_case("agent") {
                return Err(DbError::InvalidInput {
                    code: "invalid_session_mode",
                    message: "Everyday session modes are only supported for agent sessions"
                        .to_string(),
                });
            } else if is_everyday {
                "agent".to_string()
            } else {
                let wire = crate::models::validate_session_role(trimmed)?;
                wire.as_str().to_string()
            }
        }
        Some(_) if is_everyday => {
            return Err(DbError::InvalidInput {
                code: "invalid_session_mode",
                message: "Everyday session modes are only supported for agent sessions".to_string(),
            });
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_session_role",
                message: "Unsupported session role".to_string(),
            });
        }
    };
    let parent_session_id = input
        .get("parentSessionId")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let started_by = serde_json::to_string(&normalize_started_by_value(
        input.get("startedBy").unwrap_or(&Value::Null),
    ))?;
    let purpose = input
        .get("purpose")
        .or_else(|| input.get("prompt"))
        .or_else(|| input.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("Session")
        .to_string();
    let work_key = input
        .get("workKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("session:{id}"));
    let scope = match input.get("scope") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => serde_json::to_string(v)?,
        _ => serde_json::to_string(&json!({ "projectId": project_id }))?,
    };
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| extract_initial_prompt_text(input).and_then(derive_first_line_title));
    let provider = input
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| Ok("codex".to_string()), new_session_provider_id)?;
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let effort = input
        .get("effort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let is_pm_role = role.trim().eq_ignore_ascii_case("pm");
    let unattended = crate::settings::is_unattended_session_input(input);
    let explicit_autonomy =
        crate::settings::normalize_autonomy_level(input.get("autonomy").and_then(Value::as_str));
    let fallback_autonomy = if is_pm_role {
        "read_only"
    } else if unattended {
        "supervised"
    } else {
        "auto"
    };
    let autonomy = explicit_autonomy.unwrap_or(fallback_autonomy).to_string();
    let incoming_explicit = raw_start_meta
        .and_then(|m| m.get("autonomyExplicit"))
        .and_then(Value::as_bool);
    let mut start_meta_val = if incoming_explicit.is_none() && explicit_autonomy.is_some() {
        Some(crate::settings::with_autonomy_explicit_meta(
            raw_start_meta,
            true,
        ))
    } else {
        raw_start_meta.filter(|v| !v.is_null()).cloned()
    };
    let has_top_mode = input.get("sessionMode").is_some() || input.get("session_mode").is_some();
    let has_top_lens = input.get("lens").is_some();
    let raw_mode_present = raw_session_mode_value(input, raw_start_meta).is_some();
    let raw_lens_present = raw_everyday_lens_value(input, raw_start_meta).is_some();
    if parsed_session_mode.is_some()
        || parsed_lens.is_some()
        || has_top_mode
        || has_top_lens
        || raw_mode_present
        || raw_lens_present
    {
        let mut map = start_meta_val
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        for key in ["sessionMode", "session_mode", "lens"] {
            map.remove(key);
        }
        if let Some(Value::Object(inner)) = map.get_mut("meta") {
            for key in ["sessionMode", "session_mode", "lens"] {
                inner.remove(key);
            }
        }
        if let Some(mode) = parsed_session_mode {
            map.insert(
                "sessionMode".to_string(),
                Value::String(mode.as_wire_str().to_string()),
            );
        }
        if let Some(lens) = parsed_lens {
            map.insert(
                "lens".to_string(),
                Value::String(lens.as_wire_str().to_string()),
            );
        }
        start_meta_val = (!map.is_empty()).then_some(Value::Object(map));
    }
    let start_meta_has_compaction = start_meta_val
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|m| {
            m.contains_key("autoCompactThresholdPercent")
                || m.contains_key("compactionThresholdPercent")
                || m.contains_key("autoCompactMode")
        });
    let input_has_compaction = input.get("autoCompactThresholdPercent").is_some()
        || input.get("compactionThresholdPercent").is_some()
        || input.get("autoCompactMode").is_some();
    if start_meta_has_compaction || input_has_compaction {
        let mut map = start_meta_val
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        if start_meta_has_compaction {
            let meta_snapshot = Value::Object(map.clone());
            map.remove("autoCompactThresholdPercent");
            map.remove("compactionThresholdPercent");
            map.remove("autoCompactMode");
            apply_session_compaction_fields(&mut map, &meta_snapshot)?;
        }
        if input_has_compaction {
            apply_session_compaction_fields(&mut map, input)?;
        }
        start_meta_val = (!map.is_empty()).then_some(Value::Object(map));
    }
    let start_meta_json = start_meta_val
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let initiator_kind = initiator;
    let status = input
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("idle")
        .to_string();
    let requested_worktree = if is_pm_role {
        None
    } else {
        input
            .get("worktreePath")
            .or_else(|| input.get("worktree_path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };
    if is_everyday {
        if requested_worktree.is_some() {
            return Err(DbError::InvalidInput {
                code: "invalid_session_mode",
                message: "Git worktrees are not supported in everyday session mode".to_string(),
            });
        }
        if let Some(ws) = input.get("workspace").and_then(Value::as_object) {
            let ws_mode_invalid = ws
                .get("mode")
                .filter(|v| !v.is_null())
                .is_some_and(|v| v.as_str().map(str::trim) != Some("none"));
            let ws_path_present = ws.get("path").is_some_and(|v| !v.is_null());
            if ws_mode_invalid || ws_path_present {
                return Err(DbError::InvalidInput {
                    code: "invalid_session_mode",
                    message:
                        "Custom workspace paths or modes are not supported in everyday session mode"
                            .to_string(),
                });
            }
        }
        if input.get("untilChecksPass") == Some(&Value::Bool(true)) {
            return Err(DbError::InvalidInput {
                code: "invalid_session_mode",
                message: "Project checks are not supported in everyday session mode".to_string(),
            });
        }
    }
    let requested_cwd = input.get("cwd").and_then(Value::as_str).unwrap_or("");
    let needs_project_path_lookup =
        requested_worktree.is_none() && (is_placeholder_session_cwd(requested_cwd) || is_pm_role);
    let project_path = match (needs_project_path_lookup, project_id.as_deref()) {
        (true, Some(pid)) => tx
            .query_row(
                "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                params![pid],
                |r| r.get::<_, String>(0),
            )
            .optional()?,
        _ => None,
    };
    let cwd = if is_pm_role {
        let points_to_placeholder_or_project = is_placeholder_session_cwd(requested_cwd)
            || project_path
                .as_deref()
                .is_some_and(|pp| project_path_covers_cwd(pp, requested_cwd));
        if points_to_placeholder_or_project {
            match (data_dir, project_id.as_deref()) {
                (Some(dir), Some(pid)) => resolve_leader_project_workspace_path(dir, pid)
                    .display()
                    .to_string(),
                _ => ".".to_string(),
            }
        } else {
            resolve_session_cwd_from_project(None, requested_cwd, None)
        }
    } else {
        resolve_session_cwd_from_project(
            requested_worktree.as_deref(),
            requested_cwd,
            project_path.as_deref(),
        )
    };
    let plan_mode = input
        .get("planMode")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let forked_from = input
        .get("forkedFrom")
        .and_then(normalize_forked_from_value)
        .and_then(|v| json_text(Some(&v)));
    let account_id = input
        .get("accountId")
        .or_else(|| input.get("account_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let issue_json = json_text(input.get("issue"));

    let root_thread_id = input
        .get("rootThreadId")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    let branch = if is_everyday || is_pm_role || role.eq_ignore_ascii_case("orchestrator") {
        None
    } else {
        normalize_git_ref_field(git_refs.branch)
    };
    let base_branch = if is_everyday || is_pm_role || role.eq_ignore_ascii_case("orchestrator") {
        None
    } else {
        normalize_git_ref_field(git_refs.base_branch)
    };
    let now = now_iso();
    let workspace = requested_worktree.as_deref().unwrap_or(&cwd);
    ensure_paths_not_retiring(&[workspace, &cwd])?;
    let (worktree_origin, _recorded_fp) = record_worktree_identity_on_conn(
        tx,
        &SessionWorktreeBinding {
            session_id: &id,
            project_id: project_id.as_deref(),
            requested_worktree: requested_worktree.as_deref(),
            path: workspace,
        },
        forked_from.as_deref(),
        &now,
        created,
    )?;

    tx.execute(
        "INSERT INTO sessions (id, project_id, role, parent_session_id, started_by, \
         purpose, work_key, scope, title, provider, model, effort, autonomy, status, \
         cwd, worktree_path, branch, base_branch, root_thread_id, created_at, updated_at, plan_mode, forked_from, account_id, issue, start_meta, initiator_kind, worktree_origin) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)",
        params![
            id,
            project_id,
            role,
            parent_session_id,
            started_by,
            purpose,
            work_key,
            scope,
            title,
            provider,
            model,
            effort,
            autonomy,
            status,
            cwd,
            requested_worktree,
            branch,
            base_branch,
            root_thread_id,
            now,
            i64::from(plan_mode),
            forked_from,
            account_id,
            issue_json,
            start_meta_json,
            initiator_kind.as_str(),
            worktree_origin.as_str()
        ],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
        params![id, root_thread_id, now],
    )?;
    let created = crate::completion_checks::start_session_checks_on_conn(
        tx,
        get_session_on_conn(tx, &id)?,
        input,
    )?;
    let created_val = serialize_session_record_value(&created)?;
    let seq = append_event_on_conn(
        tx,
        Some(&id),
        "session.created",
        &json!({ "session": created_val }),
    )?;
    Ok((created, seq))
}

pub(crate) const COMPAT_STALE_WORKTREES_SQL: &str = "SELECT s.id, s.project_id, s.worktree_path, s.updated_at, s.pr \
     FROM sessions AS s \
     WHERE s.worktree_origin = 'desk_created' \
       AND s.archived_at IS NOT NULL \
       AND s.deleted_at IS NULL \
       AND s.worktree_removed_at IS NULL \
       AND s.worktree_retire_state = 'idle' \
       AND s.project_id IS NOT NULL \
       AND TRIM(COALESCE(s.project_id, '')) <> '' \
       AND TRIM(COALESCE(s.worktree_path, '')) <> '' \
       AND TRIM(COALESCE(s.af_run, '')) = '' \
       AND s.id NOT GLOB 'af:*' \
       AND s.updated_at <= ?1 \
       AND LOWER(s.status) NOT IN ('running', 'queued', 'starting', 'waiting') \
       AND NOT EXISTS ( \
           SELECT 1 FROM turns AS t \
           WHERE t.session_id = s.id \
             AND LOWER(t.status) IN ('running', 'queued', 'starting', 'waiting') \
       ) \
       AND (?2 IS NULL OR (s.updated_at, s.id) > (?2, ?3)) \
     ORDER BY s.updated_at ASC, s.id ASC \
     LIMIT 200";

pub(crate) fn has_open_pull_request(raw: Option<&str>) -> bool {
    raw.and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .is_some_and(|pr| {
            pr.get("state")
                .or_else(|| pr.get("prState"))
                .and_then(Value::as_str)
                .unwrap_or("open")
                .eq_ignore_ascii_case("open")
        })
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn mark_session_worktree_removed_on_conn(
    tx: &Connection,
    session_id: &str,
    now: &str,
) -> Result<SessionRecord, DbError> {
    let current = get_session_on_conn(tx, session_id)?;
    current.validate_wire_role()?;
    tx.execute(
        "UPDATE sessions SET worktree_removed_at = COALESCE(worktree_removed_at, ?2), \
         updated_at = ?2 WHERE id = ?1",
        params![session_id, now],
    )?;
    let updated = get_session_on_conn(tx, session_id)?;
    let updated_val = serialize_session_record_value(&updated)?;
    append_event_on_conn(
        tx,
        Some(session_id),
        "session.updated",
        &json!({ "session": updated_val }),
    )?;
    Ok(updated)
}

fn append_session_archived_on_conn(
    tx: &Connection,
    session: &SessionRecord,
) -> Result<i64, DbError> {
    let session_val = serialize_session_record_value(session)?;
    append_event_on_conn(
        tx,
        Some(&session.id),
        "session.archived",
        &json!({
            "sessionId": session.id,
            "projectId": session.project_id,
            "session": session_val,
        }),
    )
}

#[derive(Debug, Clone, Default)]
pub struct SessionPolicyMetaPatch {
    pub elevation_grant: Option<String>,
    pub blackbox: Option<bool>,
}

pub struct SessionTargetPatch<'a> {
    pub provider: &'a str,
    pub model: Option<&'a str>,
    pub account_id: Option<&'a str>,
}

impl DeskDb {
    fn resolve_public_session_git_branch(&self, input: &Value) -> Result<Option<String>, DbError> {
        let raw_start_meta = input.get("startMeta").or_else(|| input.get("start_meta"));
        let is_everyday = parse_create_session_mode(input, raw_start_meta)?
            .is_some_and(SessionModeKind::is_everyday);
        if is_everyday {
            return Ok(None);
        }
        let project_id = input
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let raw_role = input
            .get("role")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let effective_role = match raw_role {
            Some(r) => r,
            None if project_id.is_some() => "pm",
            None => "worker",
        };
        if effective_role.eq_ignore_ascii_case("pm")
            || effective_role.eq_ignore_ascii_case("orchestrator")
        {
            return Ok(None);
        }
        let requested_worktree = input
            .get("worktreePath")
            .or_else(|| input.get("worktree_path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let requested_cwd = input.get("cwd").and_then(Value::as_str).unwrap_or("");
        let project_path = if requested_worktree.is_none()
            && is_placeholder_session_cwd(requested_cwd)
            && let Some(pid) = project_id
        {
            let pid_owned = pid.to_string();
            self.with_conn(|conn| {
                conn.query_row(
                    "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                    params![pid_owned],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(DbError::from)
            })?
        } else {
            None
        };
        let effective_cwd = resolve_session_cwd_from_project(
            requested_worktree,
            requested_cwd,
            project_path.as_deref(),
        );
        if is_placeholder_session_cwd(&effective_cwd) {
            return Ok(None);
        }
        Ok(inspect_git_branch_or_head(Path::new(&effective_cwd)))
    }

    pub fn create_session(
        &self,
        input: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let detected_branch = self.resolve_public_session_git_branch(input)?;
        let git_refs = SessionGitRefs {
            branch: detected_branch.as_deref(),
            base_branch: None,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                create_session_on_conn_with_git_refs(
                    tx,
                    input,
                    data_dir.as_deref(),
                    &git_refs,
                    initiator,
                    None,
                )
            })
        })
    }

    pub fn create_derived_session(
        &self,
        input: &Value,
        branch: Option<&str>,
        base_branch: Option<&str>,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let git_refs = SessionGitRefs {
            branch,
            base_branch,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                create_session_on_conn_with_git_refs(
                    tx,
                    input,
                    data_dir.as_deref(),
                    &git_refs,
                    initiator,
                    None,
                )
            })
        })
    }

    pub fn create_derived_session_with_worktree(
        &self,
        input: &Value,
        branch: Option<&str>,
        base_branch: Option<&str>,
        initiator: UsageInitiatorKind,
        created: &CreatedWorktree,
    ) -> Result<(SessionRecord, i64), DbError> {
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let git_refs = SessionGitRefs {
            branch,
            base_branch,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                create_session_on_conn_with_git_refs(
                    tx,
                    input,
                    data_dir.as_deref(),
                    &git_refs,
                    initiator,
                    Some(created),
                )
            })
        })
    }

    pub fn sync_session_branch(&self, id: &str, branch: &str) -> Result<(), DbError> {
        let Some(clean) = normalize_git_ref_field(Some(branch)) else {
            return Ok(());
        };
        let sid = id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE sessions SET branch = ?2, updated_at = ?3 WHERE id = ?1",
                    params![sid, clean, now],
                )?;
                Ok(())
            })
        })
    }

    pub fn update_session(&self, id: &str, patch: &Value) -> Result<(SessionRecord, i64), DbError> {
        self.update_session_with_policy_meta(id, patch, None)
    }

    pub fn update_session_with_policy_meta(
        &self,
        id: &str,
        patch: &Value,
        policy_meta: Option<&SessionPolicyMetaPatch>,
    ) -> Result<(SessionRecord, i64), DbError> {
        self.update_session_with_target_check(id, patch, policy_meta, |_| Ok(()))
    }

    pub fn update_session_with_target_check(
        &self,
        id: &str,
        patch: &Value,
        policy_meta: Option<&SessionPolicyMetaPatch>,
        check_target: impl FnOnce(&SessionTargetPatch<'_>) -> Result<(), DbError>,
    ) -> Result<(SessionRecord, i64), DbError> {
        let sid = id.to_string();
        let patch_clone = patch.clone();
        let policy_meta_owned = policy_meta.cloned();
        let now = now_iso();
        let seq = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = ensure_session_mutable(tx, &sid)?;
                match patch_clone.get("role") {
                    None | Some(Value::Null) => {}
                    Some(Value::String(raw)) if !raw.trim().is_empty() => {
                        crate::models::validate_session_role(raw)?;
                    }
                    Some(_) => {
                        return Err(DbError::InvalidInput {
                            code: "invalid_session_role",
                            message: "Unsupported session role".to_string(),
                        });
                    }
                }
                let title = patch_clone
                    .get("title")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.title);
                let status = patch_clone
                    .get("status")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or(current.status);
                let current_norm_provider = normalize_session_provider_id(&current.provider)
                    .unwrap_or_else(|| current.provider.clone());
                let (provider, provider_changed) = match patch_clone.get("provider") {
                    None | Some(Value::Null) => (current.provider, false),
                    Some(Value::String(raw)) => {
                        let norm = patched_session_provider_id(raw, &current.provider)?;
                        let changed = norm != current_norm_provider;
                        (norm, changed)
                    }
                    Some(_) => {
                        return Err(DbError::InvalidInput {
                            code: "unknown_provider",
                            message: "Field 'provider' must be a known provider ID string"
                                .to_string(),
                        });
                    }
                };
                let prev_account_id = current.account_id.clone();
                let account_id = patch_optional_nullable_text(
                    &patch_clone,
                    &["accountId", "account_id"],
                    current.account_id,
                    Some("invalid_account_id"),
                )?;
                let model =
                    patch_optional_nullable_text(&patch_clone, &["model"], current.model, None)?;
                check_target(&SessionTargetPatch {
                    provider: &provider,
                    model: model.as_deref(),
                    account_id: account_id.as_deref(),
                })?;
                let effort =
                    patch_optional_nullable_text(&patch_clone, &["effort"], current.effort, None)?;
                let patched_autonomy = crate::settings::requested_autonomy(&patch_clone);
                let autonomy = patched_autonomy
                    .map(ToString::to_string)
                    .unwrap_or(current.autonomy);
                let patched_model_selection =
                    patch_clone.get("provider").is_some() || patch_clone.get("model").is_some();
                let patch_start_meta_grant = policy_meta_owned
                    .as_ref()
                    .and_then(|pm| pm.elevation_grant.as_deref());
                let patch_start_meta_blackbox = policy_meta_owned
                    .as_ref()
                    .and_then(|pm| pm.blackbox)
                    .filter(|bb| *bb);
                let compact_patch_present = patch_clone.get("autoCompactThresholdPercent").is_some()
                    || patch_clone.get("compactionThresholdPercent").is_some()
                    || patch_clone.get("autoCompactMode").is_some();
                let start_meta = if patched_autonomy.is_some()
                    || patched_model_selection
                    || patch_start_meta_grant.is_some()
                    || patch_start_meta_blackbox.is_some()
                    || compact_patch_present
                {
                    let mut meta = current
                        .start_meta
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
                    if patched_autonomy.is_some() {
                        meta = Some(crate::settings::with_autonomy_explicit_meta(
                            meta.as_ref(),
                            true,
                        ));
                    }
                    if patched_model_selection {
                        meta = Some(crate::settings::with_model_selection_explicit_meta(
                            meta.as_ref(),
                            true,
                        ));
                    }
                    if patch_start_meta_grant.is_some()
                        || patch_start_meta_blackbox.is_some()
                        || compact_patch_present
                    {
                        let mut map = meta
                            .and_then(|v| v.as_object().cloned())
                            .unwrap_or_default();
                        if let Some(grant) = patch_start_meta_grant {
                            map.insert(
                                "elevationGrant".to_string(),
                                Value::String(grant.to_string()),
                            );
                        }
                        if patch_start_meta_blackbox == Some(true) {
                            map.insert("blackbox".to_string(), Value::Bool(true));
                        }
                        if compact_patch_present {
                            apply_session_compaction_fields(&mut map, &patch_clone)?;
                        }
                        meta = Some(Value::Object(map));
                    }
                    meta.map(|val| serde_json::to_string(&val)).transpose()?
                } else {
                    current.start_meta
                };
                let progress = patch_clone
                    .get("progress")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.progress);
                let plan_mode = patch_clone
                    .get("planMode")
                    .and_then(Value::as_bool)
                    .unwrap_or(current.plan_mode);
                let account_changed = account_id != prev_account_id;
                let clear_resume = provider_changed || account_changed;
                tx.execute(
                    "UPDATE sessions SET title = ?2, status = ?3, provider = ?4, account_id = ?5, \
                     model = ?6, effort = ?7, autonomy = ?8, progress = ?9, plan_mode = ?10, \
                     resume_token = CASE WHEN ?11 != 0 THEN NULL ELSE resume_token END, \
                     start_meta = ?12, updated_at = ?13 WHERE id = ?1",
                    params![
                        sid,
                        title,
                        status,
                        provider,
                        account_id,
                        model,
                        effort,
                        autonomy,
                        progress,
                        i64::from(plan_mode),
                        i64::from(clear_resume),
                        start_meta,
                        now
                    ],
                )?;
                if clear_resume {
                    let anchor_key = format!("session_resume_anchor:{sid}");
                    let account_key = format!("session_resume_account:{sid}");
                    let reseed_key = format!("session_account_reseed:{sid}");
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                        params![anchor_key, account_key],
                    )?;
                    if !provider_changed {
                        forget_session_login_on_conn(tx, &sid, &provider)?;
                    }
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, '1', ?2) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![reseed_key, now],
                    )?;
                }
                let updated = crate::completion_checks::store_session_checks_input_on_conn(
                    tx,
                    get_session_on_conn(tx, &sid)?,
                    &patch_clone,
                )?;
                let updated_val = serialize_session_record_value(&updated)?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )
            })
        })?;
        Ok((self.get_session(id)?, seq))
    }

    pub fn record_session_compaction_event(
        &self,
        session_id: &str,
        is_manual: bool,
        reason: &str,
        threshold_owner: &str,
        threshold_tokens: Option<i64>,
        context_tokens: Option<i64>,
    ) -> Result<SessionCompactionCounts, DbError> {
        let sid = session_id.trim().to_string();
        let reason_str = reason.trim().to_string();
        let owner_str = threshold_owner.trim().to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let key = format!("session_compact_counts:{sid}");
                let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
                if is_manual {
                    counts.manual_compact_count = counts.manual_compact_count.saturating_add(1);
                    counts.manual_handoff_pending = true;
                } else {
                    counts.auto_compact_count = counts.auto_compact_count.saturating_add(1);
                    let is_desk_reseed = reason_str.eq_ignore_ascii_case("threshold_exceeded")
                        || reason_str.eq_ignore_ascii_case("desk_bot_window")
                        || reason_str.eq_ignore_ascii_case("desk_bot_threshold")
                        || reason_str.to_ascii_lowercase().starts_with("desk_");
                    let is_provider_signal = matches!(
                        reason_str.to_ascii_lowercase().as_str(),
                        "compact_boundary" | "context_token_drop" | "intra_turn_context_drop"
                    );
                    if reason_str == crate::idle_compaction::IDLE_COMPACTION_REASON {
                        counts.idle_compact_count = counts.idle_compact_count.saturating_add(1);
                    }
                    if is_desk_reseed {
                        counts.desk_compact_count = counts.desk_compact_count.saturating_add(1);
                    } else if is_provider_signal || owner_str.eq_ignore_ascii_case("provider") {
                        counts.provider_compact_count =
                            counts.provider_compact_count.saturating_add(1);
                    } else {
                        counts.desk_compact_count = counts.desk_compact_count.saturating_add(1);
                    }
                }
                counts.last_reason = (!reason_str.is_empty()).then_some(reason_str.clone());
                counts.last_threshold_owner = (!owner_str.is_empty()).then_some(owner_str.clone());
                counts.last_threshold_tokens = threshold_tokens;
                counts.last_context_tokens = context_tokens;
                write_compaction_counts_by_key_on_conn(tx, &key, &counts, now_ms)?;
                Ok(counts)
            })
        })
    }

    pub fn has_session_manual_compact_handoff_pending(
        &self,
        session_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(read_session_compaction_counts_on_conn(conn, session_id)?.manual_handoff_pending)
        })
    }

    pub fn clear_session_manual_compact_handoff_pending(
        &self,
        session_id: &str,
    ) -> Result<bool, DbError> {
        let sid = session_id.trim().to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let key = format!("session_compact_counts:{sid}");
                let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
                if !counts.manual_handoff_pending {
                    return Ok(false);
                }
                counts.manual_handoff_pending = false;
                let encoded = serde_json::to_string(&counts)?;
                tx.execute(
                    "UPDATE desk_flags SET value = ?2 WHERE key = ?1",
                    params![key, encoded],
                )?;
                Ok(true)
            })
        })
    }

    pub fn is_session_manual_compact_noop(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| is_manual_compact_noop_on_conn(conn, session_id))
    }

    pub fn record_bot_provider_compaction_event(
        &self,
        bot_id: &str,
        conversation_id: &str,
        turn_id: &str,
        is_routine: bool,
        reason: &str,
        context_tokens: Option<i64>,
    ) -> Result<(SessionCompactionCounts, bool), DbError> {
        let raw_bot_id = bot_id.trim().to_string();
        let conv_id = conversation_id.trim().to_string();
        let tid = turn_id.trim().to_string();
        let reason_str = reason.trim().to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let canonical_bot = canonical_bot_id_on_conn(tx, &raw_bot_id)?;
                let effective_conv = if conv_id.is_empty() {
                    crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                        tx,
                        &canonical_bot,
                    )?
                } else {
                    conv_id.clone()
                };
                let key = if is_routine {
                    bot_routine_compact_counts_key(&canonical_bot, &effective_conv)
                } else {
                    bot_conv_compact_counts_key(&canonical_bot, &effective_conv)
                };
                let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
                if !push_recorded_provider_turn_id(&mut counts, &tid) {
                    return Ok((counts, false));
                }
                counts.auto_compact_count = counts.auto_compact_count.saturating_add(1);
                counts.provider_compact_count = counts.provider_compact_count.saturating_add(1);
                counts.last_reason = (!reason_str.is_empty()).then_some(reason_str.clone());
                counts.last_threshold_owner = Some("provider".to_string());
                counts.last_context_tokens = context_tokens;
                write_compaction_counts_by_key_on_conn(tx, &key, &counts, now_ms)?;
                Ok((counts, true))
            })
        })
    }

    pub fn record_session_provider_compaction_event_dedup(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        context_tokens: Option<i64>,
    ) -> Result<(SessionCompactionCounts, bool), DbError> {
        let sid = session_id.trim().to_string();
        let tid = turn_id.trim().to_string();
        let reason_str = reason.trim().to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let key = format!("session_compact_counts:{sid}");
                let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
                if !push_recorded_provider_turn_id(&mut counts, &tid) {
                    return Ok((counts, false));
                }
                counts.auto_compact_count = counts.auto_compact_count.saturating_add(1);
                counts.provider_compact_count = counts.provider_compact_count.saturating_add(1);
                counts.last_reason = (!reason_str.is_empty()).then_some(reason_str.clone());
                counts.last_threshold_owner = Some("provider".to_string());
                counts.last_context_tokens = context_tokens;
                write_compaction_counts_by_key_on_conn(tx, &key, &counts, now_ms)?;
                Ok((counts, true))
            })
        })
    }

    pub fn set_session_archived(
        &self,
        id: &str,
        archived: bool,
    ) -> Result<(SessionRecord, i64), DbError> {
        let sid = id.to_string();
        let now = now_iso();
        let seq = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = get_session_on_conn(tx, &sid)?;
                let wire_role = current.validate_wire_role()?;
                let archived_val = archived.then(|| now.clone());
                let ended_val = archived.then(|| now.clone());
                let status = if archived { "archived" } else { "idle" };
                if !archived {
                    if matches!(wire_role, SessionWireRole::Pm | SessionWireRole::Orchestrator) {
                        return Err(DbError::Conflict {
                            code: "role_session_archived",
                            message: format!("Role session {sid} cannot be unarchived"),
                        });
                    }
                    if let Some(pid) = current
                        .project_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let project_archived = tx
                            .query_row(
                                "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                                [pid],
                                |r| r.get::<_, Option<String>>(0),
                            )
                            .optional()?
                            .flatten()
                            .is_some_and(|v| !v.trim().is_empty());
                        if project_archived {
                            return Err(DbError::Conflict {
                                code: "project_archived",
                                message: format!("Project {pid} is archived"),
                            });
                        }
                    }
                    ensure_session_worktree_available_on_conn(tx, &sid)?;
                    if worktree_was_replaced_on_conn(tx, &current)? {
                        return Err(DbError::Conflict {
                            code: "worktree_identity_mismatch",
                            message: "The worktree directory was replaced; refusing to reattach session".to_string(),
                        });
                    }
                }
                tx.execute(
                    "UPDATE sessions SET archived_at = ?2, ended_at = COALESCE(ended_at, ?3), \
                     status = ?4, updated_at = CASE WHEN ?6 = 1 THEN ?5 ELSE updated_at END, \
                     worktree_retire_state = CASE WHEN ?6 = 0 AND worktree_retire_state = 'pending' THEN 'idle' ELSE worktree_retire_state END \
                     WHERE id = ?1",
                    params![sid, archived_val, ended_val, status, now, i64::from(archived)],
                )?;
                if archived {
                    crate::archived_turns::end_running_turns_on_conn(tx, &sid, &now)?;
                    close_limit_resume_on_conn(tx, &sid, LimitResumeReason::Stopped)?;
                }
                let updated = get_session_on_conn(tx, &sid)?;
                let updated_val = serialize_session_record_value(&updated)?;
                let seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val, "archived": archived }),
                )?;
                if archived {
                    crate::completion_checks::record_stop_for_session_on_conn(
                        tx,
                        &sid,
                        crate::completion_checks::STOP_CANCEL,
                        Some(crate::completion_checks::STOP_CANCEL),
                        true,
                        &now,
                    )?;
                    return append_session_archived_on_conn(tx, &updated);
                }
                Ok(seq)
            })
        })?;
        Ok((self.get_session(id)?, seq))
    }

    /// Lists non-removed session worktrees inactive since `cutoff_iso` without open pull requests.
    pub fn list_stale_inactive_session_worktrees(
        &self,
        cutoff_iso: &str,
    ) -> Result<Vec<(String, Option<String>, String)>, DbError> {
        const PAGE_SIZE: usize = 200;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(COMPAT_STALE_WORKTREES_SQL)?;
            let mut candidates = Vec::new();
            let mut last_updated: Option<String> = None;
            let mut last_id: Option<String> = None;
            while candidates.len() < PAGE_SIZE {
                let page: Vec<StaleWorktreeRow> = stmt
                    .query_map(
                        params![cutoff_iso, last_updated.as_deref(), last_id.as_deref()],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, Option<String>>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, String>(3)?,
                                r.get::<_, Option<String>>(4)?,
                            ))
                        },
                    )?
                    .collect::<Result<Vec<_>, _>>()?;
                let fetched = page.len();
                let Some((_, _, _, page_last_updated, page_last_id)) = page.last().map(|r| {
                    (
                        r.0.clone(),
                        r.1.clone(),
                        r.2.clone(),
                        r.3.clone(),
                        r.0.clone(),
                    )
                }) else {
                    break;
                };
                for (id, project_id, wt_path, _updated_at, pr_raw) in page {
                    if !has_open_pull_request(pr_raw.as_deref()) {
                        candidates.push((id, project_id, wt_path));
                        if candidates.len() >= PAGE_SIZE {
                            break;
                        }
                    }
                }
                if fetched < PAGE_SIZE {
                    break;
                }
                last_updated = Some(page_last_updated);
                last_id = Some(page_last_id);
            }
            Ok(candidates)
        })
    }

    /// Marks a session's linked worktree as removed on disk.
    #[cfg(any(test, feature = "test-support"))]
    pub fn mark_session_worktree_removed(&self, id: &str) -> Result<SessionRecord, DbError> {
        let now = now_iso();
        self.with_write_tx(|tx| mark_session_worktree_removed_on_conn(tx, id, &now))
    }

    /// Finds other sessions with `worktree_removed_at IS NULL` referencing `worktree_path` (including symlink aliases while the directory still exists on disk).
    pub fn find_sessions_referencing_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<Vec<String>, DbError> {
        let sid = session_id.to_string();
        let Some(target) = normalize_worktree_path_key(worktree_path) else {
            return Ok(Vec::new());
        };
        let target_canon = std::fs::canonicalize(&target).ok();
        let target_basename = target_canon
            .as_deref()
            .and_then(std::path::Path::file_name)
            .or_else(|| std::path::Path::new(&target).file_name())
            .map(ToOwned::to_owned);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, worktree_path, cwd FROM sessions \
                 WHERE id != ?1 \
                   AND worktree_removed_at IS NULL \
                   AND (TRIM(COALESCE(worktree_path, '')) != '' OR TRIM(COALESCE(cwd, '')) != '')",
            )?;
            let mut rows = stmt.query([&sid])?;
            let mut peer_ids = Vec::new();
            while let Some(row) = rows.next()? {
                let peer_id: String = row.get(0)?;
                let wt_col: Option<String> = row.get(1)?;
                let cwd_col: String = row.get(2)?;
                let matched = wt_col.as_deref().is_some_and(|p| {
                    worktree_path_matches_with_symlink_aliases(
                        p,
                        &target,
                        target_canon.as_deref(),
                        target_basename.as_deref(),
                    )
                }) || worktree_path_matches_with_symlink_aliases(
                    &cwd_col,
                    &target,
                    target_canon.as_deref(),
                    target_basename.as_deref(),
                );
                if matched {
                    peer_ids.push(peer_id);
                }
            }
            Ok(peer_ids)
        })
    }

    /// Marks `worktree_removed_at` on `session_id`, any pre-resolved peer session IDs, and any other sessions lexically referencing `worktree_path`.
    pub fn mark_worktree_removed_for_path(
        &self,
        session_id: &str,
        worktree_path: &str,
        pre_resolved_peer_ids: &[String],
    ) -> Result<SessionRecord, DbError> {
        let sid = session_id.to_string();
        let target = normalize_worktree_path_key(worktree_path);
        let target_canon = target
            .as_deref()
            .and_then(|t| std::fs::canonicalize(t).ok());
        let target_basename = target
            .as_deref()
            .and_then(|t| std::path::Path::new(t).file_name().map(ToOwned::to_owned));
        let pre_resolved = pre_resolved_peer_ids.to_vec();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = get_session_on_conn(tx, &sid)?;
                current.validate_wire_role()?;
                tx.execute(
                    "UPDATE sessions SET worktree_removed_at = COALESCE(worktree_removed_at, ?2), \
                     updated_at = ?2 WHERE id = ?1",
                    params![sid, now],
                )?;
                let mut peer_ids: Vec<String> = Vec::new();
                for pid in &pre_resolved {
                    if pid != &sid && !peer_ids.contains(pid) {
                        peer_ids.push(pid.clone());
                    }
                }
                if let Some(ref norm_target) = target {
                    let mut stmt = tx.prepare(
                        "SELECT id, worktree_path, cwd FROM sessions \
                         WHERE id != ?1 \
                           AND worktree_removed_at IS NULL \
                           AND (TRIM(COALESCE(worktree_path, '')) != '' OR TRIM(COALESCE(cwd, '')) != '')",
                    )?;
                    let mut rows = stmt.query([&sid])?;
                    while let Some(row) = rows.next()? {
                        let peer_id: String = row.get(0)?;
                        let wt_col: Option<String> = row.get(1)?;
                        let cwd_col: String = row.get(2)?;
                        let matched = wt_col.as_deref().is_some_and(|p| {
                            worktree_path_matches_precomputed(
                                p,
                                norm_target,
                                target_canon.as_deref(),
                                target_basename.as_deref(),
                            )
                        }) || worktree_path_matches_precomputed(
                            &cwd_col,
                            norm_target,
                            target_canon.as_deref(),
                            target_basename.as_deref(),
                        );
                        if matched && !peer_ids.contains(&peer_id) {
                            peer_ids.push(peer_id);
                        }
                    }
                }
                for peer_id in peer_ids {
                    let updated_peer = tx.execute(
                        "UPDATE sessions SET worktree_removed_at = COALESCE(worktree_removed_at, ?2), \
                         updated_at = ?2 WHERE id = ?1 AND worktree_removed_at IS NULL",
                        params![peer_id, now],
                    )?;
                    if updated_peer > 0 {
                        let peer_updated = get_session_on_conn(tx, &peer_id)?;
                        if peer_updated.validate_wire_role().is_ok() {
                            let peer_updated_val = serialize_session_record_value(&peer_updated)?;
                            append_event_on_conn(
                                tx,
                                Some(&peer_id),
                                "session.updated",
                                &json!({ "session": peer_updated_val }),
                            )?;
                        }
                    }
                }
                let updated = get_session_on_conn(tx, &sid)?;
                let updated_val = serialize_session_record_value(&updated)?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                Ok(updated)
            })
        })
    }

    /// Returns `true` when another live (`archived_at IS NULL`) session with `worktree_removed_at IS NULL` still references `worktree_path` via `worktree_path` or `cwd`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn has_other_live_session_in_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        let Some(target) = normalize_worktree_path_key(worktree_path) else {
            return Ok(false);
        };
        let target_canon = std::fs::canonicalize(&target).ok();
        let target_basename = target_canon
            .as_deref()
            .and_then(std::path::Path::file_name)
            .or_else(|| std::path::Path::new(&target).file_name())
            .map(ToOwned::to_owned);
        self.with_conn(|conn| {
            let direct_match: bool = conn.query_row(
                "SELECT EXISTS( \
                 SELECT 1 FROM sessions \
                 WHERE id != ?1 \
                   AND archived_at IS NULL \
                   AND worktree_removed_at IS NULL \
                   AND (RTRIM(TRIM(COALESCE(worktree_path, '')), '/\\') = ?2 \
                        OR RTRIM(TRIM(COALESCE(cwd, '')), '/\\') = ?2) \
                 )",
                params![sid, target],
                |r| r.get(0),
            )?;
            if direct_match {
                return Ok(true);
            }
            let Some(ref canon_target) = target_canon else {
                return Ok(false);
            };
            let mut stmt = conn.prepare(
                "SELECT worktree_path, cwd FROM sessions \
                 WHERE id != ?1 \
                   AND archived_at IS NULL \
                   AND worktree_removed_at IS NULL \
                   AND (TRIM(COALESCE(worktree_path, '')) != '' OR TRIM(COALESCE(cwd, '')) != '')",
            )?;
            let mut rows = stmt.query([&sid])?;
            while let Some(row) = rows.next()? {
                let wt_col: Option<String> = row.get(0)?;
                let cwd_col: String = row.get(1)?;
                if wt_col.as_deref().is_some_and(|p| {
                    worktree_path_matches_with_symlink_aliases(
                        p,
                        &target,
                        Some(canon_target.as_path()),
                        target_basename.as_deref(),
                    )
                }) || worktree_path_matches_with_symlink_aliases(
                    &cwd_col,
                    &target,
                    Some(canon_target.as_path()),
                    target_basename.as_deref(),
                ) {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn append_session_turn_message(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_with_model(
            session_id,
            action,
            body,
            None,
            &TurnEffortPatch::Unchanged,
            origin,
        )
    }

    pub fn turn_subscription_model(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<ChatTurnModel>, DbError> {
        self.with_conn(|conn| turn_model_on_conn(conn, session_id, turn_id))
    }

    pub fn turn_effort_patch(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<TurnEffortPatch, DbError> {
        self.with_conn(|conn| turn_effort_patch_on_conn(conn, session_id, turn_id))
    }

    fn validate_session_turn_action(action: &str) -> Result<(), DbError> {
        match action {
            "messages" | "message" | "send" | "steer" | "respond" | "interrupt" | "stop"
            | "compact" => Ok(()),
            _ => Err(DbError::InvalidInput {
                code: "unsupported_turn_action",
                message: format!("Unsupported session turn action: {action}"),
            }),
        }
    }

    pub fn append_session_turn_with_model(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        selection: Option<&ChatTurnModel>,
        effort_patch: &TurnEffortPatch,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_guarded(
            session_id,
            action,
            body,
            (selection, effort_patch),
            None,
            origin,
        )
    }

    pub fn append_session_turn_guarded(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (Option<&ChatTurnModel>, &TurnEffortPatch),
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            action,
            body,
            models,
            (role_guard, None, None, None, None, false),
            origin,
        )
    }

    pub fn append_initial_session_turn(
        &self,
        session_id: &str,
        body: &Value,
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        force: Option<&conflicts::Force>,
        owner: Option<&str>,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            "messages",
            body,
            (None, &TurnEffortPatch::Unchanged),
            (
                role_guard,
                None,
                None,
                Some(InitialTurnConflict { force, owner }),
                None,
                false,
            ),
            TurnOrigin::Owner,
        )
    }

    pub fn append_session_turn_narrowing_prior(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (Option<&ChatTurnModel>, &TurnEffortPatch),
        (role_guard, prior, publish, calls_bot): SessionTurnNarrowContext<'_, '_, '_, '_>,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            action,
            body,
            models,
            (role_guard, Some(prior), publish, None, None, calls_bot),
            origin,
        )
    }

    pub(crate) fn append_session_turn_resuming(
        &self,
        session_id: &str,
        body: &Value,
        failed_turn_id: &str,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            "messages",
            body,
            (None, &TurnEffortPatch::Unchanged),
            (None, None, None, None, Some(failed_turn_id), false),
            origin,
        )
    }

    fn append_session_turn_inner(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        (selection, effort_patch): (Option<&ChatTurnModel>, &TurnEffortPatch),
        context: SessionTurnInnerContext<'_, '_, '_, '_>,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        let (role_guard, prior, publish, initial_conflict, resumed_turn_id, calls_bot) = context;
        Self::validate_session_turn_action(action)?;
        let sid = session_id.to_string();
        let act = action.to_string();
        let payload = body.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let is_stop = matches!(act.as_str(), "interrupt" | "stop");
                let session = ensure_session_mutable_inner(tx, &sid, is_stop)?;
                if !is_stop && (session.archived_at.is_some() || session.status == "archived") {
                    return Err(DbError::Conflict {
                        code: "session_archived",
                        message: format!("Session {sid} is archived"),
                    });
                }
                if !matches!(act.as_str(), "interrupt" | "stop" | "compact") {
                    ensure_session_worktree_available_on_conn(tx, &sid)?;
                    crate::pm_swarm::guard_role_turn_on_conn(tx, &sid, &session.role, role_guard)?;
                }
                let thread_id = payload
                    .get("threadId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .or(session.root_thread_id.clone())
                    .unwrap_or_else(|| sid.clone());
                if act == "compact" && is_manual_compact_noop_on_conn(tx, &sid)? {
                    let last_seq: i64 = tx.query_row(
                        "SELECT MAX(seq) FROM (
                             SELECT COALESCE(MAX(seq), 0) AS seq FROM events WHERE session_id = ?1
                             UNION ALL
                             SELECT COALESCE(seq, 0) AS seq FROM session_event_head WHERE session_id = ?1
                         )",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    let has_queued: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('queued', 'running', 'starting'))",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    let compact_status = if session.status != "idle" && has_queued {
                        "queued"
                    } else {
                        "idle"
                    };
                    return Ok(json!({
                        "ok": true,
                        "seq": last_seq,
                        "sessionId": sid,
                        "threadId": thread_id,
                        "turnId": Value::Null,
                        "itemId": Value::Null,
                        "status": compact_status,
                        "duplicate": true
                    }));
                }
                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, thread_id, now],
                )?;

                if matches!(act.as_str(), "interrupt" | "stop" | "compact") {
                    close_limit_resume_on_conn(tx, &sid, LimitResumeReason::Stopped)?;
                }
                if matches!(act.as_str(), "interrupt" | "stop") {
                    record_dropped_turns(tx, &sid, &now)?;
                    let interrupt_reason = (origin == TurnOrigin::Host)
                        .then(|| {
                            body.get("reason")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        })
                        .flatten();
                    let interrupt_error = interrupt_reason.map(|code| {
                        let msg = body
                            .get("message")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Turn interrupted by policy stop");
                        json!({ "code": code, "message": msg })
                    });
                    let interrupt_error_json = interrupt_error
                        .as_ref()
                        .and_then(|v| serde_json::to_string(v).ok());
                    let last_open_turn: Option<(String, String)> = tx
                        .query_row(
                            "SELECT id, thread_id FROM turns \
                             WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued') \
                             ORDER BY started_at DESC, rowid DESC LIMIT 1",
                            [&sid],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    tx.execute(
                        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2), \
                         error = COALESCE(?3, error) \
                         WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued')",
                        params![sid, now, interrupt_error_json],
                    )?;
                    finalize_aborted_subagents_on_conn(tx, Some(&sid), &now)?;
                    crate::completion_checks::record_stop_for_session_on_conn(
                        tx,
                        &sid,
                        crate::completion_checks::STOP_CANCEL,
                        Some(crate::completion_checks::STOP_CANCEL),
                        true,
                        &now,
                    )?;
                    let new_status = if act == "stop" { "stopped" } else { "idle" };
                    tx.execute(
                        "UPDATE sessions SET status = ?2, updated_at = ?3 WHERE id = ?1",
                        params![sid, new_status, now],
                    )?;
                    let updated = get_session_on_conn(tx, &sid)?;
                    let eff_thread_id = last_open_turn
                        .as_ref()
                        .map(|(_, tid)| tid.clone())
                        .unwrap_or_else(|| thread_id.clone());
                    let turn_id_val = last_open_turn
                        .as_ref()
                        .map(|(tid, _)| Value::String(tid.clone()))
                        .unwrap_or(Value::Null);
                    let turn_payload = last_open_turn.as_ref().map(|(tid, th_id)| {
                        let mut tp = json!({
                            "id": tid,
                            "sessionId": sid,
                            "threadId": th_id,
                            "status": "interrupted",
                            "completedAt": now
                        });
                        if let Some(err) = &interrupt_error {
                            tp["error"] = err.clone();
                        }
                        if let Some(code) = interrupt_reason {
                            tp["reason"] = Value::String(code.to_string());
                        }
                        tp
                    });
                    let mut completed_payload = json!({
                        "type": "turn.completed",
                        "sessionId": sid,
                        "threadId": eff_thread_id,
                        "turnId": turn_id_val,
                        "turn": turn_payload,
                        "interrupted": true
                    });
                    if let Some(code) = interrupt_reason {
                        completed_payload["reason"] = Value::String(code.to_string());
                    }
                    if let Some(err) = &interrupt_error {
                        completed_payload["error"] = err.clone();
                    }
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "agent.turn.completed",
                        &completed_payload,
                    )?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    let seq = append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.updated",
                        &json!({ "session": updated_val }),
                    )?;
                    return Ok(json!({
                        "ok": true,
                        "seq": seq,
                        "sessionId": sid,
                        "threadId": eff_thread_id,
                        "turnId": turn_id_val,
                        "itemId": Value::Null,
                        "status": new_status
                    }));
                }

                if act == "compact" {
                    let last_open_turn = interrupt_running_turn_on_tx(tx, &sid, &now)?;
                    crate::completion_checks::record_stop_for_session_on_conn(
                        tx,
                        &sid,
                        crate::completion_checks::STOP_CANCEL,
                        Some(crate::completion_checks::STOP_CANCEL),
                        true,
                        &now,
                    )?;
                    tx.execute(
                        "UPDATE sessions SET \
                         status = CASE \
                         WHEN status != 'idle' \
                         AND EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status = 'queued') THEN 'queued' \
                         ELSE 'idle' END, \
                         resume_token = NULL, updated_at = ?2 WHERE id = ?1",
                        params![sid, now],
                    )?;
                    let anchor_key = format!("session_resume_anchor:{sid}");
                    let account_key = format!("session_resume_account:{sid}");
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                        params![anchor_key, account_key],
                    )?;
                    let eff_thread_id = last_open_turn
                        .as_ref()
                        .map(|(_, tid)| tid.clone())
                        .unwrap_or_else(|| thread_id.clone());
                    let turn_id_val = last_open_turn
                        .as_ref()
                        .map(|(tid, _)| Value::String(tid.clone()))
                        .unwrap_or(Value::Null);
                    let updated = get_session_on_conn(tx, &sid)?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    let seq = append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.updated",
                        &json!({ "session": updated_val }),
                    )?;
                    return Ok(json!({
                        "ok": true,
                        "seq": seq,
                        "sessionId": sid,
                        "threadId": eff_thread_id,
                        "turnId": turn_id_val,
                        "itemId": Value::Null,
                        "status": updated.status
                    }));
                }

                let text = extract_message_text(&payload);
                let attachments = extract_message_attachments(&payload);
                if text.trim().is_empty() && attachments.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "empty_message",
                        message: "Message text or attachment is required".to_string(),
                    });
                }
                let client_message_id = extract_client_message_id(&payload)?;
                if let Some(cmid) = client_message_id.as_deref()
                    && let Some(existing) =
                        find_turn_by_client_message_id_on_conn(tx, &sid, cmid)?
                {
                    let existing_applied_quotes =
                        crate::conversation_recall::check_client_message_idempotency(
                            &existing.data_raw,
                            &text,
                            &payload,
                        )?;
                    let last_seq: i64 = tx.query_row(
                        "SELECT MAX(seq) FROM (
                             SELECT COALESCE(MAX(seq), 0) AS seq FROM events WHERE session_id = ?1
                             UNION ALL
                             SELECT COALESCE(seq, 0) AS seq FROM session_event_head WHERE session_id = ?1
                         )",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    let mut dup_resp = json!({
                        "ok": true,
                        "duplicate": true,
                        "seq": last_seq,
                        "sessionId": sid,
                        "threadId": existing.thread_id,
                        "turnId": existing.turn_id,
                        "itemId": existing.item_id,
                        "clientMessageId": cmid,
                        "status": existing.status
                    });
                    if let Some(applied) = existing_applied_quotes {
                        dup_resp["appliedQuotes"] = applied;
                    }
                    return Ok(dup_resp);
                }

                if let Some(initial) = &initial_conflict {
                    conflicts::check_initial_turn(tx, &sid, initial.owner, initial.force)?;
                } else if session.status == "idle" {
                    let has_prior_turn: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1)",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    if !has_prior_turn {
                        conflicts::check_initial_turn(tx, &sid, None, None)?;
                    }
                }

                crate::completion_checks::record_stop_for_session_on_conn(
                    tx,
                    &sid,
                    crate::completion_checks::STOP_USER_MESSAGE,
                    Some(crate::completion_checks::STOP_USER_MESSAGE),
                    false,
                    &now,
                )?;

                let (should_queue, interrupt_queued) = match act.as_str() {
                    "messages" => {
                        let when_busy_raw = payload
                            .get("whenBusy")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_ascii_lowercase);
                        let when_busy = match when_busy_raw.as_deref() {
                            None => WhenBusyMode::Queue,
                            Some(other) => WhenBusyMode::from_wire_str(other).ok_or_else(|| {
                                DbError::InvalidInput {
                                    code: "invalid_when_busy",
                                    message: format!("Invalid whenBusy value: {other}"),
                                }
                            })?,
                        };
                        let has_active_turn: bool = tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued'))",
                            [&sid],
                            |r| r.get(0),
                        )?;
                        match when_busy {
                            WhenBusyMode::Queue => (has_active_turn, false),
                            WhenBusyMode::Reject => {
                                if has_active_turn {
                                    return Err(DbError::Conflict {
                                        code: "turn_running",
                                        message: "A turn is already active".to_string(),
                                    });
                                }
                                (false, false)
                            }
                            WhenBusyMode::Steer => (false, false),
                            WhenBusyMode::Interrupt => (false, true),
                        }
                    }
                    "steer" => (false, false),
                    "message" | "send" | "respond" => (false, true),
                    _ => {
                        return Err(DbError::InvalidInput {
                            code: "unsupported_turn_action",
                            message: format!("Unsupported session turn action: {act}"),
                        });
                    }
                };

                if let Some(prior) = prior {
                    narrow_prior_flag_on_tx(tx, prior)?;
                }

                if !should_queue {
                    let interrupt_sql = if interrupt_queued {
                        record_dropped_turns(tx, &sid, &now)?;
                        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2) \
                         WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued')"
                    } else {
                        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2) \
                         WHERE session_id = ?1 AND status IN ('running', 'starting')"
                    };
                    if tx.execute(interrupt_sql, params![sid, now])? > 0 {
                        finalize_aborted_subagents_on_conn(tx, Some(&sid), &now)?;
                    }
                }

                let turn_id = new_uuid();
                let item_id = new_uuid();
                let turn_status = if should_queue { "queued" } else { "running" };

                match resumed_turn_id {
                    Some(failed_turn_id) => take_limit_resume_on_conn(tx, &sid, failed_turn_id)?,
                    None => clear_limit_resume_on_conn(tx, &sid)?,
                }
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![sid, turn_id, thread_id, turn_status, now, act],
                )?;
                let bound_turn_value = role_guard
                    .and_then(|g| g.binding.as_ref())
                    .map(|(_, raw_sha256)| raw_sha256.as_str())
                    .or_else(|| {
                        payload
                            .get("materialRef")
                            .filter(|v| !v.is_null())
                            .map(|v| {
                                v.get("sha256")
                                    .and_then(Value::as_str)
                                    .unwrap_or("material_ref")
                            })
                    });
                let is_bound_queued = should_queue && bound_turn_value.is_some();
                if should_queue && let Some(bound_val) = bound_turn_value {
                    crate::write::set_policy_flag_on_tx(
                        tx,
                        &home_bound_turn_flag_key(&sid, &turn_id),
                        bound_val,
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                }
                let next_pos: i64 = tx.query_row(
                    NEXT_ITEM_POSITION_SQL,
                    [&sid],
                    |r| r.get(0),
                )?;
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "user_message",
                    "status": "completed",
                    "input": {
                        "text": text,
                        "attachments": attachments
                    }
                });
                if origin == TurnOrigin::Owner {
                    item_json["input"]["origin"] = Value::String("owner".to_string());
                }
                if let Some(cmid) = client_message_id.as_deref() {
                    item_json["clientMessageId"] = Value::String(cmid.to_string());
                }
                if let Some(quote_refs) = payload.get("quoteRefs").and_then(Value::as_array)
                    && !quote_refs.is_empty()
                {
                    let validated_refs =
                        crate::conversation_recall::parse_and_validate_quote_refs(
                            &Value::Array(quote_refs.clone()),
                        )?;
                    let canonical_refs =
                        crate::conversation_recall::canonicalize_quote_refs(validated_refs);
                    let applied_quotes: Vec<crate::conversation_recall::AppliedQuoteRecord> =
                        canonical_refs
                            .iter()
                            .map(|r| crate::conversation_recall::AppliedQuoteRecord {
                                session_id: r.session_id.clone(),
                                item_id: r.item_id.clone(),
                                content_revision: r.content_revision,
                                promoted_to_memory: false,
                            })
                            .collect();
                    item_json["quoteRefs"] = serde_json::to_value(&canonical_refs)?;
                    item_json["appliedQuotes"] = serde_json::to_value(&applied_quotes)?;
                }
                let exclude_memory_ids = crate::approved_recall::parse_exclude_memory_ids(
                    payload.get("excludeMemoryIds"),
                )?;
                if !exclude_memory_ids.is_empty() {
                    item_json["excludeMemoryIds"] = serde_json::to_value(&exclude_memory_ids)?;
                }
                if let Some(material) = crate::material_refs::MaterialRef::from_payload(&payload)? {
                    item_json[crate::material_refs::MATERIAL_REF_KEY] =
                        serde_json::to_value(&material)?;
                }
                if let Some(selected) = selection {
                    item_json["subscriptionModel"] = serde_json::to_value(selected)?;
                    if calls_bot && (selected.account_id.is_some() || selected.picks_host_login()) {
                        write_bot_turn_login_on_conn(
                            tx,
                            &sid,
                            &turn_id,
                            &selected.provider,
                            selected.account_id.as_deref(),
                        )?;
                    }
                    if !should_queue {
                        selected.apply(tx, &sid, calls_bot)?;
                    }
                } else if *effort_patch != TurnEffortPatch::Unchanged {
                    item_json["turnEffortPatch"] = serde_json::to_value(effort_patch)?;
                    if !should_queue {
                        effort_patch.apply(tx, &sid)?;
                    }
                }
                let data_json = serde_json::to_string(&item_json)?;
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'user_message', 'completed', ?6, ?7, ?7)",
                    params![sid, item_id, thread_id, turn_id, next_pos, data_json, now],
                )?;
                upsert_item_search_on_conn(tx, &sid, &item_id, "user_message", &item_json)?;

                let derived_title = if session
                    .title
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|t| !t.is_empty())
                {
                    None
                } else {
                    derive_first_line_title(&text)
                };
                if should_queue {
                    tx.execute(
                        "UPDATE sessions SET \
                         title = COALESCE(NULLIF(TRIM(title), ''), ?2), \
                         updated_at = ?3 WHERE id = ?1",
                        params![sid, derived_title, now],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE sessions SET status = 'running', \
                         title = COALESCE(NULLIF(TRIM(title), ''), ?2), \
                         updated_at = ?3 WHERE id = ?1",
                        params![sid, derived_title, now],
                    )?;
                }
                let updated = get_session_on_conn(tx, &sid)?;
                if !should_queue {
                    let turn_json = json!({
                        "id": turn_id,
                        "sessionId": sid,
                        "threadId": thread_id,
                        "status": "running",
                        "startedAt": now,
                        "kind": act
                    });
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "agent.turn.started",
                        &json!({
                            "type": "turn.started",
                            "sessionId": sid,
                            "threadId": thread_id,
                            "turnId": turn_id,
                            "turn": turn_json
                        }),
                    )?;
                } else if origin == TurnOrigin::Owner {
                    let mut queued_message = json!({
                        "id": queued_owner_message_id(&turn_id),
                        "sessionId": sid,
                        "input": item_json["input"],
                        "from": "user",
                        "createdAt": now
                    });
                    if is_bound_queued {
                        queued_message["editable"] = json!(false);
                    }
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "message.queued",
                        &json!({ "message": queued_message }),
                    )?;
                }
                if !should_queue || origin != TurnOrigin::Owner {
                    record_delivered_input(tx, &sid, &thread_id, &turn_id, &item_json)?;
                }
                let updated_val = serialize_session_record_value(&updated)?;
                let mut seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                if let Some(initial) = &initial_conflict {
                    if let Some(force) = initial.force {
                        seq = conflicts::finish_force(tx, force, &sid)?.unwrap_or(seq);
                    } else {
                        conflicts::dismiss_replaced(
                            tx,
                            updated.project_id.as_deref(),
                            initial.owner,
                            &payload,
                        )?;
                    }
                }
                let mut response = json!({
                    "ok": true,
                    "seq": seq,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "itemId": item_id,
                    "status": turn_status
                });
                if let Some(cmid) = client_message_id {
                    response["clientMessageId"] = Value::String(cmid);
                }
                if let Some(applied_quotes) = item_json.get("appliedQuotes").and_then(Value::as_array)
                    && !applied_quotes.is_empty()
                {
                    response["appliedQuotes"] = Value::Array(applied_quotes.clone());
                }
                if let Some(publish) = publish {
                    publish()?;
                }
                Ok(response)
            })
        })
    }

    pub fn is_session_turn_queued(&self, session_id: &str, turn_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let status: Option<String> = conn
                .query_row(
                    "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                    params![session_id, turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(status.as_deref() == Some("queued"))
        })
    }

    pub fn register_artifact(
        &self,
        input: &crate::write_sessions::RegisterArtifactParams<'_>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| register_artifact_on_conn(tx, input))
    }

    pub fn next_queued_session_turn_with_attachments(
        &self,
        session_id: &str,
    ) -> Result<Option<QueuedSessionTurnWithAttachments>, DbError> {
        self.queued_session_turn_with_attachments(session_id, None)
    }

    fn queued_session_turn_with_attachments(
        &self,
        session_id: &str,
        only: Option<&str>,
    ) -> Result<Option<QueuedSessionTurnWithAttachments>, DbError> {
        fn prompt_and_attachments_from_item_json(raw: &str) -> Option<(String, Vec<Value>)> {
            let item: Value = serde_json::from_str(raw).ok()?;
            let attachments = item
                .get("input")
                .and_then(|v| v.get("attachments"))
                .or_else(|| item.get("attachments"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(text) = item
                .get("input")
                .and_then(|v| v.get("text"))
                .or_else(|| item.get("text"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                return Some((text.to_string(), attachments));
            }
            if attachments.is_empty() {
                return None;
            }
            let labels: Vec<String> = attachments
                .iter()
                .filter_map(|att| {
                    att.get("name")
                        .or_else(|| att.get("filename"))
                        .or_else(|| att.get("path"))
                        .or_else(|| att.get("url"))
                        .or_else(|| att.get("kind"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                })
                .collect();
            let prompt = if labels.is_empty() {
                format!("User sent {} attachment(s).", attachments.len())
            } else {
                format!(
                    "User sent {} attachment(s): {}",
                    attachments.len(),
                    labels.join(", ")
                )
            };
            Some((prompt, attachments))
        }

        self.with_conn(|conn| {
            let queued: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT t.thread_id, t.id, \
                     (SELECT i.data FROM items i \
                      WHERE i.session_id = t.session_id AND i.turn_id = t.id AND i.kind = 'user_message' \
                      ORDER BY i.position ASC, i.rowid ASC LIMIT 1) \
                     FROM turns t \
                     WHERE t.session_id = ?1 AND t.status = 'queued' \
                     AND (?2 IS NULL OR t.id = ?2) \
                     AND COALESCE(t.kind, '') <> ?3 \
                     ORDER BY t.started_at ASC, t.rowid ASC \
                     LIMIT 1",
                    params![
                        session_id,
                        only,
                        crate::completion_checks::COMPLETION_CHECK_TURN_KIND
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((thread_id, turn_id, turn_item_raw)) = queued else {
                return Ok(None);
            };
            let (prompt, attachments) = turn_item_raw
                .as_deref()
                .and_then(prompt_and_attachments_from_item_json)
                .or_else(|| {
                    let mut stmt = conn
                        .prepare(
                            "SELECT data FROM items \
                             WHERE session_id = ?1 AND kind = 'user_message' \
                             ORDER BY position DESC, rowid DESC",
                        )
                        .ok()?;
                    let mut rows = stmt.query([session_id]).ok()?;
                    while let Ok(Some(row)) = rows.next() {
                        if let Ok(raw) = row.get::<_, String>(0)
                            && let Some(found) = prompt_and_attachments_from_item_json(&raw)
                        {
                            return Some(found);
                        }
                    }
                    None
                })
                .unwrap_or_else(|| ("Continue the previous task.".to_string(), Vec::new()));
            Ok(Some((thread_id, turn_id, prompt, attachments)))
        })
    }

    /// Returns the oldest `'queued'` turn `(thread_id, turn_id, prompt_text)` for `session_id`, if any.
    #[cfg(any(test, feature = "test-support"))]
    pub fn next_queued_session_turn(
        &self,
        session_id: &str,
    ) -> Result<Option<(String, String, String)>, DbError> {
        Ok(self
            .next_queued_session_turn_with_attachments(session_id)?
            .map(|(thread_id, turn_id, prompt, _)| (thread_id, turn_id, prompt)))
    }

    /// Transitions a `'queued'` turn to `'running'` when background execution begins.
    pub fn start_queued_session_turn(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        self.start_queued_turn_for(session_id, thread_id, turn_id, false)
    }

    pub fn start_queued_bot_call(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        self.start_queued_turn_for(session_id, thread_id, turn_id, true)
    }

    fn start_queued_turn_for(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        calls_bot: bool,
    ) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        let tid = thread_id.to_string();
        let trid = turn_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE turns SET status = 'running' \
                     WHERE session_id = ?1 AND id = ?2 AND status = 'queued' \
                       AND COALESCE(kind, '') <> ?3",
                    params![
                        sid,
                        trid,
                        crate::completion_checks::COMPLETION_CHECK_TURN_KIND
                    ],
                )?;
                if changed == 0 {
                    return Ok(false);
                }
                if let Some(selected) = turn_model_on_conn(tx, &sid, &trid)? {
                    selected.apply(tx, &sid, calls_bot)?;
                    if !calls_bot && selected.picks_host_login() {
                        remember_picked_host_login_on_conn(tx, &sid, &selected.provider)?;
                    }
                } else {
                    let patch = turn_effort_patch_on_conn(tx, &sid, &trid)?;
                    patch.apply(tx, &sid)?;
                }
                let mut stmt = tx.prepare(
                    "SELECT id FROM items \
                     WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' \
                     ORDER BY position ASC, rowid ASC",
                )?;
                let started_item_ids: Vec<String> = stmt
                    .query_map(params![sid, trid], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut queued_stmt = tx.prepare(
                    "SELECT i.id \
                     FROM items i \
                     JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id \
                     WHERE i.session_id = ?1 AND t.status = 'queued' AND i.kind = 'user_message' \
                     ORDER BY t.started_at ASC, t.rowid ASC, i.position ASC, i.rowid ASC",
                )?;
                let still_queued_item_ids: Vec<String> = queued_stmt
                    .query_map([&sid], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(queued_stmt);
                if !started_item_ids.is_empty() || !still_queued_item_ids.is_empty() {
                    let base_pos: i64 = tx.query_row(
                        "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    for (offset, item_id) in started_item_ids
                        .into_iter()
                        .chain(still_queued_item_ids)
                        .enumerate()
                    {
                        tx.execute(
                            "UPDATE items SET position = ?3, updated_at = ?4 \
                             WHERE session_id = ?1 AND id = ?2",
                            params![sid, item_id, base_pos + offset as i64, now],
                        )?;
                        sync_item_search_by_id_on_conn(tx, &sid, &item_id)?;
                    }
                }
                tx.execute(
                    "UPDATE sessions SET status = 'running', updated_at = ?2 \
                     WHERE id = ?1 AND archived_at IS NULL",
                    params![sid, now],
                )?;
                let updated = get_session_on_conn(tx, &sid)?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.turn.started",
                    &json!({
                        "type": "turn.started",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "turn": {
                            "id": trid,
                            "sessionId": sid,
                            "threadId": tid,
                            "status": "running",
                            "startedAt": now
                        }
                    }),
                )?;
                if let Some(raw) = tx
                    .query_row(
                        "SELECT data FROM items WHERE session_id = ?1 AND turn_id = ?2
                     AND kind = 'user_message' AND json_extract(data, '$.input.origin') = 'owner'
                     ORDER BY position, rowid LIMIT 1",
                        params![sid, trid],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                {
                    let item: Value = serde_json::from_str(&raw)?;
                    record_turn_dequeue(tx, &sid, &trid, "sent")?;
                    record_delivered_input(tx, &sid, &tid, &trid, &item)?;
                }
                clear_home_bound_turn_flag_on_tx(tx, &sid, &trid)?;
                let updated_val = serialize_session_record_value(&updated)?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                Ok(true)
            })
        })
    }

    /// Persists an `assistant_message` item, marks the turn `'completed'`, saves `resume_token`, and returns the session to `'idle'`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn complete_session_turn(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        assistant_text: &str,
        resume_token: Option<&str>,
        file_evidence: Option<Value>,
    ) -> Result<Value, DbError> {
        self.complete_session_turn_with_params(CompleteSessionTurnParams {
            session_id,
            thread_id,
            turn_id,
            assistant_text,
            resume_token,
            file_evidence,
            genui_blocks: Vec::new(),
            expected_provider: None,
            expected_account_id: None,
        })
    }

    pub fn complete_session_turn_with_params(
        &self,
        input: CompleteSessionTurnParams<'_>,
    ) -> Result<Value, DbError> {
        let sid = input.session_id.to_string();
        let tid = input.thread_id.to_string();
        let trid = input.turn_id.to_string();
        let text = input.assistant_text.to_string();
        let resume = input
            .resume_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let exp_provider = input
            .expected_provider
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| normalize_session_provider_id(s).unwrap_or_else(|| s.to_ascii_lowercase()));
        let exp_account = input.expected_account_id.map(|opt| {
            opt.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        });
        let file_evidence = input.file_evidence;
        let genui_blocks = input.genui_blocks;
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let turn_status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 AND thread_id = ?3 LIMIT 1",
                        params![sid, trid, tid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(st) = turn_status else {
                    return Err(DbError::NotFound {
                        code: "turn_not_found",
                        message: format!("Turn {trid} not found for session {sid}"),
                    });
                };
                if !matches!(st.as_str(), "running" | "starting" | "queued") {
                    return Ok(json!({
                        "ok": false,
                        "skipped": true,
                        "sessionId": sid,
                        "turnId": trid,
                        "status": st
                    }));
                }

                let current_sess = get_session_on_conn(tx, &sid)?;
                let current_norm_provider =
                    normalize_session_provider_id(&current_sess.provider)
                        .unwrap_or_else(|| current_sess.provider.to_ascii_lowercase());
                let current_norm_account = current_sess
                    .account_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let identity_matches = exp_provider
                    .as_deref()
                    .is_none_or(|p| p == current_norm_provider)
                    && exp_account
                        .as_ref()
                        .is_none_or(|a| *a == current_norm_account);
                let effective_resume = if identity_matches { resume.clone() } else { None };

                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, tid, now],
                )?;
                let item_id = new_uuid();
                let next_pos: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                    [&sid],
                    |r| r.get(0),
                )?;
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "assistant_message",
                    "status": "completed",
                    "text": text
                });
                if let Some(evidence) = file_evidence {
                    item_json["fileEvidence"] = evidence;
                }
                if !genui_blocks.is_empty() {
                    item_json["genuiBlocks"] = Value::Array(
                        genui_blocks
                            .into_iter()
                            .map(|entry| stamp_genui_block_ids(entry, &item_id))
                            .collect(),
                    );
                }
                let data_json = serde_json::to_string(&item_json)?;
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'assistant_message', 'completed', ?6, ?7, ?7)",
                    params![sid, item_id, tid, trid, next_pos, data_json, now],
                )?;
                upsert_item_search_on_conn(tx, &sid, &item_id, "assistant_message", &item_json)?;
                tx.execute(
                    "UPDATE turns SET status = 'completed', completed_at = ?3 \
                     WHERE session_id = ?1 AND id = ?2",
                    params![sid, trid, now],
                )?;
                cancel_open_tool_calls_on_conn(tx, Some(&sid), &now)?;
                clear_home_bound_turn_flag_on_tx(tx, &sid, &trid)?;
                tx.execute(
                    "UPDATE sessions SET \
                     status = CASE \
                         WHEN EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting')) THEN 'running' \
                         WHEN EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status = 'queued') THEN 'queued' \
                         WHEN status IN ('running', 'starting', 'queued') THEN 'idle' \
                         ELSE status \
                     END, \
                     resume_token = COALESCE(?2, resume_token), \
                     updated_at = ?3 \
                     WHERE id = ?1",
                    params![sid, effective_resume, now],
                )?;
                if identity_matches {
                    let reseed_key = format!("session_account_reseed:{sid}");
                    tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&reseed_key])?;
                }
                let updated = get_session_on_conn(tx, &sid)?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.item.completed",
                    &json!({
                        "type": "item.completed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "item": item_json
                    }),
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.turn.completed",
                    &json!({
                        "type": "turn.completed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "turn": {
                            "id": trid,
                            "sessionId": sid,
                            "threadId": tid,
                            "status": "completed",
                            "completedAt": now
                        }
                    }),
                )?;
                let updated_val = serialize_session_record_value(&updated)?;
                let seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                Ok(json!({
                    "ok": true,
                    "identityMatches": identity_matches,
                    "seq": seq,
                    "sessionId": sid,
                    "threadId": tid,
                    "turnId": trid,
                    "itemId": item_id,
                    "status": updated.status
                }))
            })
        })
    }

    /// A stop/steer has already settled this turn. Attach only the observed
    /// response activity; never reopen the turn or modify the next response.
    pub fn record_interrupted_turn_files(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        files: Value,
    ) -> Result<(), DbError> {
        let now = now_iso();
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            let id = format!("interrupted-files:{turn_id}");
            let item = json!({
                "id": id, "kind": "assistant_message", "status": "cancelled", "text": "",
                "fileEvidence": files,
            });
            let inserted = tx.execute(
                "INSERT INTO items
                 (session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at)
                 SELECT ?1,?2,?3,?4,(SELECT COALESCE(MAX(position),0)+1 FROM items WHERE session_id=?1),
                        'assistant_message','cancelled',?5,?6,?6 FROM turns
                 WHERE session_id=?1 AND id=?4 AND thread_id=?3 AND status='interrupted'
                 AND NOT EXISTS(SELECT 1 FROM items WHERE session_id=?1 AND id=?2)",
                params![session_id, id, thread_id, turn_id, serde_json::to_string(&item)?, now],
            )?;
            if inserted != 0 {
                upsert_item_search_on_conn(tx, session_id, &id, "assistant_message", &item)?;
                append_event_on_conn(tx, Some(session_id), "agent.item.completed", &json!({
                    "type": "item.completed", "sessionId":session_id, "threadId":thread_id, "turnId":turn_id, "item":item,
                }))?;
            }
            Ok(())
        }))
    }

    pub fn fail_session_turn(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        error_code: &str,
        error_message: &str,
        file_evidence: Option<Value>,
    ) -> Result<Value, DbError> {
        self.fail_session_turn_with_params(FailSessionTurnParams {
            session_id,
            thread_id,
            turn_id,
            error_code,
            error_message,
            file_evidence,
            limit: LimitFailure::default(),
        })
    }

    /// Persists an `error` item, marks the turn `'failed'`, and returns the session to `'idle'`.
    pub fn fail_session_turn_with_params(
        &self,
        params: FailSessionTurnParams<'_>,
    ) -> Result<Value, DbError> {
        let FailSessionTurnParams {
            session_id,
            thread_id,
            turn_id,
            error_code,
            error_message,
            file_evidence,
            limit,
        } = params;
        let sid = session_id.to_string();
        let tid = thread_id.to_string();
        let trid = turn_id.to_string();
        let code = error_code.to_string();
        let msg = error_message.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let turn_status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 AND thread_id = ?3 LIMIT 1",
                        params![sid, trid, tid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(st) = turn_status else {
                    return Err(DbError::NotFound {
                        code: "turn_not_found",
                        message: format!("Turn {trid} not found for session {sid}"),
                    });
                };
                if !matches!(st.as_str(), "running" | "starting" | "queued") {
                    return Ok(json!({
                        "ok": false,
                        "skipped": true,
                        "sessionId": sid,
                        "turnId": trid,
                        "status": st
                    }));
                }

                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, tid, now],
                )?;
                let item_id = new_uuid();
                let next_pos: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                    [&sid],
                    |r| r.get(0),
                )?;
                let mut error_val = json!({
                    "code": code,
                    "message": msg,
                    "retryable": is_retryable_failure_code(&code),
                    "recoverable": true
                });
                if code == USAGE_LIMIT_CODE {
                    error_val["resetsAt"] = json!(limit.resets_at);
                }
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "error",
                    "status": "failed",
                    "error": error_val
                });
                if let Some(files) = file_evidence {
                    item_json["fileEvidence"] = files;
                }
                let data_json = serde_json::to_string(&item_json)?;
                let error_json = serde_json::to_string(&error_val)?;
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'error', 'failed', ?6, ?7, ?7)",
                    params![sid, item_id, tid, trid, next_pos, data_json, now],
                )?;
                upsert_item_search_on_conn(tx, &sid, &item_id, "error", &item_json)?;
                tx.execute(
                    "UPDATE turns SET status = 'failed', completed_at = ?3, error = ?4 \
                     WHERE session_id = ?1 AND id = ?2",
                    params![sid, trid, now, error_json],
                )?;
                clear_home_bound_turn_flag_on_tx(tx, &sid, &trid)?;
                finalize_aborted_subagents_on_conn(tx, Some(&sid), &now)?;
                let clear_resume = i64::from(is_resume_poisoning_failure_code(Some(code.as_str())));
                tx.execute(
                    "UPDATE sessions SET \
                     status = CASE \
                         WHEN EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting')) THEN 'running' \
                         WHEN EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status = 'queued') THEN 'queued' \
                         WHEN status IN ('running', 'starting', 'queued') THEN 'idle' \
                         ELSE status \
                     END, \
                     resume_token = CASE WHEN ?3 != 0 THEN NULL ELSE resume_token END, \
                     updated_at = ?2 \
                     WHERE id = ?1",
                    params![sid, now, clear_resume],
                )?;
                if clear_resume != 0 {
                    let anchor_key = format!("session_resume_anchor:{sid}");
                    let account_key = format!("session_resume_account:{sid}");
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                        params![anchor_key, account_key],
                    )?;
                }
                let updated = get_session_on_conn(tx, &sid)?;
                if code == USAGE_LIMIT_CODE
                    && let Some(request) = &limit.resume
                {
                    record_limit_resume_on_conn(tx, &updated, &trid, request)?;
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.item.completed",
                    &json!({
                        "type": "item.completed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "item": item_json
                    }),
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.turn.failed",
                    &json!({
                        "type": "turn.failed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "error": error_val
                    }),
                )?;
                let updated_val = serialize_session_record_value(&updated)?;
                let seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                Ok(json!({
                    "ok": true,
                    "seq": seq,
                    "sessionId": sid,
                    "threadId": tid,
                    "turnId": trid,
                    "itemId": item_id,
                    "status": updated.status
                }))
            })
        })
    }

    /// Clears a session's stored `resume_token` and emits `session.updated` so the next turn starts a fresh provider thread.
    pub fn clear_session_resume_token(&self, session_id: &str) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE sessions SET resume_token = NULL, updated_at = ?2 \
                     WHERE id = ?1 AND resume_token IS NOT NULL",
                    params![sid, now],
                )?;
                let anchor_key = format!("session_resume_anchor:{sid}");
                let account_key = format!("session_resume_account:{sid}");
                tx.execute(
                    "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                    params![anchor_key, account_key],
                )?;
                if changed > 0 {
                    let updated = get_session_on_conn(tx, &sid)?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.updated",
                        &json!({ "session": updated_val }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn get_session_resume_anchor(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionResumeAnchor>, DbError> {
        let key = format!("session_resume_anchor:{session_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(val) = raw
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
            else {
                return Ok(None);
            };
            let Some(token) = val
                .get("resumeToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(None);
            };
            let floor_position = val
                .get("floorPosition")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0);
            let seen_turns: Vec<String> = val
                .get("seenTurnIds")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if floor_position == 0 && seen_turns.is_empty() {
                return Ok(None);
            }
            Ok(Some(SessionResumeAnchor {
                resume_token: token.to_string(),
                floor_position,
                seen_turn_ids: seen_turns,
            }))
        })
    }

    pub fn set_session_resume_anchor(
        &self,
        session_id: &str,
        resume_token: &str,
        seen_turn_ids: &[String],
        floor_position_hint: i64,
    ) -> Result<(), DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(());
        }
        let sid = session_id.to_string();
        let key = format!("session_resume_anchor:{sid}");
        let token_owned = token.to_string();
        let incoming: Vec<String> = seen_turn_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        let floor_hint = floor_position_hint.max(0);
        if floor_hint == 0 && incoming.is_empty() {
            return Ok(());
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        [&key],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                    .filter(|val| val.get("resumeToken").and_then(Value::as_str) == Some(&token_owned));
                let mut floor_position = existing
                    .as_ref()
                    .and_then(|val| val.get("floorPosition").and_then(Value::as_i64))
                    .unwrap_or(0)
                    .max(floor_hint);
                let mut merged: Vec<String> = existing
                    .as_ref()
                    .and_then(|val| val.get("seenTurnIds").and_then(Value::as_array).cloned())
                    .map(|arr| {
                        arr.into_iter()
                            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                for tid in &incoming {
                    if !merged.iter().any(|existing_id| existing_id == tid) {
                        merged.push(tid.clone());
                    }
                }
                const MAX_ANCHOR_TURN_IDS: usize = 512;
                if merged.len() > MAX_ANCHOR_TURN_IDS {
                    let drop_count = merged.len() - MAX_ANCHOR_TURN_IDS;
                    for evicted_tid in &merged[..drop_count] {
                        let evicted_max: i64 = tx.query_row(
                            "SELECT COALESCE(MAX(position), 0) FROM items \
                             WHERE session_id = ?1 AND turn_id = ?2",
                            params![sid, evicted_tid],
                            |row| row.get(0),
                        )?;
                        if evicted_max > floor_position {
                            floor_position = evicted_max;
                        }
                    }
                    merged.drain(..drop_count);
                }
                let payload = json!({
                    "resumeToken": token_owned,
                    "floorPosition": floor_position,
                    "seenTurnIds": merged
                })
                .to_string();
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![key, payload, now],
                )?;
                Ok(())
            })
        })
    }

    /// Records which provider account issued `resume_token` for `session_id` so floating sessions never reuse tokens across isolated account profiles.
    pub fn set_session_resume_account_id(
        &self,
        session_id: &str,
        resume_token: &str,
        account_id: Option<&str>,
    ) -> Result<(), DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(());
        }
        let key = format!("session_resume_account:{session_id}");
        let norm_account = account_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let payload = json!({
            "resumeToken": token,
            "accountId": norm_account,
        })
        .to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![key, payload, now],
                )?;
                Ok(())
            })
        })
    }

    /// Returns the account binding recorded for `session_id`'s current `resume_token` (`Some(account_id_opt)` when known, `None` when unknown).
    pub fn get_session_resume_account_id(
        &self,
        session_id: &str,
        resume_token: &str,
    ) -> Result<Option<Option<String>>, DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(None);
        }
        let key = format!("session_resume_account:{session_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(val) = raw
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                && val.get("resumeToken").and_then(Value::as_str) == Some(token)
            {
                let acct = val
                    .get("accountId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                return Ok(Some(acct));
            }
            let legacy_acct: Option<String> = conn
                .query_row(
                    "SELECT account_id FROM usage_ledger \
                     WHERE session_id = ?1 AND account_id IS NOT NULL AND TRIM(account_id) != '' \
                     ORDER BY updated_at DESC, ts DESC, rowid DESC \
                     LIMIT 1",
                    [session_id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(legacy_acct.map(|acct| {
                let trimmed = acct.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }))
        })
    }

    pub fn set_session_login_in_use(
        &self,
        session_id: &str,
        provider: &str,
        account_id: Option<&str>,
    ) -> Result<(), DbError> {
        let key = session_login_key(session_id, provider);
        self.with_write_tx(|tx| {
            let known: Option<String> = tx
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            let answered = match known.map(|raw| serde_json::from_str::<Value>(&raw)) {
                Some(login) => login.is_ok_and(|login| {
                    login["answered"] == true && login["accountId"].as_str() == account_id
                }),
                None => {
                    session_login_on_conn(tx, session_id, provider)?
                        .is_some_and(|used| used.as_deref() == account_id)
                        && tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM turns t \
                             WHERE t.session_id = ?1 AND t.status = 'completed' AND (\
                             EXISTS(SELECT 1 FROM usage_ledger u WHERE u.session_id = ?1 \
                             AND u.turn_id = t.id AND u.provider = ?2) \
                             OR NOT EXISTS(SELECT 1 FROM usage_ledger u \
                             WHERE u.session_id = ?1 AND u.turn_id = t.id)))",
                            params![session_id, provider],
                            |row| row.get(0),
                        )?
                }
            };
            let login = json!({ "accountId": account_id, "answered": answered });
            write_session_login_on_conn(tx, &key, &login.to_string())
        })
    }

    pub fn use_picked_host_login(&self, session_id: &str, provider: &str) -> Result<(), DbError> {
        self.with_write_tx(|tx| remember_picked_host_login_on_conn(tx, session_id, provider))
    }

    pub fn set_bot_turn_login(
        &self,
        session_id: &str,
        turn_id: &str,
        provider: &str,
        account_id: Option<&str>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            write_bot_turn_login_on_conn(tx, session_id, turn_id, provider, account_id)
        })
    }

    pub fn bot_turn_login(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<(String, Option<String>)>, DbError> {
        let key = format!("{BOT_TURN_LOGIN_PREFIX}{session_id}:{turn_id}");
        Ok(self
            .get_policy_flag(&key)?
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|login| {
                let provider = login["provider"].as_str()?.to_string();
                Some((
                    provider,
                    login["accountId"].as_str().map(ToString::to_string),
                ))
            }))
    }

    pub fn active_turns_carry_own_login(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(f.key) > 0 AND COUNT(f.key) = COUNT(*) FROM turns t \
                 LEFT JOIN desk_flags f ON f.key = ?2 || t.session_id || ':' || t.id \
                 WHERE t.session_id = ?1 AND t.status IN ('running', 'starting', 'queued')",
                params![session_id, BOT_TURN_LOGIN_PREFIX],
                |row| row.get(0),
            )?)
        })
    }

    pub fn session_has_client_message(
        &self,
        session_id: &str,
        body: &Value,
    ) -> Result<bool, DbError> {
        let Some(client_message_id) = extract_client_message_id(body)? else {
            return Ok(false);
        };
        self.with_conn(|conn| {
            find_turn_by_client_message_id_on_conn(conn, session_id, &client_message_id)
                .map(|found| found.is_some())
        })
    }

    pub fn confirm_session_login(&self, session_id: &str, provider: &str) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            tx.execute(
                "UPDATE desk_flags SET value = json_set(value, '$.answered', json('true')) \
                 WHERE key = ?1 AND value != ?2",
                params![
                    session_login_key(session_id, provider),
                    UNKNOWN_SESSION_LOGIN
                ],
            )?;
            Ok(())
        })
    }

    pub fn session_login_in_use(
        &self,
        session_id: &str,
        provider: &str,
    ) -> Result<Option<Option<String>>, DbError> {
        self.with_conn(|conn| session_login_on_conn(conn, session_id, provider))
    }

    pub fn release_unproven_session_login(
        &self,
        session_id: &str,
        provider: &str,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            tx.execute(
                "UPDATE desk_flags SET value = ?2 \
                 WHERE key = ?1 AND json_extract(value, '$.answered') IS NOT 1",
                params![
                    session_login_key(session_id, provider),
                    UNKNOWN_SESSION_LOGIN
                ],
            )?;
            Ok(())
        })
    }

    pub fn has_active_session_turn(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let active: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued'))",
                [session_id],
                |row| row.get(0),
            )?;
            Ok(active)
        })
    }

    pub fn has_session_account_reseed(&self, session_id: &str) -> Result<bool, DbError> {
        let key = format!("session_account_reseed:{session_id}");
        self.with_conn(|conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1 AND value = '1')",
                [&key],
                |row| row.get(0),
            )?;
            Ok(exists)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn clear_session_account_reseed(&self, session_id: &str) -> Result<(), DbError> {
        let key = format!("session_account_reseed:{session_id}");
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?;
                Ok(())
            })
        })
    }

    pub fn resume_session_recovery(&self, session_id: &str) -> Result<Value, DbError> {
        let sid = session_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, &sid)?;
                session.validate_wire_role()?;
                if session.archived_at.is_some() || session.status == "archived" {
                    return Err(DbError::Conflict {
                        code: "session_archived",
                        message: format!("Session {sid} is archived"),
                    });
                }
                let active_turn_id: Option<String> = tx
                    .query_row(
                        "SELECT id FROM turns
                         WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued')
                         ORDER BY started_at DESC, rowid DESC
                         LIMIT 1",
                        [&sid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(turn_id) = active_turn_id {
                    return Ok(json!({
                        "ok": true,
                        "sessionId": sid,
                        "alreadyQueued": true,
                        "turnId": turn_id,
                    }));
                }
                ensure_session_worktree_available_on_conn(tx, &sid)?;
                clear_limit_resume_on_conn(tx, &sid)?;
                let turn_id = new_uuid();
                let thread_id = session.root_thread_id.unwrap_or_else(|| sid.clone());
                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, thread_id, now],
                )?;
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind)
                     VALUES (?1, ?2, ?3, 'queued', ?4, 'resume_recovery')",
                    params![sid, turn_id, thread_id, now],
                )?;
                tx.execute(
                    "UPDATE sessions SET status = 'queued', updated_at = ?2 WHERE id = ?1",
                    params![sid, now],
                )?;
                let _ = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.resume_recovery",
                    &json!({
                        "sessionId": sid,
                        "threadId": thread_id,
                        "turnId": turn_id,
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "alreadyQueued": false,
                    "turnId": turn_id,
                }))
            })
        })
    }

    pub fn fork_session(
        &self,
        source_id: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let source = self.get_session(source_id)?;
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| source.title.clone().map(|t| format!("{t} (fork)")));
        let body_autonomy = crate::settings::requested_autonomy(body);
        let raw_body_meta = body.get("startMeta").or_else(|| body.get("start_meta"));
        let body_explicit_flag = raw_body_meta
            .and_then(|m| m.get("autonomyExplicit"))
            .and_then(Value::as_bool);
        let source_explicit = source
            .start_meta
            .as_ref()
            .and_then(|m| m.get("autonomyExplicit"))
            .and_then(Value::as_bool)
            == Some(true);
        let (autonomy, autonomy_explicit) =
            if let Some(explicit) = body_autonomy.filter(|_| body_explicit_flag != Some(false)) {
                (explicit.to_string(), true)
            } else if crate::models::is_read_only_chat(source.forked_from.as_ref()) {
                ("read_only".to_string(), true)
            } else if source_explicit {
                (source.autonomy.clone(), true)
            } else {
                (
                    body_autonomy
                        .unwrap_or(source.autonomy.as_str())
                        .to_string(),
                    false,
                )
            };
        let mut start_meta =
            crate::settings::with_autonomy_explicit_meta(raw_body_meta, autonomy_explicit);
        if let Some(meta_obj) = start_meta.as_object_mut() {
            if !meta_obj.contains_key("sessionMode")
                && !meta_obj.contains_key("session_mode")
                && let Some(mode) = source.session_mode.as_ref()
            {
                meta_obj.insert("sessionMode".to_string(), mode.clone());
            }
            if !meta_obj.contains_key("lens")
                && let Some(lens) = source.lens.as_ref()
            {
                meta_obj.insert("lens".to_string(), lens.clone());
            }
        }
        let detached = source.worktree_removed_at.is_some()
            || self.with_conn(|conn| {
                ensure_session_worktree_available_on_conn(conn, &source.id)?;
                worktree_was_replaced_on_conn(conn, &source)
            })?;
        let propagated_worktree = if !detached {
            source
                .worktree_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        } else {
            None
        };
        let propagated_cwd = if detached
            && source
                .worktree_path
                .as_deref()
                .is_some_and(|wt| worktree_path_covers_cwd(wt, &source.cwd))
        {
            String::new()
        } else {
            source.cwd.clone()
        };
        let turn_id = body
            .get("turnId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut forked_from = json!({
            "sessionId": source.id,
            "checkpoint": Value::Null,
            "kind": "fork",
        });
        if let Some(tid) = turn_id {
            forked_from["turnId"] = Value::String(tid.to_string());
        }
        let input = json!({
            "projectId": source.project_id,
            "role": source.role,
            "parentSessionId": source.id,
            "startedBy": { "kind": "user" },
            "purpose": body.get("purpose").and_then(Value::as_str).unwrap_or(&source.purpose),
            "scope": source.scope,
            "title": title,
            "provider": body.get("provider").and_then(Value::as_str).unwrap_or(&source.provider),
            "model": body.get("model").and_then(Value::as_str).or(source.model.as_deref()),
            "effort": source.effort,
            "autonomy": autonomy,
            "startMeta": start_meta,
            "status": "idle",
            "cwd": propagated_cwd,
            "worktreePath": propagated_worktree,
            "forkedFrom": forked_from,
            "accountId": source.account_id
        });
        self.create_session(&input, initiator)
    }

    pub fn create_side_chat_session(
        &self,
        source_id: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let source = self.get_session(source_id)?;
        source.validate_wire_role()?;
        if source.archived_at.is_some() || source.status == "archived" {
            return Err(DbError::Conflict {
                code: "session_archived",
                message: "Cannot start a side chat on an archived session".to_string(),
            });
        }
        if let Some(pid) = source.project_id.as_deref()
            && let Ok(project) = self.get_project(pid)
            && project.archived_at.is_some()
        {
            return Err(DbError::Conflict {
                code: "project_archived",
                message: "Cannot start a side chat in an archived project".to_string(),
            });
        }
        if source
            .forked_from
            .as_ref()
            .and_then(|v| v.get("kind"))
            .and_then(Value::as_str)
            == Some("side_chat")
        {
            return Err(DbError::Conflict {
                code: "side_chat_nested",
                message: "Cannot start a side chat from another side chat".to_string(),
            });
        }
        let question = body
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let turn_id = body
            .get("turnId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let id = new_uuid();
        let src_prefix: String = source.id.chars().take(8).collect();
        let id_prefix: String = id.chars().take(8).collect();
        let title = question
            .and_then(derive_first_line_title)
            .unwrap_or_else(|| "Side chat".to_string());
        let purpose = question.map(ToString::to_string).unwrap_or_else(|| {
            format!(
                "Side chat: {}",
                source.title.as_deref().unwrap_or(&source.purpose)
            )
        });
        let cwd = if source.worktree_removed_at.is_none()
            && let Some(wt) = source
                .worktree_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && Path::new(s).is_dir())
        {
            wt.to_string()
        } else {
            source.cwd.clone()
        };
        let mut start_meta = serde_json::Map::new();
        start_meta.insert("autonomyExplicit".to_string(), Value::Bool(true));
        start_meta.insert("sideChat".to_string(), Value::Bool(true));
        if let Some(mode) = source.session_mode.as_ref() {
            start_meta.insert("sessionMode".to_string(), mode.clone());
        }
        if let Some(lens) = source.lens.as_ref() {
            start_meta.insert("lens".to_string(), lens.clone());
        }
        let mut forked_from = json!({
            "sessionId": source.id,
            "checkpoint": Value::Null,
            "kind": "side_chat",
        });
        if let Some(tid) = turn_id {
            forked_from["turnId"] = Value::String(tid.to_string());
        }
        let input = json!({
            "id": id,
            "projectId": source.project_id,
            "role": "agent",
            "parentSessionId": source.id,
            "startedBy": { "kind": "user" },
            "purpose": purpose,
            "workKey": format!("side-chat:{src_prefix}:{id_prefix}"),
            "scope": source.scope,
            "title": title,
            "provider": body.get("provider").and_then(Value::as_str).unwrap_or(&source.provider),
            "model": body.get("model").and_then(Value::as_str).or(source.model.as_deref()),
            "effort": source.effort,
            "autonomy": "read_only",
            "planMode": false,
            "startMeta": Value::Object(start_meta),
            "status": "idle",
            "cwd": cwd,
            "worktreePath": Value::Null,
            "forkedFrom": forked_from,
            "accountId": source.account_id
        });
        self.create_session(&input, initiator)
    }

    pub fn enqueue_session_message(
        &self,
        session_id: &str,
        input: &Value,
        sender: Option<&str>,
        publish: Option<&mut dyn FnMut() -> std::io::Result<()>>,
    ) -> Result<(QueuedMessageRecord, Vec<QueuedMessageRecord>), DbError> {
        let sid = session_id.to_string();
        let client_message_id = extract_client_message_id(input)?;
        let input_json = serde_json::to_string(input)?;
        let sender_owned = sender.map(ToString::to_string);
        let qid = new_uuid();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = ensure_session_mutable(tx, &sid)?;
                if session.archived_at.is_some() || session.status == "archived" {
                    return Err(DbError::Conflict {
                        code: "session_archived",
                        message: format!("Session {sid} is archived"),
                    });
                }
                if let Some(cmid) = client_message_id.as_deref() {
                    let existing_id: Option<String> = tx
                        .query_row(
                            "SELECT id FROM queued_messages \
                             WHERE session_id = ?1 \
                               AND (json_extract(input, '$.clientMessageId') = ?2 \
                                    OR json_extract(input, '$.client_message_id') = ?2) \
                             ORDER BY created_at ASC, rowid ASC LIMIT 1",
                            params![sid, cmid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(dup_id) = existing_id {
                        let all = load_queued_messages_on_conn(tx, &sid)?;
                        if let Some(existing) = all.iter().find(|m| m.id == dup_id).cloned() {
                            return Ok((existing, all));
                        }
                    }
                }
                tx.execute(
                    "INSERT INTO queued_messages (id, session_id, input, sender, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![qid, sid, input_json, sender_owned, now],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.queue.added",
                    &json!({ "sessionId": sid, "messageId": qid }),
                )?;
                let all = load_queued_messages_on_conn(tx, &sid)?;
                let created =
                    all.iter()
                        .find(|m| m.id == qid)
                        .cloned()
                        .ok_or(DbError::NotFound {
                            code: "queue_item_not_found",
                            message: "Queued item not found".to_string(),
                        })?;
                if let Some(publish) = publish {
                    publish()?;
                }
                Ok((created, all))
            })
        })
    }

    pub fn update_queued_message(
        &self,
        session_id: &str,
        message_id: &str,
        input: &Value,
    ) -> Result<Vec<QueuedMessageRecord>, DbError> {
        let _ = extract_client_message_id(input)?;
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        let patch_input = input.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing_raw: Option<String> = tx
                    .query_row(
                        "SELECT input FROM queued_messages WHERE id = ?1 AND session_id = ?2 LIMIT 1",
                        params![mid, sid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(existing_raw) = existing_raw else {
                    return Err(DbError::NotFound {
                        code: "queue_item_not_found",
                        message: format!("Queued message {mid} not found"),
                    });
                };
                let mut merged = patch_input.clone();
                if let (Ok(existing_val), Some(merged_obj)) = (
                    serde_json::from_str::<Value>(&existing_raw),
                    merged.as_object_mut(),
                ) {
                    for key in ["attachments", crate::material_refs::MATERIAL_REF_KEY] {
                        if let Some(kept) = existing_val.get(key) {
                            merged_obj
                                .entry(key)
                                .or_insert_with(|| kept.clone());
                        }
                    }
                }
                let input_json = serde_json::to_string(&merged)?;
                tx.execute(
                    "UPDATE queued_messages SET input = ?3 WHERE id = ?1 AND session_id = ?2",
                    params![mid, sid, input_json],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.queue.updated",
                    &json!({ "sessionId": sid, "messageId": mid }),
                )?;
                load_queued_messages_on_conn(tx, &sid)
            })
        })
    }

    pub fn peek_queued_message(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> Result<QueuedMessageRecord, DbError> {
        if queued_owner_turn_id(message_id).is_some() {
            return Err(DbError::Conflict {
                code: "unsupported",
                message: "A scheduled turn cannot be sent as a second message".to_string(),
            });
        }
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        self.with_conn(|conn| {
            let existing = load_queued_messages_on_conn(conn, &sid)?
                .into_iter()
                .find(|m| m.id == mid);
            existing.ok_or_else(|| DbError::NotFound {
                code: "queue_item_not_found",
                message: format!("Queued message {mid} not found"),
            })
        })
    }

    pub fn set_session_resume_token_if_identity_matches(
        &self,
        session_id: &str,
        resume_token: &str,
        expected_provider: &str,
        expected_account_id: Option<&str>,
    ) -> Result<(), DbError> {
        let trimmed = resume_token.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let sid = session_id.to_string();
        let tok = trimmed.to_string();
        let exp_provider = expected_provider.to_string();
        let exp_account = expected_account_id.map(ToString::to_string);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = get_session_on_conn(tx, &sid)?;
                if current.provider == exp_provider
                    && current.account_id.as_deref() == exp_account.as_deref()
                {
                    tx.execute(
                        "UPDATE sessions SET resume_token = ?2, updated_at = ?3 WHERE id = ?1",
                        params![sid, tok, now_iso()],
                    )?;
                }
                Ok(())
            })
        })
    }

    pub fn delete_or_send_queued_message(
        &self,
        session_id: &str,
        message_id: &str,
        send_now: bool,
    ) -> Result<(Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
        if queued_owner_turn_id(message_id).is_some() {
            return Err(DbError::Conflict {
                code: "unsupported",
                message: "A scheduled turn cannot be sent as a second message".to_string(),
            });
        }
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = load_queued_messages_on_conn(tx, &sid)?
                    .into_iter()
                    .find(|m| m.id == mid);
                let Some(popped) = existing else {
                    return Err(DbError::NotFound {
                        code: "queue_item_not_found",
                        message: format!("Queued message {mid} not found"),
                    });
                };
                tx.execute(
                    "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                    params![mid, sid],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    if send_now {
                        "session.queue.sent_now"
                    } else {
                        "session.queue.deleted"
                    },
                    &json!({ "sessionId": sid, "messageId": mid }),
                )?;
                let remaining = load_queued_messages_on_conn(tx, &sid)?;
                Ok((Some(popped), remaining))
            })
        })
    }

    pub fn mutate_inbox_items(
        &self,
        ids: &[String],
        status: &str,
        resolution: Option<&Value>,
    ) -> Result<usize, DbError> {
        self.mutate_inbox_items_in_projects(ids, status, resolution, None)
    }

    pub fn mutate_inbox_items_in_projects(
        &self,
        ids: &[String],
        status: &str,
        resolution: Option<&Value>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        self.update_inbox_items(ids, None, status, resolution, allowed_project_ids)
    }

    pub fn dismiss_open_inbox_items(
        &self,
        ids: &[String],
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        self.update_inbox_items(ids, Some("open"), "dismissed", None, allowed_project_ids)
    }

    pub fn reopen_dismissed_inbox_items(
        &self,
        ids: &[String],
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        self.update_inbox_items(ids, Some("dismissed"), "open", None, allowed_project_ids)
    }

    fn update_inbox_items(
        &self,
        ids: &[String],
        current: Option<&str>,
        status: &str,
        resolution: Option<&Value>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        crate::pm_swarm::work::refuse_direct_inbox_change(ids.iter().map(String::as_str))?;
        let owned_ids = ids.to_vec();
        let target_status = status.to_string();
        let current_status = current.map(str::to_string);
        let res_str = json_text(resolution);
        let now = now_iso();
        let resolved_at = if matches!(target_status.as_str(), "resolved" | "dismissed") {
            Some(now.clone())
        } else {
            None
        };
        let allowed = crate::read::allowed_projects_param(allowed_project_ids);
        let update_sql = format!(
            "UPDATE inbox_items SET status = ?2, resolution = COALESCE(?3, resolution), \
             resolved_at = ?4, updated_at = ?5 WHERE id = ?1 AND (?6 IS NULL OR status = ?6) AND {}",
            crate::read::inbox_in_allowed_projects(7)
        );
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut count = 0usize;
                for item_id in &owned_ids {
                    let changed = tx.execute(
                        &update_sql,
                        params![
                            item_id,
                            target_status,
                            res_str,
                            resolved_at,
                            now,
                            current_status,
                            allowed
                        ],
                    )?;
                    if changed > 0 {
                        count += changed;
                        let item = get_inbox_item_on_conn(tx, item_id).ok();
                        append_event_on_conn(
                            tx,
                            None,
                            "inbox.updated",
                            &json!({ "id": item_id, "status": target_status, "item": item }),
                        )?;
                    }
                }
                Ok(count)
            })
        })
    }

    pub fn retry_inbox_item(
        &self,
        id: &str,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<InboxItemRecord, DbError> {
        crate::pm_swarm::work::refuse_direct_inbox_change([id])?;
        let iid = id.to_string();
        let now = now_iso();
        let allowed = crate::read::allowed_projects_param(allowed_project_ids);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    &format!(
                        "UPDATE inbox_items SET status = 'open', attempts = attempts + 1, \
                         resolved_at = NULL, updated_at = ?2 WHERE id = ?1 AND {}",
                        crate::read::inbox_in_allowed_projects(3)
                    ),
                    params![iid, now, allowed],
                )?;
                if changed == 0 {
                    return Err(DbError::NotFound {
                        code: "inbox_item_not_found",
                        message: format!("Inbox item {iid} not found"),
                    });
                }
                let item = get_inbox_item_on_conn(tx, &iid).ok();
                append_event_on_conn(
                    tx,
                    None,
                    "inbox.retried",
                    &json!({ "id": iid, "item": item }),
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "inbox.updated",
                    &json!({ "id": iid, "status": "open", "item": item }),
                )?;
                Ok(())
            })
        })?;
        self.get_inbox_item(id)
    }

    pub fn active_role_session_id(
        &self,
        role: &str,
        project_id: Option<&str>,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| Ok(active_role_session_id_on_conn(conn, role, project_id)?))
    }

    pub fn ensure_role_session(
        &self,
        role: &str,
        project_id: Option<&str>,
        force_new: bool,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let (session, seq, _) =
            self.ensure_role_session_with_archived(role, project_id, force_new, body, initiator)?;
        Ok((session, seq))
    }

    pub fn ensure_role_session_with_archived(
        &self,
        role: &str,
        project_id: Option<&str>,
        force_new: bool,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64, Vec<String>), DbError> {
        self.start_role_session(role, project_id, force_new, None, body, initiator)
    }

    pub(crate) fn start_role_session(
        &self,
        role: &str,
        project_id: Option<&str>,
        force_new: bool,
        held: Option<&[String]>,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64, Vec<String>), DbError> {
        let mut payload = body.clone();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("role".to_string(), Value::String(role.to_string()));
            if let Some(pid) = project_id {
                obj.insert("projectId".to_string(), Value::String(pid.to_string()));
            }
            obj.entry("purpose".to_string())
                .or_insert_with(|| Value::String(format!("{role} session")));
        }
        let role_owned = role.to_string();
        let pid_owned = project_id.map(ToString::to_string);
        let now = now_iso();
        let data_dir = self.data_dir().map(Path::to_path_buf);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !force_new {
                    repair_empty_waiting_sessions_on_conn(tx)?;
                    repair_duplicate_empty_role_sessions_on_conn(tx)?;
                    if let Some(id) =
                        active_role_session_id_on_conn(tx, &role_owned, pid_owned.as_deref())?
                    {
                        let existing = get_session_on_conn(tx, &id)?;
                        return Ok((existing, 0, Vec::new()));
                    }
                    let (created, seq) = create_session_on_conn_with_data_dir(
                        tx,
                        &payload,
                        data_dir.as_deref(),
                        initiator,
                    )?;
                    return Ok((created, seq, Vec::new()));
                }
                let stale_ids =
                    open_role_session_ids_newest_first(tx, &role_owned, pid_owned.as_deref())?;
                if held.is_some_and(|held| stale_ids.iter().any(|sid| !held.contains(sid))) {
                    return Err(crate::archived_turns::role_sessions_changed(&role_owned));
                }
                for sid in &stale_ids {
                    tx.execute(
                        "UPDATE sessions SET archived_at = ?2, ended_at = COALESCE(ended_at, ?2), \
                         status = 'archived', updated_at = ?2 WHERE id = ?1",
                        params![sid, now],
                    )?;
                    crate::archived_turns::end_running_turns_on_conn(tx, sid, &now)?;
                    close_limit_resume_on_conn(tx, sid, LimitResumeReason::Stopped)?;
                    let updated = get_session_on_conn(tx, sid)?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    append_event_on_conn(
                        tx,
                        Some(sid),
                        "session.updated",
                        &json!({ "session": updated_val, "archived": true }),
                    )?;
                    append_session_archived_on_conn(tx, &updated)?;
                }
                let (created, seq) = create_session_on_conn_with_data_dir(
                    tx,
                    &payload,
                    data_dir.as_deref(),
                    initiator,
                )?;
                Ok((created, seq, stale_ids))
            })
        })
    }

    pub fn list_notices(
        &self,
        project_id: Option<&str>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<Value>, DbError> {
        let allowed = crate::read::allowed_projects_param(allowed_project_ids);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT id, type, target, project_id, session_id, notice, created_at, delivered_at, not_before \
                 FROM notices WHERE (?1 IS NULL OR project_id = ?1) AND {} \
                 ORDER BY created_at DESC LIMIT 200",
                crate::read::row_or_session_in_allowed_projects("notices", 2)
            ))?;
            let rows = stmt
                .query_map(params![project_id, allowed], |r| {
                    let notice_raw: String = r.get(5)?;
                    let notice_json: Value =
                        serde_json::from_str(&notice_raw).unwrap_or(Value::String(notice_raw));
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "type": r.get::<_, String>(1)?,
                        "target": r.get::<_, String>(2)?,
                        "projectId": r.get::<_, Option<String>>(3)?,
                        "sessionId": r.get::<_, Option<String>>(4)?,
                        "notice": notice_json,
                        "createdAt": r.get::<_, String>(6)?,
                        "deliveredAt": r.get::<_, Option<String>>(7)?,
                        "notBefore": r.get::<_, Option<String>>(8)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn create_qa_evidence(&self, body: &Value, submitted_by: &str) -> Result<Value, DbError> {
        let evidence_id = body
            .get("evidenceId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("qa-{}", new_uuid()));
        let project_id = body
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_string();
        let run_id = body
            .get("runId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let layer = body
            .get("layer")
            .and_then(Value::as_str)
            .unwrap_or("release_build")
            .to_string();
        let host_cli = body
            .get("hostCli")
            .and_then(Value::as_str)
            .unwrap_or("af-desk-server")
            .to_string();
        let ext_handoff = body
            .get("externalManualHandoff")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let submitted_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let verdict_status = body
            .get("verdict")
            .and_then(|v| v.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("recorded")
            .to_string();
        let mut record = body.clone();
        if let Some(obj) = record.as_object_mut() {
            obj.insert("evidenceId".to_string(), Value::String(evidence_id.clone()));
            obj.insert("projectId".to_string(), Value::String(project_id.clone()));
            obj.insert("layer".to_string(), Value::String(layer.clone()));
            obj.insert(
                "submittedBy".to_string(),
                Value::String(submitted_by.to_string()),
            );
            obj.insert(
                "submittedAt".to_string(),
                Value::String(submitted_at.clone()),
            );
            obj.entry("artifacts".to_string())
                .or_insert_with(|| json!([]));
        }
        let record_json = serde_json::to_string(&record)?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(created_seq), 0) + 1 FROM qa_evidence_records",
                    [],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO qa_evidence_records \
                     (evidence_id, project_id, run_id, layer, host_cli, external_manual_handoff, \
                      submitted_by, submitted_at, verdict_status, record_json, created_seq) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        evidence_id,
                        project_id,
                        run_id,
                        layer,
                        host_cli,
                        i64::from(ext_handoff),
                        submitted_by,
                        submitted_at,
                        verdict_status,
                        record_json,
                        next_seq
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "qa.evidence.submitted",
                    &json!({ "evidenceId": evidence_id, "projectId": project_id, "layer": layer }),
                )?;
                Ok(record)
            })
        })
    }

    pub fn list_non_af_sessions_with_open_turns(&self) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT s.id FROM sessions s JOIN turns t ON t.session_id = s.id \
                 WHERE s.archived_at IS NULL \
                 AND t.status IN ('running', 'starting', 'queued') ORDER BY s.id ASC",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut ids = Vec::new();
            for row in rows {
                let id = row?;
                if let Ok(sess) = get_session_on_conn(conn, &id)
                    && !sess.is_af_bound()
                {
                    ids.push(id);
                }
            }
            Ok(ids)
        })
    }

    pub fn cancel_active_automation_runs_for_estop(&self) -> Result<usize, DbError> {
        let now = now_iso();
        let err_json = serde_json::to_string(&json!({
            "code": "estop_active",
            "message": "Desk emergency stop is active"
        }))?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(
                    "SELECT r.id, r.session_id FROM automation_runs r \
                     WHERE r.status IN ('queued', 'running')",
                )?;
                let rows: Vec<(String, Option<String>)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut count = 0usize;
                for (run_id, session_id) in rows {
                    if let Some(ref sid) = session_id
                        && let Ok(sess) = get_session_on_conn(tx, sid)
                        && sess.is_af_bound()
                    {
                        continue;
                    }
                    let changed = tx.execute(
                        "UPDATE automation_runs \
                         SET status = 'cancelled', error = ?2, finished_at = COALESCE(finished_at, ?3) \
                         WHERE id = ?1 AND status IN ('queued', 'running')",
                        params![run_id, err_json, now],
                    )?;
                    if changed > 0 {
                        count += 1;
                        let _ = append_event_on_conn(
                            tx,
                            session_id.as_deref(),
                            "automation.run.updated",
                            &json!({
                                "runId": run_id,
                                "status": "cancelled",
                                "reason": "estop_active"
                            }),
                        )?;
                    }
                }
                Ok(count)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use af_protocol::providers::ProviderId;
    use rusqlite::params;
    use serde_json::json;

    use crate::DeskDb;
    use crate::migrate::DbError;
    use crate::write_sessions::TurnOrigin;

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn sending_a_waiting_message_now_tells_that_the_running_turn_ended() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({"provider":"codex","cwd":"/tmp"}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let add = |text: &str| {
            db.append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Owner,
            )
            .unwrap()
        };
        let running = add("one");
        let first = add("two");
        let second = add("three");
        let ended = |after: i64| -> Vec<serde_json::Value> {
            db.list_events_after(after, 100)
                .unwrap()
                .into_iter()
                .filter(|event| event.event_type == "agent.turn.completed")
                .map(|event| event.payload)
                .collect()
        };
        let before = db.head_seq().unwrap();
        let send_now = |sent: &serde_json::Value| {
            db.put_queued_owner_turn_first(&session.id, sent["turnId"].as_str().unwrap())
                .unwrap()
        };

        send_now(&second);
        let told = ended(before);
        assert_eq!(told.len(), 1, "{told:#?}");
        assert_eq!(told[0]["turnId"], running["turnId"]);
        assert_eq!(told[0]["threadId"], running["threadId"]);
        assert_eq!(told[0]["turn"]["status"], "interrupted");
        assert_eq!(told[0]["interrupted"], true);

        send_now(&first);
        assert_eq!(ended(before).len(), 1);
    }

    #[test]
    fn subscription_model_follows_its_queued_message() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({"provider":"codex","cwd":"/tmp","effort":"high"}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.append_session_turn_message(
            &session.id,
            "messages",
            &json!({"text":"first"}),
            TurnOrigin::Host,
        )
        .unwrap();
        let selected = super::ChatTurnModel {
            provider: "claude".into(),
            model: "alpha".into(),
            account_id: Some("qa".into()),
            effort: None,
            clear_effort: false,
            subscription_only: true,
            preserve_account_if_same_provider: false,
        };
        let queued = db
            .append_session_turn_with_model(
                &session.id,
                "messages",
                &json!({"text":"second"}),
                Some(&selected),
                &super::TurnEffortPatch::Unchanged,
                TurnOrigin::Host,
            )
            .unwrap();
        assert_eq!(queued["status"], "queued");
        assert_eq!(db.get_session(&session.id).unwrap().provider, "codex");
        db.start_queued_session_turn(
            &session.id,
            queued["threadId"].as_str().unwrap(),
            queued["turnId"].as_str().unwrap(),
        )
        .unwrap();
        let updated = db.get_session(&session.id).unwrap();
        assert_eq!(updated.provider, "claude");
        assert_eq!(updated.model.as_deref(), Some("alpha"));
        assert_eq!(updated.account_id.as_deref(), Some("qa"));
        assert!(updated.effort.is_none());

        let with_effort = super::ChatTurnModel {
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            account_id: None,
            effort: Some("xhigh".into()),
            clear_effort: false,
            subscription_only: true,
            preserve_account_if_same_provider: false,
        };
        let queued_effort = db
            .append_session_turn_with_model(
                &session.id,
                "messages",
                &json!({"text":"third"}),
                Some(&with_effort),
                &super::TurnEffortPatch::Unchanged,
                TurnOrigin::Host,
            )
            .unwrap();
        assert_eq!(queued_effort["status"], "queued");
        db.start_queued_session_turn(
            &session.id,
            queued_effort["threadId"].as_str().unwrap(),
            queued_effort["turnId"].as_str().unwrap(),
        )
        .unwrap();
        let after_effort = db.get_session(&session.id).unwrap();
        assert_eq!(after_effort.provider, "codex");
        assert_eq!(after_effort.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(after_effort.effort.as_deref(), Some("xhigh"));

        let same_model_unchanged = super::ChatTurnModel {
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            account_id: None,
            effort: None,
            clear_effort: false,
            subscription_only: true,
            preserve_account_if_same_provider: false,
        };
        let queued_unchanged = db
            .append_session_turn_with_model(
                &session.id,
                "messages",
                &json!({"text":"keep effort"}),
                Some(&same_model_unchanged),
                &super::TurnEffortPatch::Unchanged,
                TurnOrigin::Host,
            )
            .unwrap();
        db.start_queued_session_turn(
            &session.id,
            queued_unchanged["threadId"].as_str().unwrap(),
            queued_unchanged["turnId"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            db.get_session(&session.id).unwrap().effort.as_deref(),
            Some("xhigh")
        );

        let same_model_clear = super::ChatTurnModel {
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            account_id: None,
            effort: None,
            clear_effort: true,
            subscription_only: true,
            preserve_account_if_same_provider: false,
        };
        let queued_clear = db
            .append_session_turn_with_model(
                &session.id,
                "messages",
                &json!({"text":"reset effort"}),
                Some(&same_model_clear),
                &super::TurnEffortPatch::Unchanged,
                TurnOrigin::Host,
            )
            .unwrap();
        db.start_queued_session_turn(
            &session.id,
            queued_clear["threadId"].as_str().unwrap(),
            queued_clear["turnId"].as_str().unwrap(),
        )
        .unwrap();
        assert!(db.get_session(&session.id).unwrap().effort.is_none());

        let queued_default_effort = db
            .append_session_turn_with_model(
                &session.id,
                "messages",
                &json!({"text":"fourth"}),
                None,
                &super::TurnEffortPatch::Set("low".into()),
                TurnOrigin::Host,
            )
            .unwrap();
        assert_eq!(queued_default_effort["status"], "queued");
        db.start_queued_session_turn(
            &session.id,
            queued_default_effort["threadId"].as_str().unwrap(),
            queued_default_effort["turnId"].as_str().unwrap(),
        )
        .unwrap();
        let after_default_effort = db.get_session(&session.id).unwrap();
        assert_eq!(after_default_effort.effort.as_deref(), Some("low"));

        let queued_default_clear = db
            .append_session_turn_with_model(
                &session.id,
                "messages",
                &json!({"text":"fifth"}),
                None,
                &super::TurnEffortPatch::Clear,
                TurnOrigin::Host,
            )
            .unwrap();
        db.start_queued_session_turn(
            &session.id,
            queued_default_clear["threadId"].as_str().unwrap(),
            queued_default_clear["turnId"].as_str().unwrap(),
        )
        .unwrap();
        assert!(db.get_session(&session.id).unwrap().effort.is_none());
    }

    #[test]
    fn create_session_persists_provider_model_effort_and_account_id() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

        for (raw_provider, expected_provider, model, effort, account_id) in [
            ("claude", "claude", "opus", "high", "acc-claude-1"),
            ("codex", "codex", "gpt-5.4", "xhigh", "acc-codex-1"),
            ("agy", "agy", "gemini-4-neon-high", "high", "acc-agy-1"),
            (
                "antigravity",
                "agy",
                "claude-opus-5-5-medium",
                "medium",
                "acc-agy-2",
            ),
        ] {
            let (created, _) = db
                .create_session(
                    &json!({
                        "provider": raw_provider,
                        "model": model,
                        "effort": effort,
                        "accountId": account_id,
                        "cwd": "/tmp"
                    }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("create session");
            assert_eq!(created.provider, expected_provider);
            assert_eq!(created.model.as_deref(), Some(model));
            assert_eq!(created.effort.as_deref(), Some(effort));
            assert_eq!(created.account_id.as_deref(), Some(account_id));

            let loaded = db.get_session(&created.id).expect("get session");
            assert_eq!(loaded.provider, expected_provider);
            assert_eq!(loaded.model.as_deref(), Some(model));
            assert_eq!(loaded.effort.as_deref(), Some(effort));
            assert_eq!(loaded.account_id.as_deref(), Some(account_id));
        }
    }

    #[test]
    fn a_new_session_needs_a_registered_provider_and_a_stored_retired_one_stays_readable() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let create = |provider: &str| {
            db.create_session(
                &json!({ "provider": provider, "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
        };
        let is_unknown = |err: &DbError| {
            matches!(
                err,
                DbError::InvalidInput {
                    code: "unknown_provider",
                    ..
                }
            )
        };

        for provider in ProviderId::ALL {
            let (created, _) = create(provider.id()).expect("registered provider");
            assert_eq!(created.provider, provider.id());
        }
        for name in ["cursor", "gemini", "never-registered"] {
            let refused = create(name).expect_err(name);
            assert!(is_unknown(&refused), "{name}: {refused:?}");
        }

        for retired in ["cursor", "gemini"] {
            let (session, _) = create("claude").expect("create session");
            let refused = db
                .update_session(&session.id, &json!({ "provider": retired }))
                .expect_err(retired);
            assert!(is_unknown(&refused), "{retired}: {refused:?}");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                    rusqlite::params![session.id, retired],
                )
                .map_err(DbError::from)
            })
            .expect("store retired provider");

            let (kept, _) = db
                .update_session(
                    &session.id,
                    &json!({ "provider": retired, "title": "kept" }),
                )
                .expect("patch a stored retired session");
            assert_eq!(
                (kept.provider.as_str(), kept.title.as_deref()),
                (retired, Some("kept"))
            );
            assert_eq!(db.get_session(&session.id).expect("read").provider, retired);
            let (moved, _) = db
                .update_session(&session.id, &json!({ "provider": "codex" }))
                .expect("move to a registered provider");
            assert_eq!(moved.provider, "codex");
        }
    }

    #[test]
    fn turn_diff_interrupted_evidence_is_idempotent_and_does_not_change_the_next_turn() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({"provider":"codex","cwd":"/tmp"}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let first = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({"text":"one"}),
                TurnOrigin::Host,
            )
            .unwrap();
        let second = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({"text":"two","whenBusy":"steer"}),
                TurnOrigin::Host,
            )
            .unwrap();
        let tid = first["threadId"].as_str().unwrap();
        let files =
            json!({"files":[{"path":"one","action":"edit","state":"applied"}],"truncated":false});
        for turn in [&first, &first, &second] {
            db.record_interrupted_turn_files(
                &session.id,
                tid,
                turn["turnId"].as_str().unwrap(),
                files.clone(),
            )
            .unwrap();
        }
        let snap = db.session_snapshot(&session.id, None).unwrap();
        assert_eq!(snap.turns[0].status, "interrupted");
        assert_eq!(snap.turns[1].status, "running");
        let snapshot = serde_json::to_value(snap).unwrap();
        let evidence: Vec<_> = snapshot["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["item"]["fileEvidence"].is_object())
            .collect();
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0]["turnId"], first["turnId"]);
        assert_eq!(evidence[0]["item"]["fileEvidence"], files);
    }

    #[test]
    fn append_session_turn_message_respects_when_busy_queue_without_interrupting_active_turn() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let t1 = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "input": { "text": "first" }, "whenBusy": "queue" }),
                TurnOrigin::Host,
            )
            .expect("first turn");
        assert_eq!(t1["status"], "running");
        let t1_id = t1["turnId"].as_str().expect("t1 id").to_string();
        let tid = t1["threadId"].as_str().expect("tid").to_string();

        let t2 = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "input": { "text": "second" }, "whenBusy": "queue" }),
                TurnOrigin::Host,
            )
            .expect("queued turn");
        assert_eq!(t2["status"], "queued");
        let t2_id = t2["turnId"].as_str().expect("t2 id").to_string();
        assert!(
            db.is_session_turn_queued(&sess.id, &t2_id)
                .expect("queued flag")
        );

        let snap_mid = db.session_snapshot(&sess.id, None).expect("snapshot");
        assert_eq!(snap_mid.turns[0].status, "running");
        assert_eq!(snap_mid.turns[1].status, "queued");

        let done1 = db
            .complete_session_turn(&sess.id, &tid, &t1_id, "first reply", Some("tok-1"), None)
            .expect("complete t1");
        assert_eq!(done1["status"], "queued");
        assert!(
            db.start_queued_session_turn(&sess.id, &tid, &t2_id)
                .expect("start t2")
        );
        let done2 = db
            .complete_session_turn(&sess.id, &tid, &t2_id, "second reply", Some("tok-2"), None)
            .expect("complete t2");
        assert_eq!(done2["status"], "idle");

        let snap_final = db.session_snapshot(&sess.id, None).expect("final snapshot");
        assert_eq!(snap_final.turns[0].status, "completed");
        assert_eq!(snap_final.turns[1].status, "completed");
        let item_order: Vec<(&str, &str)> = snap_final
            .items
            .iter()
            .map(|rec| {
                (
                    rec.turn_id.as_str(),
                    rec.item["kind"].as_str().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(
            item_order,
            vec![
                (t1_id.as_str(), "user_message"),
                (t1_id.as_str(), "assistant_message"),
                (t2_id.as_str(), "user_message"),
                (t2_id.as_str(), "assistant_message"),
            ]
        );

        let t3 = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "active" }),
                TurnOrigin::Host,
            )
            .expect("t3");
        assert_eq!(t3["status"], "running");

        let t_omitted = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "omitted-queues" }),
                TurnOrigin::Host,
            )
            .expect("t_omitted");
        assert_eq!(t_omitted["status"], "queued");
        let t_omitted_id = t_omitted["turnId"]
            .as_str()
            .expect("t_omitted id")
            .to_string();

        let next_q = db
            .next_queued_session_turn(&sess.id)
            .expect("next_queued_session_turn")
            .expect("queued turn present");
        assert_eq!(next_q.0, tid);
        assert_eq!(next_q.1, t_omitted_id);
        assert_eq!(next_q.2, "omitted-queues");

        let reject_err = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "reject-me", "whenBusy": "reject" }),
                TurnOrigin::Host,
            )
            .expect_err("reject when busy must return Conflict");
        assert!(matches!(
            reject_err,
            crate::DbError::Conflict {
                code: "turn_running",
                ..
            }
        ));

        let t4 = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "steer-active", "whenBusy": "steer" }),
                TurnOrigin::Host,
            )
            .expect("t4");
        assert_eq!(t4["status"], "running");
        let snap_steer = db.session_snapshot(&sess.id, None).expect("steer snapshot");
        assert_eq!(snap_steer.turns[2].status, "interrupted");
        assert_eq!(snap_steer.turns[3].status, "queued");
        assert_eq!(snap_steer.turns[4].status, "running");

        let t5 = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "interrupt-all", "whenBusy": "interrupt" }),
                TurnOrigin::Host,
            )
            .expect("t5");
        assert_eq!(t5["status"], "running");
        let snap_int = db.session_snapshot(&sess.id, None).expect("int snapshot");
        assert_eq!(snap_int.turns[3].status, "interrupted");
        assert_eq!(snap_int.turns[4].status, "interrupted");
        assert_eq!(snap_int.turns[5].status, "running");

        let invalid_err = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "bad-mode", "whenBusy": "bogus" }),
                TurnOrigin::Host,
            )
            .expect_err("unknown whenBusy must return InvalidInput");
        assert!(matches!(
            invalid_err,
            crate::DbError::InvalidInput {
                code: "invalid_when_busy",
                ..
            }
        ));
    }

    #[test]
    fn when_busy_mode_wire_str_roundtrips_all_variants() {
        use super::WhenBusyMode;

        for mode in WhenBusyMode::ALL {
            assert_eq!(WhenBusyMode::from_wire_str(mode.as_wire_str()), Some(mode));
            assert_eq!(
                WhenBusyMode::from_wire_str(&format!(" {} ", mode.as_wire_str())),
                None
            );
            assert_eq!(
                WhenBusyMode::from_wire_str(&mode.as_wire_str().to_uppercase()),
                None
            );
            assert_eq!(
                WhenBusyMode::from_wire_str(&format!(" {} ", mode.as_wire_str().to_uppercase())),
                None
            );
        }
        assert_eq!(WhenBusyMode::from_wire_str("Queue"), None);
        assert_eq!(WhenBusyMode::from_wire_str(""), None);
        assert_eq!(WhenBusyMode::from_wire_str("unknown"), None);
    }

    #[test]
    fn queued_owner_turn_drops_cancel_only_undelivered_inputs() {
        for action in ["interrupt", "stop", "messages"] {
            let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
            let (session, _) = db
                .create_session(
                    &json!({"provider":"claude", "cwd":"/tmp"}),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap();
            let sid = &session.id;
            let send = |text: &str, origin| {
                db.append_session_turn_message(sid, "messages", &json!({"text":text}), origin)
                    .unwrap()
            };
            let started = send("delivered", TurnOrigin::Owner);
            let pending = send("dropped", TurnOrigin::Owner);
            let host = send("host", TurnOrigin::Host);
            assert_eq!(started["status"], "running");
            assert_eq!(pending["status"], "queued");
            assert_eq!(host["status"], "queued");
            let body = if action == "messages" {
                json!({"text":"replacement", "whenBusy":"interrupt"})
            } else {
                json!({})
            };
            db.append_session_turn_message(sid, action, &body, TurnOrigin::Owner)
                .unwrap();
            let snapshot = db.session_snapshot(sid, None).unwrap();
            for (turn, status, text) in [
                (&started, "completed", "delivered"),
                (&pending, "cancelled", "dropped"),
                (&host, "completed", "host"),
            ] {
                let id = turn["turnId"].as_str().unwrap();
                assert!(
                    snapshot
                        .turns
                        .iter()
                        .any(|t| t.id == id && t.status == "interrupted")
                );
                let item = &snapshot
                    .items
                    .iter()
                    .find(|i| i.turn_id == id)
                    .unwrap()
                    .item;
                assert_eq!(item["status"], status, "{action} {text}");
                assert_eq!(item["input"]["text"], text);
            }
            let events = db.list_events_after(0, 100).unwrap();
            let dropped: Vec<_> = events
                .iter()
                .filter(|e| e.event_type == "message.dequeued")
                .collect();
            assert_eq!(dropped.len(), 1);
            assert_eq!(dropped[0].payload["reason"], "dropped");
            assert_eq!(
                dropped[0].payload["messageId"],
                super::queued_owner_message_id(pending["turnId"].as_str().unwrap())
            );
        }
    }

    #[test]
    fn home_bound_queued_owner_turn_rejects_edit_and_allows_delete() {
        use super::TurnEffortPatch;
        use crate::DbError;
        use rusqlite::OptionalExtension;
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (project, _) = db
            .create_project(&json!({"name": "Bound Proj", "path": "/tmp/bound-proj"}))
            .unwrap();
        let (pm, _, _) = db
            .ensure_role_session_with_archived(
                "pm",
                Some(&project.id),
                false,
                &json!({"provider": "claude"}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let epoch = db.project_target_epoch(&project.id).unwrap().unwrap();
        let direct_guard = crate::pm_swarm::RoleTurnGuard {
            estop_epoch: 0,
            binding: None,
            home_relay: None,
        };
        let running = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "hold pm"}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&direct_guard),
                TurnOrigin::Owner,
            )
            .unwrap();
        assert_eq!(running["status"], "running");

        let raw_text = "original bound instruction";
        let raw_sha256 = crate::write::sha256_lower_hex(raw_text.as_bytes());
        let binding = db
            .create_home_target_binding(crate::pm_swarm::NewHomeTargetBinding {
                home_message_id: "hm-1".to_string(),
                request_id: "req-1".to_string(),
                raw_sha256: raw_sha256.clone(),
                target: Some((project.id.clone(), epoch)),
                candidates: vec![project.id.clone()],
            })
            .unwrap();
        let bound_guard = crate::pm_swarm::RoleTurnGuard {
            estop_epoch: 0,
            binding: Some((binding.binding_id, raw_sha256)),
            home_relay: None,
        };
        let queued = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": raw_text}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&bound_guard),
                TurnOrigin::Owner,
            )
            .unwrap();
        assert_eq!(queued["status"], "queued");
        let queued_turn_id = queued["turnId"].as_str().unwrap();

        let err = db
            .change_queued_owner_turn(&pm.id, queued_turn_id, Some("rewritten text"))
            .unwrap_err();
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "bound_turn_immutable",
                ..
            }
        ));
        let listed = db.list_queued_messages(&pm.id).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].input["text"], raw_text);
        assert_eq!(listed[0].editable, Some(false));

        let after_delete = db
            .change_queued_owner_turn(&pm.id, queued_turn_id, None)
            .unwrap();
        assert!(after_delete.is_empty());
        let remaining_flag: Option<String> = db
            .with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1",
                        [super::home_bound_turn_flag_key(&pm.id, queued_turn_id)],
                        |r| r.get(0),
                    )
                    .optional()?)
            })
            .unwrap();
        assert!(remaining_flag.is_none());
    }

    #[test]
    fn home_bound_turn_flag_skips_running_turns_and_clears_on_delivery_fail_drop_and_prune() {
        use super::TurnEffortPatch;
        use rusqlite::OptionalExtension;

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (project, _) = db
            .create_project(&json!({"name": "Alpha", "path": "/tmp/alpha-flag-test"}))
            .unwrap();
        let (pm, _, _) = db
            .ensure_role_session_with_archived(
                "pm",
                Some(&project.id),
                false,
                &json!({"provider": "claude"}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let epoch = db.project_target_epoch(&project.id).unwrap().unwrap();
        let flag_exists = |turn_id: &str| -> bool {
            db.with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT 1 FROM desk_flags WHERE key = ?1",
                        [super::home_bound_turn_flag_key(&pm.id, turn_id)],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .is_some())
            })
            .unwrap()
        };
        let make_guard = |tag: &str, text: &str| {
            let raw_sha256 = crate::write::sha256_lower_hex(text.as_bytes());
            let binding = db
                .create_home_target_binding(crate::pm_swarm::NewHomeTargetBinding {
                    home_message_id: format!("hm-{tag}"),
                    request_id: format!("req-{tag}"),
                    raw_sha256: raw_sha256.clone(),
                    target: Some((project.id.clone(), epoch.clone())),
                    candidates: vec![project.id.clone()],
                })
                .unwrap();
            crate::pm_swarm::RoleTurnGuard {
                estop_epoch: 0,
                binding: Some((binding.binding_id, raw_sha256)),
                home_relay: None,
            }
        };

        let running_guard = make_guard("run", "immediate running bound turn");
        let running = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "immediate running bound turn"}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&running_guard),
                TurnOrigin::Owner,
            )
            .unwrap();
        assert_eq!(running["status"], "running");
        let running_turn_id = running["turnId"].as_str().unwrap().to_string();
        assert!(!flag_exists(&running_turn_id));

        let q_deliver_guard = make_guard("deliver", "queued then delivered");
        let q_deliver = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "queued then delivered"}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&q_deliver_guard),
                TurnOrigin::Owner,
            )
            .unwrap();
        assert_eq!(q_deliver["status"], "queued");
        let q_deliver_id = q_deliver["turnId"].as_str().unwrap().to_string();
        let q_deliver_thread = q_deliver["threadId"].as_str().unwrap().to_string();
        assert!(flag_exists(&q_deliver_id));

        let q_fail_guard = make_guard("fail", "queued then directly failed");
        let q_fail = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "queued then directly failed"}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&q_fail_guard),
                TurnOrigin::Owner,
            )
            .unwrap();
        let q_fail_id = q_fail["turnId"].as_str().unwrap().to_string();
        let q_fail_thread = q_fail["threadId"].as_str().unwrap().to_string();
        assert!(flag_exists(&q_fail_id));

        let q_drop_guard = make_guard("drop", "queued then dropped on interrupt");
        let q_drop = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "queued then dropped on interrupt"}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&q_drop_guard),
                TurnOrigin::Owner,
            )
            .unwrap();
        let q_drop_id = q_drop["turnId"].as_str().unwrap().to_string();
        assert!(flag_exists(&q_drop_id));

        let q_host_drop_guard = make_guard("host-drop", "non-owner queued then dropped");
        let q_host_drop = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "non-owner queued then dropped"}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&q_host_drop_guard),
                TurnOrigin::Host,
            )
            .unwrap();
        let q_host_drop_id = q_host_drop["turnId"].as_str().unwrap().to_string();
        assert!(flag_exists(&q_host_drop_id));

        let failed = db
            .fail_session_turn(
                &pm.id,
                &q_fail_thread,
                &q_fail_id,
                "provider_contract_denied",
                "denied on recovery",
                None,
            )
            .unwrap();
        assert_eq!(failed["ok"], true);
        assert!(!flag_exists(&q_fail_id));

        let started = db
            .start_queued_session_turn(&pm.id, &q_deliver_thread, &q_deliver_id)
            .unwrap();
        assert!(started);
        assert!(!flag_exists(&q_deliver_id));

        let _ = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "interrupt queued turns", "whenBusy": "interrupt"}),
                (None, &TurnEffortPatch::Unchanged),
                None,
                TurnOrigin::Owner,
            )
            .unwrap();
        assert!(!flag_exists(&q_drop_id));
        assert!(!flag_exists(&q_host_drop_id));

        let q_archived_guard = make_guard("archived", "queued on archived session");
        let q_archived = db
            .append_session_turn_guarded(
                &pm.id,
                "messages",
                &json!({"text": "queued on archived session"}),
                (None, &TurnEffortPatch::Unchanged),
                Some(&q_archived_guard),
                TurnOrigin::Owner,
            )
            .unwrap();
        let q_archived_id = q_archived["turnId"].as_str().unwrap().to_string();
        assert!(flag_exists(&q_archived_id));
        db.set_session_archived(&pm.id, true).unwrap();

        db.with_conn(|conn| {
            crate::write::set_policy_flag_on_tx(
                conn,
                &super::home_bound_turn_flag_key(&pm.id, &running_turn_id),
                "stale-hash",
                1,
            )?;
            crate::write::set_policy_flag_on_tx(
                conn,
                &super::home_bound_turn_flag_key(&pm.id, "missing-turn"),
                "stale-hash",
                1,
            )?;
            Ok(())
        })
        .unwrap();
        assert!(flag_exists(&running_turn_id));
        assert!(flag_exists("missing-turn"));

        let pruned = db.prune_orphaned_home_bound_turns().unwrap();
        assert_eq!(pruned, 2);
        assert!(!flag_exists(&running_turn_id));
        assert!(!flag_exists("missing-turn"));
        assert!(flag_exists(&q_archived_id));
    }

    #[test]
    fn home_bound_turn_survives_archive_restart_unarchive_with_colon_session_id() {
        use super::TurnEffortPatch;
        use crate::DbError;

        let db_path =
            std::env::temp_dir().join(format!("af-colon-restart-{}.db", crate::write::new_uuid()));
        let (sid, bound_turn_id, raw_text) = {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).unwrap();
            let (project, _) = db
                .create_project(&json!({"name": "ColonProj", "path": "/tmp/colon-proj"}))
                .unwrap();
            let (pm, _) = db
                .create_session(
                    &json!({
                        "id": "pm:alpha",
                        "provider": "claude",
                        "cwd": "/tmp/colon-proj",
                        "role": "agent",
                        "projectId": project.id
                    }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap();
            assert_eq!(pm.id, "pm:alpha");
            let epoch = db.project_target_epoch(&project.id).unwrap().unwrap();
            let direct_guard = crate::pm_swarm::RoleTurnGuard {
                estop_epoch: 0,
                binding: None,
                home_relay: None,
            };
            let running = db
                .append_session_turn_guarded(
                    &pm.id,
                    "messages",
                    &json!({"text": "hold colon pm"}),
                    (None, &TurnEffortPatch::Unchanged),
                    Some(&direct_guard),
                    TurnOrigin::Owner,
                )
                .unwrap();
            assert_eq!(running["status"], "running");

            let raw_text = "COLON_SESSION_BOUND_PROMPT";
            let raw_sha256 = crate::write::sha256_lower_hex(raw_text.as_bytes());
            let binding = db
                .create_home_target_binding(crate::pm_swarm::NewHomeTargetBinding {
                    home_message_id: "hm-colon".to_string(),
                    request_id: "req-colon".to_string(),
                    raw_sha256: raw_sha256.clone(),
                    target: Some((project.id.clone(), epoch)),
                    candidates: vec![project.id.clone()],
                })
                .unwrap();
            let bound_guard = crate::pm_swarm::RoleTurnGuard {
                estop_epoch: 0,
                binding: Some((binding.binding_id, raw_sha256)),
                home_relay: None,
            };
            let queued = db
                .append_session_turn_guarded(
                    &pm.id,
                    "messages",
                    &json!({"text": raw_text}),
                    (None, &TurnEffortPatch::Unchanged),
                    Some(&bound_guard),
                    TurnOrigin::Owner,
                )
                .unwrap();
            assert_eq!(queued["status"], "queued");
            let bound_turn_id = queued["turnId"].as_str().unwrap().to_string();
            db.set_session_archived(&pm.id, true).unwrap();
            (pm.id, bound_turn_id, raw_text.to_string())
        };

        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).unwrap();
        reopened.set_session_archived(&sid, false).unwrap();

        let listed = reopened.list_queued_messages(&sid).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].input["text"], raw_text);
        assert_eq!(listed[0].editable, Some(false));

        let err = reopened
            .change_queued_owner_turn(&sid, &bound_turn_id, Some("tampered after restart"))
            .unwrap_err();
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "bound_turn_immutable",
                ..
            }
        ));
        drop(reopened);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    }

    #[test]
    fn home_bound_turn_prune_fails_closed_and_rolls_back_on_lookup_error() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE desk_flags (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
             INSERT INTO desk_flags (key, value, updated_at) VALUES
               ('home_bound_turn:malformed_no_colon', 'h0', 1),
               ('home_bound_turn:pm:alpha:turn-1', 'h1', 1);",
        )
        .unwrap();

        let err = crate::write::prune_orphaned_home_bound_turns_on_conn(&conn).unwrap_err();
        assert!(matches!(err, crate::DbError::Sqlite(_)));

        let remaining: i64 = conn
            .query_row("SELECT COUNT(1) FROM desk_flags", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining, 2);
    }

    #[test]
    fn material_ref_queued_owner_turn_rejects_edit_and_allows_delete() {
        use super::TurnEffortPatch;
        use crate::DbError;
        use rusqlite::OptionalExtension;

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (project, _) = db
            .create_project(&json!({"name": "MatProj", "path": "/tmp/mat-proj"}))
            .unwrap();
        let (sess, _) = db
            .create_session(
                &json!({"provider": "claude", "cwd": "/tmp/mat-proj", "projectId": project.id}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let mat_ref = json!({
            "id": "ZG9jcy9kcmFmdC5tZA",
            "projectId": project.id,
            "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "kind": "document"
        });

        let running = db
            .append_session_turn_guarded(
                &sess.id,
                "messages",
                &json!({"text": "Summarize draft.md", "materialRef": mat_ref}),
                (None, &TurnEffortPatch::Unchanged),
                None,
                TurnOrigin::Owner,
            )
            .unwrap();
        assert_eq!(running["status"], "running");
        let running_id = running["turnId"].as_str().unwrap();
        let running_flag: Option<String> = db
            .with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1",
                        [super::home_bound_turn_flag_key(&sess.id, running_id)],
                        |r| r.get(0),
                    )
                    .optional()?)
            })
            .unwrap();
        assert!(running_flag.is_none());

        let queued = db
            .append_session_turn_guarded(
                &sess.id,
                "messages",
                &json!({"text": "Summarize draft.md", "materialRef": mat_ref}),
                (None, &TurnEffortPatch::Unchanged),
                None,
                TurnOrigin::Owner,
            )
            .unwrap();
        assert_eq!(queued["status"], "queued");
        let queued_id = queued["turnId"].as_str().unwrap();

        let listed = db.list_queued_messages(&sess.id).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].editable, Some(false));

        let err = db
            .change_queued_owner_turn(&sess.id, queued_id, Some("Review PR using draft.md"))
            .unwrap_err();
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "bound_turn_immutable",
                ..
            }
        ));

        let after_delete = db
            .change_queued_owner_turn(&sess.id, queued_id, None)
            .unwrap();
        assert!(after_delete.is_empty());
        let remaining_flag: Option<String> = db
            .with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1",
                        [super::home_bound_turn_flag_key(&sess.id, queued_id)],
                        |r| r.get(0),
                    )
                    .optional()?)
            })
            .unwrap();
        assert!(remaining_flag.is_none());
    }

    #[test]
    fn queued_owner_turn_edits_preserve_identity_attachments_and_host_order() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let create = || {
            db.create_session(
                &json!({"provider":"claude","cwd":"/tmp"}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap()
            .0
        };
        let sid = create().id;
        let other = create().id;
        let append = |payload: serde_json::Value, origin| {
            db.append_session_turn_message(&sid, "messages", &payload, origin)
                .unwrap()
        };
        let running = append(json!({"text":"first"}), TurnOrigin::Owner);
        let file = json!({"id":"queued-artifact","name":"photo.png"});
        let payload = json!({"input":{"text":"second","attachments":[file]},"clientMessageId":"owner-second"});
        let held = append(payload.clone(), TurnOrigin::Owner);
        assert_eq!(append(payload, TurnOrigin::Owner)["duplicate"], true);
        let third = append(json!({"text":"host-only"}), TurnOrigin::Host);
        let fourth = append(
            json!({"text":"fourth", "clientMessageId":"owner-fourth"}),
            TurnOrigin::Owner,
        );
        let tid = held["turnId"].as_str().unwrap();
        let queued = db.list_queued_messages(&sid).unwrap();
        assert_eq!(queued.len(), 2);
        assert_eq!(super::queued_owner_turn_id(&queued[0].id), Some(tid));
        assert_eq!(queued[1].input["text"], "fourth");
        assert!(db.change_queued_owner_turn(&other, tid, None).is_err());
        assert!(
            db.change_queued_owner_turn(&sid, third["turnId"].as_str().unwrap(), Some("forged"))
                .is_err()
        );
        assert!(db.peek_queued_message(&sid, &queued[0].id).is_err());
        assert!(
            db.delete_or_send_queued_message(&sid, &queued[0].id, true)
                .is_err()
        );
        db.change_queued_owner_turn(&sid, tid, Some("edited"))
            .unwrap();
        let dropped = fourth["turnId"].as_str().unwrap();
        db.change_queued_owner_turn(&sid, dropped, None).unwrap();
        assert!(
            db.change_queued_owner_turn(&sid, dropped, Some("restore"))
                .is_err()
        );
        assert!(
            db.append_session_turn_message(
                &sid,
                "messages",
                &json!({"text":"fourth","clientMessageId":"owner-fourth"}),
                TurnOrigin::Owner
            )
            .is_err()
        );
        let (thread, next, prompt, attachments) = db
            .next_queued_session_turn_with_attachments(&sid)
            .unwrap()
            .unwrap();
        assert_eq!(next, tid);
        assert_eq!(prompt, "edited");
        assert_eq!(attachments, vec![file]);
        db.complete_session_turn(
            &sid,
            &thread,
            running["turnId"].as_str().unwrap(),
            "ok",
            None,
            None,
        )
        .unwrap();
        assert!(db.start_queued_session_turn(&sid, &thread, tid).unwrap());
        assert!(
            db.change_queued_owner_turn(&sid, tid, Some("late"))
                .is_err()
        );
        assert!(db.change_queued_owner_turn(&sid, tid, None).is_err());
        assert!(db.list_queued_messages(&sid).unwrap().is_empty());
        assert_eq!(
            db.next_queued_session_turn(&sid).unwrap().unwrap().2,
            "host-only"
        );
        let events = db.list_events_after(0, 100).unwrap();
        let delivered: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == "agent.item.completed")
            .filter(|e| e.payload["turnId"] == tid || e.payload["turnId"] == dropped)
            .collect();
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].payload["item"]["input"]["text"], "edited");
        assert_eq!(delivered[0].payload["item"]["id"], held["itemId"]);
        let changes: Vec<_> = events
            .iter()
            .filter(|e| e.event_type.starts_with("message."))
            .collect();
        assert_eq!(changes.len(), 5);
        assert_eq!(changes[0].payload["message"]["id"], queued[0].id);
        assert_eq!(changes[2].payload["text"], "edited");
        assert_eq!(changes[3].payload["reason"], "deleted");
        assert_eq!(changes[4].payload["reason"], "sent");
    }

    #[test]
    fn multi_queued_turns_preserve_timeline_order_when_first_queued_starts() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let ta = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "msg A" }),
                TurnOrigin::Host,
            )
            .expect("ta");
        let ta_id = ta["turnId"].as_str().expect("ta id").to_string();
        let tid = ta["threadId"].as_str().expect("tid").to_string();

        let tb = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "msg B" }),
                TurnOrigin::Host,
            )
            .expect("tb queued");
        assert_eq!(tb["status"], "queued");
        let tb_id = tb["turnId"].as_str().expect("tb id").to_string();

        let tc = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "msg C" }),
                TurnOrigin::Host,
            )
            .expect("tc queued");
        assert_eq!(tc["status"], "queued");
        let tc_id = tc["turnId"].as_str().expect("tc id").to_string();

        db.complete_session_turn(&sess.id, &tid, &ta_id, "reply A", None, None)
            .expect("complete ta");
        assert!(
            db.start_queued_session_turn(&sess.id, &tid, &tb_id)
                .expect("start tb")
        );

        let snap = db.session_snapshot(&sess.id, None).expect("snapshot");
        let order: Vec<(&str, &str)> = snap
            .items
            .iter()
            .map(|rec| {
                (
                    rec.turn_id.as_str(),
                    rec.item["kind"].as_str().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(
            order,
            vec![
                (ta_id.as_str(), "user_message"),
                (ta_id.as_str(), "assistant_message"),
                (tb_id.as_str(), "user_message"),
                (tc_id.as_str(), "user_message"),
            ]
        );
    }

    #[test]
    fn session_turn_and_queue_enforce_client_message_id_idempotency() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let first = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "deploy check", "clientMessageId": "retry-1" }),
                TurnOrigin::Host,
            )
            .expect("first send");
        assert_eq!(first["status"], "running");
        assert_eq!(first["clientMessageId"], "retry-1");
        assert!(first.get("duplicate").is_none());

        let dup_reject = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({
                    "text": "deploy check",
                    "clientMessageId": "retry-1",
                    "whenBusy": "reject"
                }),
                TurnOrigin::Host,
            )
            .expect("duplicate retry must not fail with turn_running");
        assert_eq!(dup_reject["duplicate"], true);
        assert_eq!(dup_reject["turnId"], first["turnId"]);
        assert_eq!(dup_reject["itemId"], first["itemId"]);
        assert_eq!(dup_reject["status"], "running");

        let queued = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "input": { "text": "follow up", "clientMessageId": "retry-2" } }),
                TurnOrigin::Host,
            )
            .expect("queued send");
        assert_eq!(queued["status"], "queued");
        assert_eq!(queued["clientMessageId"], "retry-2");

        let queued_dup = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({
                    "text": "follow up",
                    "clientMessageId": "retry-2",
                    "whenBusy": "interrupt"
                }),
                TurnOrigin::Host,
            )
            .expect("duplicate queued retry must not interrupt active turn");
        assert_eq!(queued_dup["duplicate"], true);
        assert_eq!(queued_dup["turnId"], queued["turnId"]);
        assert_eq!(queued_dup["status"], "queued");

        let snap = db.session_snapshot(&sess.id, None).expect("snapshot");
        assert_eq!(snap.turns.len(), 2);
        assert_eq!(snap.turns[0].status, "running");
        assert_eq!(snap.turns[1].status, "queued");
        assert_eq!(snap.items.len(), 2);

        let invalid = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "bad", "clientMessageId": 12345 }),
                TurnOrigin::Host,
            )
            .expect_err("non-string clientMessageId must fail fast");
        assert!(matches!(
            invalid,
            crate::DbError::InvalidInput {
                code: "invalid_client_message_id",
                ..
            }
        ));

        let (q1, all1) = db
            .enqueue_session_message(
                &sess.id,
                &json!({ "text": "queued payload", "clientMessageId": "q-retry-1" }),
                Some("human"),
                None,
            )
            .expect("enqueue first");
        assert_eq!(all1.len(), 1);
        let (q2, all2) = db
            .enqueue_session_message(
                &sess.id,
                &json!({ "text": "queued payload", "clientMessageId": "q-retry-1" }),
                Some("human"),
                None,
            )
            .expect("enqueue duplicate");
        assert_eq!(q1.id, q2.id);
        assert_eq!(all2.len(), 1);

        let bad_patch = db
            .update_queued_message(
                &sess.id,
                &q1.id,
                &json!({ "text": "edited", "clientMessageId": "x".repeat(257) }),
            )
            .expect_err("oversized clientMessageId on queue patch must fail fast");
        assert!(matches!(
            bad_patch,
            crate::DbError::InvalidInput {
                code: "invalid_client_message_id",
                ..
            }
        ));
    }

    #[test]
    fn shared_worktree_check_detects_other_live_sessions_only() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (s1, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "cwd": "/tmp/wt-shared"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "cwd": "/tmp/wt-shared"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_path = '/tmp/wt-shared' WHERE id IN (?1, ?2)",
                rusqlite::params![s1.id, s2.id],
            )?;
            Ok(())
        })
        .expect("set worktree_path");

        assert!(
            db.has_other_live_session_in_worktree(&s1.id, "/tmp/wt-shared")
                .expect("shared check")
        );
        db.set_session_archived(&s2.id, true).expect("archive s2");
        assert!(
            !db.has_other_live_session_in_worktree(&s1.id, "/tmp/wt-shared")
                .expect("archived peer should not block removal by last live session")
        );
        db.mark_worktree_removed_for_path(&s1.id, "/tmp/wt-shared", &[])
            .expect("mark worktree removed across co-owners");
        assert!(
            db.get_session(&s1.id)
                .expect("s1")
                .worktree_removed_at
                .is_some()
        );
        assert!(
            db.get_session(&s2.id)
                .expect("s2")
                .worktree_removed_at
                .is_some()
        );
    }

    #[test]
    fn repair_orphaned_running_turns_preserves_queued_session_status_on_restart() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (sess_with_queue, _) = db
            .create_session(
                &json!({ "provider": "codex", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("session with queue");
        let (sess_without_queue, _) = db
            .create_session(
                &json!({ "provider": "codex", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("session without queue");

        db.append_session_turn_message(
            &sess_with_queue.id,
            "messages",
            &json!({ "text": "t1" }),
            TurnOrigin::Host,
        )
        .expect("t1");
        db.append_session_turn_message(
            &sess_with_queue.id,
            "messages",
            &json!({ "text": "t2" }),
            TurnOrigin::Host,
        )
        .expect("t2 queued");
        db.append_session_turn_message(
            &sess_without_queue.id,
            "messages",
            &json!({ "text": "s1" }),
            TurnOrigin::Host,
        )
        .expect("s1");

        db.with_conn(|conn| {
            super::repair_orphaned_running_turns_on_conn(conn)?;
            Ok(())
        })
        .expect("repair orphaned running turns");

        let after_with_queue = db.get_session(&sess_with_queue.id).expect("load queued");
        assert_eq!(after_with_queue.status, "queued");
        let next_q = db
            .next_queued_session_turn(&sess_with_queue.id)
            .expect("next queued")
            .expect("queued turn survives restart");
        assert_eq!(next_q.2, "t2");

        let after_without_queue = db.get_session(&sess_without_queue.id).expect("load idle");
        assert_eq!(after_without_queue.status, "idle");
    }

    #[test]
    fn fork_session_preserves_inheritance_unless_source_or_request_is_explicit() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (proj, _) = db
            .create_project(&json!({ "name": "ForkProj", "path": "/tmp/fork-proj" }))
            .expect("create project");

        let (inherited_src, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "autonomy": "auto",
                    "startMeta": { "autonomyExplicit": false },
                    "cwd": "/tmp/fork-proj"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create inherited source");
        let (forked_inherited, _) = db
            .fork_session(
                &inherited_src.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("fork inherited source");
        assert_eq!(forked_inherited.autonomy, "auto");
        assert_eq!(
            forked_inherited
                .start_meta
                .as_ref()
                .and_then(|m| m.get("autonomyExplicit"))
                .and_then(serde_json::Value::as_bool),
            Some(false)
        );

        let (forked_resolved_override, _) = db
            .fork_session(
                &inherited_src.id,
                &json!({ "autonomy": "read_only", "startMeta": { "autonomyExplicit": false } }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("fork inherited source with resolved read_only");
        assert_eq!(forked_resolved_override.autonomy, "read_only");
        assert_eq!(
            forked_resolved_override
                .start_meta
                .as_ref()
                .and_then(|m| m.get("autonomyExplicit"))
                .and_then(serde_json::Value::as_bool),
            Some(false)
        );

        let (forked_explicit_req, _) = db
            .fork_session(
                &inherited_src.id,
                &json!({ "autonomy": "supervised" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("fork with explicit request autonomy");
        assert_eq!(forked_explicit_req.autonomy, "supervised");
        assert_eq!(
            forked_explicit_req
                .start_meta
                .as_ref()
                .and_then(|m| m.get("autonomyExplicit"))
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );

        let (explicit_src, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "autonomy": "read_only",
                    "cwd": "/tmp/fork-proj"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create explicit source");
        let (forked_from_explicit, _) = db
            .fork_session(
                &explicit_src.id,
                &json!({ "autonomy": "full", "startMeta": { "autonomyExplicit": false } }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("fork explicit source preserves source autonomy");
        assert_eq!(forked_from_explicit.autonomy, "read_only");
        assert_eq!(
            forked_from_explicit
                .start_meta
                .as_ref()
                .and_then(|m| m.get("autonomyExplicit"))
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn a_patch_saves_only_a_permission_it_can_read() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let providers = crate::settings::KNOWN_PROVIDER_IDS
            .iter()
            .copied()
            .chain(["acme-local"]);
        for provider in providers {
            let (chat, _) = db
                .create_session(
                    &json!({ "provider": crate::settings::KNOWN_PROVIDER_IDS[0], "autonomy": "full", "cwd": "/tmp" }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("create chat");
            db.with_conn(|conn| {
                Ok(conn.execute(
                    "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                    [chat.id.as_str(), provider],
                )?)
            })
            .expect("store provider");
            assert_eq!(
                db.get_session(&chat.id).expect("read chat").provider,
                provider
            );
            for (written, saved) in [
                (json!("not-a-level"), "full"),
                (json!(""), "full"),
                (json!(null), "full"),
                (json!(7), "full"),
                (json!("workspace_auto"), "auto"),
                (json!("read_only"), "read_only"),
                (json!("not-a-level"), "read_only"),
                (json!("supervised"), "supervised"),
                (json!("full"), "full"),
            ] {
                let (patched, _) = db
                    .update_session(&chat.id, &json!({ "autonomy": written }))
                    .expect("patch chat");
                assert_eq!(patched.autonomy, saved, "{provider} {written}");
            }
        }
    }

    #[test]
    fn forking_a_review_or_side_chat_starts_read_only_unless_a_permission_is_written() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let providers = crate::settings::KNOWN_PROVIDER_IDS
            .iter()
            .copied()
            .chain(["acme-local"]);
        for provider in providers {
            let is_registered = af_protocol::providers::ProviderId::ALL
                .iter()
                .any(|registered| registered.id() == provider);
            let stand_in = if is_registered { provider } else { "claude" };
            for kind in ["review", "side_chat", "fork", "handoff"] {
                for is_explicit in [true, false] {
                    let (source, _) = db
                        .create_session(
                            &json!({
                                "provider": stand_in,
                                "autonomy": "auto",
                                "startMeta": { "autonomyExplicit": is_explicit },
                                "forkedFrom": { "sessionId": "source", "kind": kind },
                                "cwd": "/tmp",
                            }),
                            crate::write_usage::UsageInitiatorKind::Unknown,
                        )
                        .expect("create source");
                    db.with_conn(|conn| {
                        Ok(conn.execute(
                            "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                            rusqlite::params![source.id, provider],
                        )?)
                    })
                    .expect("store provider");
                    let fork = |mut body: serde_json::Value| {
                        if !is_registered {
                            body["provider"] = json!(stand_in);
                        }
                        db.fork_session(
                            &source.id,
                            &body,
                            crate::write_usage::UsageInitiatorKind::Unknown,
                        )
                        .expect("fork")
                        .0
                        .autonomy
                    };
                    let is_read_only = matches!(kind, "review" | "side_chat");
                    let label = format!("{provider} {kind} {is_explicit}");
                    let inherited = if is_read_only { "read_only" } else { "auto" };
                    assert_eq!(fork(json!({})), inherited, "{label}");
                    let from_settings =
                        json!({ "autonomy": "full", "startMeta": { "autonomyExplicit": false } });
                    let expected = match (is_read_only, is_explicit) {
                        (true, _) => "read_only",
                        (false, true) => "auto",
                        (false, false) => "full",
                    };
                    assert_eq!(fork(from_settings), expected, "{label}");
                    assert_eq!(fork(json!({ "autonomy": "full" })), "full", "{label}");
                    let unknown = json!({ "autonomy": "not-a-level" });
                    assert_eq!(fork(unknown), inherited, "{label}");
                    let alias = json!({ "autonomy": "workspace_auto" });
                    assert_eq!(fork(alias), "auto", "{label}");
                }
            }
        }
    }

    #[test]
    fn session_cwd_defaults_to_project_path_when_placeholder_and_preserves_explicit() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({
                "name": "cwd-proj",
                "path": "/tmp/cwd-proj-root"
            }))
            .expect("create project");

        let (omitted_worker, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "worker"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("omitted worker cwd");
        assert_eq!(omitted_worker.cwd, "/tmp/cwd-proj-root");
        assert_eq!(omitted_worker.autonomy, "auto");

        let (dot_worker, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "worker",
                    "cwd": "."
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("dot worker cwd");
        assert_eq!(dot_worker.cwd, "/tmp/cwd-proj-root");

        let (omitted_pm, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "pm"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("omitted pm cwd");
        assert_eq!(omitted_pm.cwd, ".");
        assert_eq!(omitted_pm.autonomy, "read_only");

        let (dot_pm, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "."
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("dot pm cwd");
        assert_eq!(dot_pm.cwd, ".");
        assert_eq!(dot_pm.autonomy, "read_only");

        let (explicit, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "/tmp/custom-workdir"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("explicit cwd");
        assert_eq!(explicit.cwd, "/tmp/custom-workdir");

        let (no_project, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "orchestrator"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("no project");
        assert_eq!(no_project.cwd, ".");

        let tmp_dir =
            std::env::temp_dir().join(format!("af-pm-leader-db-{}", crate::write::new_uuid()));
        let data_dir = tmp_dir.join("data");
        std::fs::create_dir_all(&data_dir).expect("mkdir data");
        let file_db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("file db");
        let (f_proj, _) = file_db
            .create_project(&json!({
                "name": "file-proj",
                "path": "/tmp/file-proj-root"
            }))
            .expect("create file project");
        let expected_leader = super::resolve_leader_project_workspace_path(&data_dir, &f_proj.id);
        let (pm_file, _) = file_db
            .create_session(
                &json!({
                    "projectId": f_proj.id,
                    "provider": "claude",
                    "role": "pm"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create pm on file db");
        assert_eq!(pm_file.autonomy, "read_only");
        assert_eq!(pm_file.cwd, expected_leader.display().to_string());
        let (pm_file_repo_cwd, _) = file_db
            .create_session(
                &json!({
                    "projectId": f_proj.id,
                    "provider": "codex",
                    "role": "pm",
                    "cwd": "/tmp/file-proj-root"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("pm with repo cwd resolves to leader dir");
        assert_eq!(pm_file_repo_cwd.autonomy, "read_only");
        assert_eq!(pm_file_repo_cwd.cwd, expected_leader.display().to_string());
        let (pm_file_wt_and_subdir, _) = file_db
            .create_session(
                &json!({
                    "projectId": f_proj.id,
                    "provider": "claude",
                    "worktreePath": "/tmp/file-proj-root",
                    "cwd": "/tmp/file-proj-root/nested/subdir"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("pm ignoring worktreePath and redirecting project subdir");
        assert_eq!(pm_file_wt_and_subdir.role, "pm");
        assert_eq!(pm_file_wt_and_subdir.autonomy, "read_only");
        assert_eq!(pm_file_wt_and_subdir.worktree_path, None);
        assert_eq!(
            pm_file_wt_and_subdir.cwd,
            expected_leader.display().to_string()
        );
        let (pm_file_wt_only, _) = file_db
            .create_session(
                &json!({
                    "projectId": f_proj.id,
                    "provider": "claude",
                    "role": "pm",
                    "worktreePath": "/tmp/some-worktree"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("pm with worktreePath resolves to leader dir");
        assert_eq!(pm_file_wt_only.worktree_path, None);
        assert_eq!(pm_file_wt_only.cwd, expected_leader.display().to_string());
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(
            super::resolve_session_cwd_from_project(
                Some("/tmp/wt-path"),
                ".",
                Some("/tmp/cwd-proj-root"),
            ),
            "/tmp/wt-path"
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(None, ".", Some("/tmp/cwd-proj-root")),
            "/tmp/cwd-proj-root"
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(
                None,
                "/tmp/explicit",
                Some("/tmp/cwd-proj-root"),
            ),
            "/tmp/explicit"
        );
    }

    #[test]
    fn compact_interrupts_the_running_turn_and_keeps_completed_and_queued_turns() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE sessions SET provider = 'first-seen-provider' WHERE id = ?1",
                [&session.id],
            )?)
        })
        .expect("store unregistered provider");
        assert_eq!(
            db.get_session(&session.id).expect("session").provider,
            "first-seen-provider"
        );

        let finished = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "done turn" }),
                TurnOrigin::Host,
            )
            .expect("append finished turn");
        let finished_id = finished["turnId"].as_str().expect("finished turnId");
        let thread_id = finished["threadId"].as_str().expect("threadId");
        db.complete_session_turn(&session.id, thread_id, finished_id, "all set", None, None)
            .expect("complete first turn");

        let running = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "active turn" }),
                TurnOrigin::Host,
            )
            .expect("append running turn");
        let running_id = running["turnId"].as_str().expect("running turnId");
        let queued = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "queued turn" }),
                TurnOrigin::Host,
            )
            .expect("append queued turn");
        let queued_id = queued["turnId"].as_str().expect("queued turnId");
        assert_eq!(queued["status"], "queued");

        let compact = db
            .append_session_turn_message(&session.id, "compact", &json!({}), TurnOrigin::Host)
            .expect("compact session");
        assert_eq!(compact["status"], "queued");
        assert_eq!(compact["turnId"], running["turnId"]);
        assert_eq!(
            db.get_session(&session.id).expect("session").status,
            "queued"
        );

        let turns = db.list_turns(&session.id).expect("list turns");
        let status_for = |id: &str| {
            turns
                .iter()
                .find(|t| t.id == id)
                .map(|t| (t.status.as_str(), t.completed_at.is_some()))
        };
        assert_eq!(status_for(finished_id), Some(("completed", true)));
        assert_eq!(status_for(running_id), Some(("interrupted", true)));
        assert_eq!(status_for(queued_id), Some(("queued", false)));

        let again = db
            .append_session_turn_message(&session.id, "compact", &json!({}), TurnOrigin::Host)
            .expect("compact a resting session");
        assert!(again["turnId"].is_null(), "{again}");
        let next = db
            .next_queued_session_turn(&session.id)
            .expect("next queued")
            .expect("still queued");
        assert_eq!(next.1, queued_id);
    }

    #[test]
    fn unsupported_derived_session_actions_fail_closed_without_interrupting_turns() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let running = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "active turn" }),
                TurnOrigin::Host,
            )
            .expect("append running turn");
        let running_id = running["turnId"].as_str().expect("running turnId");
        let queued = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "queued turn" }),
                TurnOrigin::Host,
            )
            .expect("append queued turn");
        let queued_id = queued["turnId"].as_str().expect("queued turnId");

        for action in ["side-chat", "review", "handoff", "promote"] {
            let err = db
                .append_session_turn_message(
                    &session.id,
                    action,
                    &json!({ "text": "probe" }),
                    TurnOrigin::Host,
                )
                .expect_err("derived action must fail closed");
            assert!(
                matches!(
                    err,
                    crate::DbError::InvalidInput {
                        code: "unsupported_turn_action",
                        ..
                    }
                ),
                "unexpected error for {action}: {err:?}"
            );
        }

        assert_eq!(
            db.get_session(&session.id).expect("session").status,
            "running"
        );
        let turns = db.list_turns(&session.id).expect("list turns");
        assert_eq!(turns.len(), 2);
        assert_eq!(
            turns
                .iter()
                .find(|t| t.id == running_id)
                .map(|t| t.status.as_str()),
            Some("running")
        );
        assert_eq!(
            turns
                .iter()
                .find(|t| t.id == queued_id)
                .map(|t| t.status.as_str()),
            Some("queued")
        );
    }

    #[test]
    fn next_queued_session_turn_with_attachments_and_register_artifact_roundtrip() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "codex", "cwd": "/tmp/ws" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let _running = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "first turn" }),
                TurnOrigin::Host,
            )
            .expect("first turn");

        let queued_att = json!({
            "id": "art-queued-1",
            "type": "image",
            "kind": "image",
            "name": "shot.png",
            "mimeType": "image/png",
            "mediaType": "image/png",
            "sizeBytes": 12,
            "path": "/tmp/data/chat-attachments/sessions/s1/art-queued-1-shot.png",
            "source": { "type": "artifact", "artifactId": "art-queued-1" }
        });
        db.register_artifact(&super::RegisterArtifactParams {
            id: "art-queued-1",
            kind: "image",
            name: "shot.png",
            media_type: "image/png",
            rel_path: "chat-attachments/sessions/s1/art-queued-1-shot.png",
            size_bytes: 12,
            sha256: Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"),
            project_id: None,
            session_id: Some(&session.id),
        })
        .expect("register artifact");
        let art = db.get_artifact("art-queued-1").expect("get artifact");
        assert_eq!(art.kind, "image");
        assert_eq!(art.media_type, "image/png");
        assert_eq!(
            art.path,
            "chat-attachments/sessions/s1/art-queued-1-shot.png"
        );

        let queued = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({
                    "input": {
                        "text": "check queued image",
                        "attachments": [queued_att]
                    }
                }),
                TurnOrigin::Host,
            )
            .expect("queued turn");
        let queued_id = queued["turnId"].as_str().expect("queued turnId");

        let (_tid, next_turn_id, prompt, attachments) = db
            .next_queued_session_turn_with_attachments(&session.id)
            .expect("next queued")
            .expect("some queued");
        assert_eq!(next_turn_id, queued_id);
        assert_eq!(prompt, "check queued image");
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0]["id"], "art-queued-1");
        assert_eq!(
            attachments[0]["path"],
            "/tmp/data/chat-attachments/sessions/s1/art-queued-1-shot.png"
        );
        assert_eq!(attachments[0]["source"]["type"], "artifact");
        assert_eq!(attachments[0]["source"]["artifactId"], "art-queued-1");
    }

    #[test]
    fn login_in_use_works_for_a_provider_without_login_or_usage_and_clears_on_account_change() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let unseen = "unseen-local-llm";
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let sid = session.id.as_str();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                params![sid, unseen],
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(db.session_login_in_use(sid, unseen).unwrap(), None);

        db.set_session_login_in_use(sid, unseen, None).unwrap();
        assert_eq!(db.session_login_in_use(sid, unseen).unwrap(), Some(None));
        assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), None);
        db.release_unproven_session_login(sid, unseen).unwrap();
        assert_eq!(db.session_login_in_use(sid, unseen).unwrap(), None);

        db.set_session_login_in_use(sid, unseen, Some("acc-one"))
            .unwrap();
        db.confirm_session_login(sid, unseen).unwrap();
        db.set_session_login_in_use(sid, unseen, Some("acc-one"))
            .unwrap();
        db.release_unproven_session_login(sid, unseen).unwrap();
        assert_eq!(
            db.session_login_in_use(sid, unseen).unwrap(),
            Some(Some("acc-one".to_string()))
        );
        db.update_session(sid, &json!({ "title": "only title" }))
            .unwrap();
        assert!(db.session_login_in_use(sid, unseen).unwrap().is_some());
        db.update_session(sid, &json!({ "accountId": "acc-two" }))
            .unwrap();
        assert_eq!(db.session_login_in_use(sid, unseen).unwrap(), None);
    }

    #[test]
    fn older_records_do_not_bring_back_a_login_after_an_account_change_or_a_failed_login() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        for account_change in [true, false] {
            let (session, _) = db
                .create_session(
                    &json!({ "provider": "claude", "accountId": "acc-old", "cwd": "/tmp/ws" }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("create session");
            let sid = session.id.as_str();
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, role, \
                     source, ts, updated_at, account_id) \
                     VALUES (?1, 'one', ?1, 'claude', 'm', 'agent', 'session', ?2, ?2, 'acc-old')",
                    params![sid, "2026-01-01T00:00:00Z"],
                )?;
                Ok(())
            })
            .unwrap();
            assert_eq!(
                db.session_login_in_use(sid, "claude").unwrap(),
                Some(Some("acc-old".to_string()))
            );
            if account_change {
                db.update_session(sid, &json!({ "accountId": null }))
                    .unwrap();
            } else {
                db.set_session_login_in_use(sid, "claude", None).unwrap();
                db.release_unproven_session_login(sid, "claude").unwrap();
            }
            assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), None);
            db.set_session_login_in_use(sid, "claude", None).unwrap();
            assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), Some(None));
            db.update_session(sid, &json!({ "provider": "codex" }))
                .unwrap();
            db.set_session_login_in_use(sid, "codex", Some("acc-codex"))
                .unwrap();
            db.update_session(sid, &json!({ "provider": "claude" }))
                .unwrap();
            assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), Some(None));
        }
    }

    #[test]
    fn a_picked_default_login_stays_after_a_failed_login_once_the_chat_has_an_answer() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        for (turn_status, kept) in [("completed", true), ("failed", false)] {
            let (session, _) = db
                .create_session(
                    &json!({ "provider": "codex", "cwd": "/tmp/ws" }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("create session");
            let sid = session.id.as_str();
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO turns (id, thread_id, session_id, status, started_at) \
                     VALUES ('one', ?1, ?1, ?2, '2026-01-01T00:00:00Z')",
                    params![sid, turn_status],
                )?;
                Ok(())
            })
            .unwrap();
            db.set_session_login_in_use(sid, "codex", Some("acc-used"))
                .unwrap();
            db.confirm_session_login(sid, "codex").unwrap();
            db.use_picked_host_login(sid, "codex").unwrap();
            assert_eq!(db.session_login_in_use(sid, "codex").unwrap(), Some(None));
            db.set_session_login_in_use(sid, "codex", None).unwrap();
            db.release_unproven_session_login(sid, "codex").unwrap();
            assert_eq!(
                db.session_login_in_use(sid, "codex").unwrap(),
                kept.then_some(None),
                "{turn_status}"
            );
        }
    }

    #[test]
    fn each_provider_keeps_its_own_login_when_messages_change_the_provider() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let sid = session.id.as_str();
        let choose = |provider: &str| {
            let selection = super::ChatTurnModel {
                provider: provider.to_string(),
                model: "default".to_string(),
                account_id: None,
                effort: None,
                clear_effort: false,
                subscription_only: false,
                preserve_account_if_same_provider: true,
            };
            db.with_conn(|conn| selection.apply(conn, sid, false))
                .unwrap();
        };
        db.set_session_resume_token_if_identity_matches(sid, "claude-token", "claude", None)
            .unwrap();
        db.set_session_resume_account_id(sid, "claude-token", None)
            .unwrap();
        assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), Some(None));
        db.set_session_login_in_use(sid, "claude", None).unwrap();

        choose("codex");
        assert_eq!(db.session_login_in_use(sid, "codex").unwrap(), None);
        db.set_session_login_in_use(sid, "codex", Some("acc-codex"))
            .unwrap();
        choose("claude");
        assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), Some(None));
        assert_eq!(
            db.session_login_in_use(sid, "codex").unwrap(),
            Some(Some("acc-codex".to_string()))
        );
    }

    #[test]
    fn only_a_login_that_answered_is_kept_after_a_failed_login() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        for (older_turn, released) in [("completed", false), ("failed", true)] {
            let (session, _) = db
                .create_session(
                    &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("create session");
            let sid = session.id.as_str();
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO turns (id, thread_id, session_id, status, started_at) \
                     VALUES ('one', ?1, ?1, ?2, '2026-01-01T00:00:00Z')",
                    params![sid, older_turn],
                )?;
                conn.execute(
                    "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, \
                     role, source, ts, updated_at, account_id) \
                     VALUES (?1, 'one', ?1, 'claude', 'm', 'agent', 'session', ?2, ?2, \
                     'default:claude')",
                    params![sid, "2026-01-01T00:00:00Z"],
                )?;
                Ok(())
            })
            .unwrap();
            db.set_session_login_in_use(sid, "claude", None).unwrap();
            db.release_unproven_session_login(sid, "claude").unwrap();
            assert_eq!(
                db.session_login_in_use(sid, "claude").unwrap(),
                (!released).then_some(None),
                "{older_turn}"
            );

            for (provider, account) in [("codex", None), ("claude", Some("acc-next"))] {
                db.set_session_login_in_use(sid, provider, account).unwrap();
                db.release_unproven_session_login(sid, provider).unwrap();
                assert_eq!(db.session_login_in_use(sid, provider).unwrap(), None);
                db.set_session_login_in_use(sid, provider, account).unwrap();
                db.confirm_session_login(sid, provider).unwrap();
                db.release_unproven_session_login(sid, provider).unwrap();
                assert_eq!(
                    db.session_login_in_use(sid, provider).unwrap(),
                    Some(account.map(ToString::to_string))
                );
            }
        }
    }

    #[test]
    fn an_answer_from_another_provider_does_not_keep_an_unanswered_login() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let sid = session.id.as_str();
        db.with_conn(|conn| {
            for (turn, provider, status) in
                [("one", "codex", "completed"), ("two", "claude", "failed")]
            {
                conn.execute(
                    "INSERT INTO turns (id, thread_id, session_id, status, started_at) \
                     VALUES (?1, ?2, ?2, ?3, '2026-01-01T00:00:00Z')",
                    params![turn, sid, status],
                )?;
                conn.execute(
                    "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, \
                     role, source, ts, updated_at, account_id) \
                     VALUES (?1, ?2, ?1, ?3, 'm', 'agent', 'session', ?4, ?4, ?5)",
                    params![
                        sid,
                        turn,
                        provider,
                        "2026-01-01T00:00:00Z",
                        format!("default:{provider}")
                    ],
                )?;
            }
            Ok(())
        })
        .unwrap();
        db.set_session_login_in_use(sid, "claude", None).unwrap();
        db.release_unproven_session_login(sid, "claude").unwrap();
        assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), None);
    }

    #[test]
    fn login_in_use_is_read_from_older_records_when_the_chat_has_no_flag() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let sid = session.id.as_str();
        db.with_conn(|conn| {
            for (turn, account, at) in [
                ("one", Some("acc-old"), "2026-01-01T00:00:00Z"),
                ("two", None, "2026-01-02T00:00:00Z"),
            ] {
                conn.execute(
                    "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, role, \
                     source, ts, updated_at, account_id) \
                     VALUES (?1, ?2, ?1, 'claude', 'm', 'agent', 'session', ?3, ?3, ?4)",
                    params![sid, turn, at, account],
                )?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), Some(None));
        assert_eq!(db.session_login_in_use(sid, "codex").unwrap(), None);
        db.set_session_resume_account_id(sid, "token", Some("acc-old"))
            .unwrap();
        assert_eq!(db.session_login_in_use(sid, "claude").unwrap(), Some(None));
        db.set_session_resume_token_if_identity_matches(sid, "token", "claude", None)
            .unwrap();
        assert_eq!(
            db.session_login_in_use(sid, "claude").unwrap(),
            Some(Some("acc-old".to_string()))
        );
        assert_eq!(db.session_login_in_use(sid, "codex").unwrap(), None);
    }

    #[test]
    fn account_reseed_flag_tracks_account_changes_and_clears_explicitly() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "accountId": "acc-c1",
                    "cwd": "/tmp/ws"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        assert!(!db.has_session_account_reseed(&session.id).unwrap());

        db.update_session(&session.id, &json!({ "title": "only title" }))
            .unwrap();
        assert!(!db.has_session_account_reseed(&session.id).unwrap());

        db.update_session(&session.id, &json!({ "accountId": "acc-c2" }))
            .unwrap();
        assert!(db.has_session_account_reseed(&session.id).unwrap());

        db.clear_session_account_reseed(&session.id).unwrap();
        assert!(!db.has_session_account_reseed(&session.id).unwrap());

        let _turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "hello" }),
                TurnOrigin::Host,
            )
            .unwrap();
        let preserve_same = super::ChatTurnModel {
            provider: "claude".to_string(),
            model: "sonnet".to_string(),
            account_id: None,
            effort: None,
            clear_effort: false,
            subscription_only: true,
            preserve_account_if_same_provider: true,
        };
        db.with_conn(|conn| {
            preserve_same.apply(conn, &session.id, false)?;
            Ok(())
        })
        .unwrap();
        assert!(!db.has_session_account_reseed(&session.id).unwrap());

        let explicit_change = super::ChatTurnModel {
            account_id: Some("acc-c3".to_string()),
            preserve_account_if_same_provider: false,
            ..preserve_same
        };
        db.with_conn(|conn| {
            explicit_change.apply(conn, &session.id, false)?;
            Ok(())
        })
        .unwrap();
        assert!(db.has_session_account_reseed(&session.id).unwrap());
    }

    #[test]
    fn complete_session_turn_clears_reseed_only_when_identity_matches_and_not_skipped() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "accountId": "acc-c1",
                    "cwd": "/tmp/ws"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.update_session(&session.id, &json!({ "accountId": "acc-c2" }))
            .unwrap();
        assert!(db.has_session_account_reseed(&session.id).unwrap());

        let turn1 = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "t1" }),
                TurnOrigin::Host,
            )
            .unwrap();
        let tid = turn1["threadId"].as_str().unwrap().to_string();
        let t1_id = turn1["turnId"].as_str().unwrap().to_string();
        db.append_session_turn_message(&session.id, "interrupt", &json!({}), TurnOrigin::Host)
            .unwrap();
        let skipped = db
            .complete_session_turn_with_params(super::CompleteSessionTurnParams {
                session_id: &session.id,
                thread_id: &tid,
                turn_id: &t1_id,
                assistant_text: "late",
                resume_token: Some("tok-c2"),
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: Some("claude"),
                expected_account_id: Some(Some("acc-c2")),
            })
            .unwrap();
        assert_eq!(skipped["ok"], false);
        assert_eq!(skipped["skipped"], true);
        assert!(db.has_session_account_reseed(&session.id).unwrap());

        let turn2 = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "t2" }),
                TurnOrigin::Host,
            )
            .unwrap();
        let t2_id = turn2["turnId"].as_str().unwrap().to_string();
        db.update_session(&session.id, &json!({ "accountId": "acc-c3" }))
            .unwrap();
        let mismatched = db
            .complete_session_turn_with_params(super::CompleteSessionTurnParams {
                session_id: &session.id,
                thread_id: &tid,
                turn_id: &t2_id,
                assistant_text: "stale",
                resume_token: Some("tok-c2"),
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: Some("claude"),
                expected_account_id: Some(Some("acc-c2")),
            })
            .unwrap();
        assert_eq!(mismatched["ok"], true);
        assert_eq!(mismatched["identityMatches"], false);
        assert!(db.has_session_account_reseed(&session.id).unwrap());
        assert_eq!(db.get_session(&session.id).unwrap().resume_token, None);

        let turn3 = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "t3" }),
                TurnOrigin::Host,
            )
            .unwrap();
        let t3_id = turn3["turnId"].as_str().unwrap().to_string();
        let matched = db
            .complete_session_turn_with_params(super::CompleteSessionTurnParams {
                session_id: &session.id,
                thread_id: &tid,
                turn_id: &t3_id,
                assistant_text: "ok",
                resume_token: Some("tok-c3"),
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: Some("claude"),
                expected_account_id: Some(Some("acc-c3")),
            })
            .unwrap();
        assert_eq!(matched["ok"], true);
        assert_eq!(matched["identityMatches"], true);
        assert!(!db.has_session_account_reseed(&session.id).unwrap());
        assert_eq!(
            db.get_session(&session.id).unwrap().resume_token.as_deref(),
            Some("tok-c3")
        );
    }

    #[test]
    fn worktree_preserves_explicit_subdir_and_falls_back_on_outside_or_escape() {
        let base = std::env::temp_dir().join(format!("af-db-f5a-{}", super::new_uuid()));
        let wt = base.join("wt");
        let wt_sub = wt.join("packages/sub");
        let outside = base.join("outside");
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&wt_sub).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&proj_dir).unwrap();
        let wt_file = wt.join("README.md");
        std::fs::write(&wt_file, "hi").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, wt.join("link-out")).unwrap();

        let wt_s = wt.to_string_lossy().to_string();
        let wt_sub_s = wt_sub.to_string_lossy().to_string();
        let outside_s = outside.to_string_lossy().to_string();
        let proj_s = proj_dir.to_string_lossy().to_string();

        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &wt_sub_s, Some(&proj_s)),
            wt_sub_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &outside_s, Some(&proj_s)),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(
                Some(&wt_s),
                &format!("{wt_s}/packages/../../outside"),
                Some(&proj_s)
            ),
            wt_s
        );
        #[cfg(unix)]
        assert_eq!(
            super::resolve_session_cwd_from_project(
                Some(&wt_s),
                &format!("{wt_s}/link-out"),
                Some(&proj_s)
            ),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(
                Some(&wt_s),
                &format!("{wt_s}/missing-dir"),
                Some(&proj_s)
            ),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(
                Some(&wt_s),
                &wt_file.to_string_lossy(),
                Some(&proj_s)
            ),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), "packages/sub", Some(&proj_s)),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), ".", Some(&proj_s)),
            wt_s
        );

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({ "name": "f5a-proj", "path": proj_s }))
            .unwrap();
        let (sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "role": "worker",
                    "cwd": wt_sub_s,
                    "worktreePath": wt_s
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(sess.cwd, wt_sub_s);
        assert_eq!(sess.worktree_path.as_deref(), Some(wt_s.as_str()));

        let (forked_live, _) = db
            .fork_session(
                &sess.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked_live.cwd, wt_sub_s);
        assert_eq!(forked_live.worktree_path.as_deref(), Some(wt_s.as_str()));

        db.mark_session_worktree_removed(&sess.id).unwrap();
        let (forked_removed, _) = db
            .fork_session(
                &sess.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked_removed.cwd, proj_s);
        assert_eq!(forked_removed.worktree_path, None);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn worktree_rejects_external_symlink_rebases_alias_and_matches_canonical_prefix() {
        let base = std::env::temp_dir().join(format!("af-db-f5a-sym-{}", super::new_uuid()));
        let wt = base.join("wt");
        let wt_sub = wt.join("packages/sub");
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&wt_sub).unwrap();
        std::fs::create_dir_all(&proj_dir).unwrap();

        let ext_link = base.join("ext-link");
        std::os::unix::fs::symlink(&wt_sub, &ext_link).unwrap();
        let ext_parent = base.join("ext-parent");
        std::os::unix::fs::symlink(wt.join("packages"), &ext_parent).unwrap();
        let inner_link = wt.join("inner-link");
        std::os::unix::fs::symlink(&wt_sub, &inner_link).unwrap();
        let alias_wt = base.join("alias_wt");
        std::os::unix::fs::symlink(&wt, &alias_wt).unwrap();

        let wt_s = wt.to_string_lossy().to_string();
        let wt_sub_s = wt_sub.to_string_lossy().to_string();
        let proj_s = proj_dir.to_string_lossy().to_string();
        let ext_link_s = ext_link.to_string_lossy().to_string();
        let ext_parent_sub_s = ext_parent.join("sub").to_string_lossy().to_string();
        let inner_link_s = inner_link.to_string_lossy().to_string();
        let alias_wt_s = alias_wt.to_string_lossy().to_string();
        let alias_sub_s = alias_wt.join("packages/sub").to_string_lossy().to_string();
        let canon_wt_sub_s = std::fs::canonicalize(&wt_sub)
            .unwrap()
            .to_string_lossy()
            .to_string();

        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &ext_link_s, Some(&proj_s)),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &ext_parent_sub_s, Some(&proj_s)),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &inner_link_s, Some(&proj_s)),
            wt_s
        );

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({ "name": "f5a-sym-proj", "path": proj_s }))
            .unwrap();
        let (ext_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "role": "worker",
                    "cwd": ext_link_s,
                    "worktreePath": wt_s
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(ext_sess.cwd, wt_s);

        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &alias_sub_s, Some(&proj_s)),
            wt_sub_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &canon_wt_sub_s, Some(&proj_s)),
            wt_sub_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &alias_wt_s, Some(&proj_s)),
            wt_s
        );

        assert!(super::worktree_path_covers_cwd(&wt_s, &alias_sub_s));
        assert!(super::worktree_path_covers_cwd(&wt_s, &canon_wt_sub_s));

        let (legacy_alias_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "role": "worker",
                    "cwd": wt_sub_s,
                    "worktreePath": wt_s
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET cwd = ?1 WHERE id = ?2",
                rusqlite::params![alias_sub_s, legacy_alias_sess.id],
            )?;
            Ok(())
        })
        .unwrap();
        db.mark_session_worktree_removed(&legacy_alias_sess.id)
            .unwrap();
        let (forked_legacy, _) = db
            .fork_session(
                &legacy_alias_sess.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked_legacy.cwd, proj_s);
        assert_eq!(forked_legacy.worktree_path, None);

        let (rebased_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "role": "worker",
                    "cwd": alias_sub_s,
                    "worktreePath": wt_s
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(rebased_sess.cwd, wt_sub_s);
        assert!(super::worktree_path_covers_cwd(&wt_s, &rebased_sess.cwd));

        std::fs::remove_dir_all(&wt).unwrap();
        assert!(super::worktree_path_covers_cwd(&wt_s, &rebased_sess.cwd));
        db.mark_session_worktree_removed(&rebased_sess.id).unwrap();
        let (forked_rebased, _) = db
            .fork_session(
                &rebased_sess.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked_rebased.cwd, proj_s);
        assert_eq!(forked_rebased.worktree_path, None);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn create_session_persists_and_round_trips_everyday_session_mode_and_lens() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        for mode in super::SessionModeKind::ALL {
            if !mode.is_everyday() {
                let (code_sess, _) = db
                    .create_session(
                        &json!({
                            "provider": "claude",
                            "role": "agent",
                            "sessionMode": mode.as_wire_str(),
                        }),
                        crate::write_usage::UsageInitiatorKind::Unknown,
                    )
                    .unwrap();
                assert_eq!(code_sess.session_mode, Some(json!("code")));
                assert_eq!(code_sess.lens, None);
                continue;
            }
            for lens in super::EverydayLens::ALL {
                let (created, _) = db
                    .create_session(
                        &json!({
                            "projectId": null,
                            "role": "agent",
                            "provider": "claude",
                            "sessionMode": mode.as_wire_str(),
                            "lens": lens.as_wire_str(),
                            "input": { "text": "Compare options" }
                        }),
                        crate::write_usage::UsageInitiatorKind::Unknown,
                    )
                    .unwrap();
                assert_eq!(created.session_mode, Some(json!(mode.as_wire_str())));
                assert_eq!(created.lens, Some(json!(lens.as_wire_str())));

                let fetched = db.get_session(&created.id).unwrap();
                assert_eq!(fetched.session_mode, Some(json!(mode.as_wire_str())));
                assert_eq!(fetched.lens, Some(json!(lens.as_wire_str())));

                let snap = db.session_snapshot(&created.id, None).unwrap();
                assert_eq!(snap.session.session_mode, Some(json!(mode.as_wire_str())));
                assert_eq!(snap.session.lens, Some(json!(lens.as_wire_str())));
            }
        }

        let listed = db.list_sessions(None, None, None, false).unwrap();
        assert!(listed.iter().any(|s| {
            s.session_mode == Some(json!("ideation")) && s.lens == Some(json!("decision_2x2"))
        }));
        let snap_sessions = db.snapshot_sessions().unwrap();
        assert!(snap_sessions.iter().any(|s| {
            s.session_mode == Some(json!("doc")) && s.lens == Some(json!("writing_planning"))
        }));
    }

    #[test]
    fn create_session_rejects_invalid_session_mode_lens_and_project_bindings_fail_closed() {
        let base = std::env::temp_dir().join(format!("af-db-think-val-{}", super::new_uuid()));
        std::fs::create_dir_all(&base).unwrap();
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({ "name": "p1", "path": base.to_string_lossy() }))
            .unwrap();

        for (payload, expected_code) in [
            (
                json!({ "provider": "claude", "sessionMode": "bogus" }),
                "invalid_session_mode",
            ),
            (
                json!({ "provider": "claude", "sessionMode": "   " }),
                "invalid_session_mode",
            ),
            (
                json!({ "provider": "claude", "sessionMode": 42 }),
                "invalid_session_mode",
            ),
            (
                json!({ "provider": "claude", "sessionMode": "code", "lens": "decision_2x2" }),
                "invalid_session_mode",
            ),
            (
                json!({ "provider": "claude", "lens": "decision_2x2" }),
                "invalid_session_mode",
            ),
            (
                json!({ "provider": "claude", "sessionMode": "ideation", "lens": "bogus_lens" }),
                "invalid_lens",
            ),
            (
                json!({ "provider": "claude", "sessionMode": "ideation", "lens": 99 }),
                "invalid_lens",
            ),
            (
                json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "provider": "claude",
                    "sessionMode": "ideation",
                    "lens": "free_brainstorm"
                }),
                "invalid_session_mode",
            ),
            (
                json!({
                    "projectId": null,
                    "role": "pm",
                    "provider": "claude",
                    "sessionMode": "ideation",
                    "lens": "free_brainstorm"
                }),
                "invalid_session_mode",
            ),
            (
                json!({
                    "projectId": null,
                    "role": "agent",
                    "provider": "claude",
                    "sessionMode": "doc",
                    "worktreePath": base.to_string_lossy()
                }),
                "invalid_session_mode",
            ),
            (
                json!({
                    "projectId": null,
                    "role": "agent",
                    "provider": "claude",
                    "sessionMode": "general",
                    "workspace": { "mode": "worktree" }
                }),
                "invalid_session_mode",
            ),
            (
                json!({
                    "projectId": null,
                    "role": "agent",
                    "provider": "claude",
                    "sessionMode": "general",
                    "untilChecksPass": true
                }),
                "invalid_session_mode",
            ),
        ] {
            let err = db
                .create_session(&payload, crate::write_usage::UsageInitiatorKind::Unknown)
                .expect_err("invalid everyday payload must fail closed");
            match err {
                crate::DbError::InvalidInput { code, .. } => assert_eq!(code, expected_code),
                other => panic!("expected InvalidInput({expected_code}), got {other:?}"),
            }
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn create_session_null_top_level_session_mode_or_lens_strips_poisoned_start_meta_and_nested_meta()
     {
        let base = std::env::temp_dir().join(format!("af-db-think-mask-{}", super::new_uuid()));
        std::fs::create_dir_all(&base).unwrap();
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({ "name": "p1", "path": base.to_string_lossy() }))
            .unwrap();

        let (pm_masked, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "pm",
                    "provider": "claude",
                    "sessionMode": null,
                    "lens": null,
                    "startMeta": {
                        "sessionMode": "ideation",
                        "session_mode": "doc",
                        "lens": "decision_2x2",
                        "meta": {
                            "sessionMode": "general",
                            "session_mode": "ideation",
                            "lens": "free_brainstorm"
                        }
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(pm_masked.session_mode, None);
        assert_eq!(pm_masked.lens, None);
        let pm_fetched = db.get_session(&pm_masked.id).unwrap();
        assert_eq!(pm_fetched.session_mode, None);
        assert_eq!(pm_fetched.lens, None);

        let (agent_masked, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "sessionMode": null,
                    "lens": null,
                    "startMeta": {
                        "sessionMode": "bogus",
                        "session_mode": "bogus2",
                        "lens": 99
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(agent_masked.session_mode, None);
        assert_eq!(agent_masked.lens, None);

        let (code_nested_masked, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "sessionMode": "code",
                    "lens": null,
                    "startMeta": {
                        "meta": {
                            "sessionMode": "ideation",
                            "lens": "decision_2x2"
                        }
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(code_nested_masked.session_mode, Some(json!("code")));
        assert_eq!(code_nested_masked.lens, None);
        let code_fetched = db.get_session(&code_nested_masked.id).unwrap();
        assert_eq!(code_fetched.session_mode, Some(json!("code")));
        assert_eq!(code_fetched.lens, None);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn fork_session_preserves_everyday_mode_and_lens_and_read_normalizes_or_preserves_malformed() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let (src, _) = db
            .create_session(
                &json!({
                    "projectId": null,
                    "role": "agent",
                    "provider": "claude",
                    "sessionMode": "ideation",
                    "lens": "decision_2x2"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (forked, _) = db
            .fork_session(
                &src.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked.session_mode, Some(json!("ideation")));
        assert_eq!(forked.lens, Some(json!("decision_2x2")));

        let (forked_override, _) = db
            .fork_session(
                &src.id,
                &json!({
                    "startMeta": { "session_mode": "doc" }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked_override.session_mode, Some(json!("doc")));
        assert_eq!(forked_override.lens, Some(json!("decision_2x2")));

        let (probe, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        for (raw_meta, expected_mode, expected_lens) in [
            (
                r#"{"session_mode":"  IdEaTiOn  ","lens":"  DeViLs_AdVoCaTe  "}"#,
                Some(json!("ideation")),
                Some(json!("devils_advocate")),
            ),
            (
                r#"{"sessionMode":null,"lens":null,"meta":{"session_mode":" Doc ","lens":" Writing_Planning "}}"#,
                Some(json!("doc")),
                Some(json!("writing_planning")),
            ),
            (
                r#"{"sessionMode":"bogus","lens":99}"#,
                Some(json!("bogus")),
                Some(json!(99)),
            ),
        ] {
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET start_meta = ?1 WHERE id = ?2",
                    rusqlite::params![raw_meta, probe.id],
                )?;
                Ok(())
            })
            .unwrap();
            let loaded = db.get_session(&probe.id).unwrap();
            assert_eq!(loaded.session_mode, expected_mode);
            assert_eq!(loaded.lens, expected_lens);
        }
    }

    #[test]
    fn retryable_failure_code_is_false_only_when_resending_cannot_succeed() {
        for code in [
            "auth_required",
            "usage_limit_reached",
            "aborted",
            "endpoint_host_not_allowed",
            "unsupported_model",
            "unsupported_provider",
            "provider_disabled",
            "model_not_allowed",
            "protected_path",
            "account_unavailable",
            "credential_forwarding_forbidden",
            "completion_spoofing_forbidden",
            "permission_escalation_denied",
            "provider_contract_unsupported",
            " auth_required ",
        ] {
            assert!(!super::is_retryable_failure_code(code), "{code}");
        }
        for code in [
            "cli_error",
            "cli_failed",
            "overloaded",
            "transient_error",
            "service_unavailable",
            "network_error",
            "turn_timeout",
            "session_not_found",
        ] {
            assert!(super::is_retryable_failure_code(code), "{code}");
        }
    }

    #[test]
    fn legacy_unknown_role_is_isolated_on_read_and_rejected_before_write_without_mutation() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let seq0 = db.head_seq().unwrap();
        for invalid in [
            json!("unknown"),
            json!(" worker2 "),
            json!("coder"),
            json!("explorer"),
            json!("researcher"),
            json!("readonly"),
            json!("read-only"),
            json!(42),
            json!({}),
        ] {
            let err = db
                .create_session(
                    &json!({ "role": invalid }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    crate::DbError::InvalidInput {
                        code: "invalid_session_role",
                        ..
                    }
                ),
                "unexpected err for {invalid}: {err:?}"
            );
        }
        assert_eq!(db.head_seq().unwrap(), seq0);

        let (agent, _) = db
            .create_session(
                &json!({ "role": "agent", "title": "Web Session" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (worker, worker_seq) = db
            .create_session(
                &json!({ "role": " worker ", "title": "Auto Worker" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(worker.role, "worker");
        let worker_events = db.list_events_after(worker_seq - 1, 1).unwrap();
        assert_eq!(worker_events[0].payload["session"]["role"], "worker");

        let (legacy, _) = db
            .create_session(
                &json!({ "role": "worker", "title": "Keep Title" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (legacy_alias, _) = db
            .create_session(
                &json!({ "role": "worker", "title": "Keep Alias Title" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET role = 'legacy-custom', title = 'Keep Title', status = 'interrupted' WHERE id = ?1",
                [&legacy.id],
            )?;
            conn.execute(
                "UPDATE sessions SET role = 'explorer', title = 'Keep Alias Title', status = 'interrupted' WHERE id = ?1",
                [&legacy_alias.id],
            )?;
            Ok(())
        })
        .unwrap();
        let head_before = db.head_seq().unwrap();

        for target_id in [&legacy.id, &legacy_alias.id] {
            let rename_err = db
                .update_session(target_id, &json!({ "title": "Mutated Title" }))
                .unwrap_err();
            assert!(matches!(
                rename_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let archive_err = db.set_session_archived(target_id, true).unwrap_err();
            assert!(matches!(
                archive_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let fork_err = db
                .fork_session(
                    target_id,
                    &json!({}),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap_err();
            assert!(matches!(
                fork_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let side_chat_err = db
                .create_side_chat_session(
                    target_id,
                    &json!({}),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap_err();
            assert!(matches!(
                side_chat_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let recovery_err = db.resume_session_recovery(target_id).unwrap_err();
            assert!(matches!(
                recovery_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let queue_err = db
                .enqueue_session_message(target_id, &json!({ "text": "hello" }), None, None)
                .unwrap_err();
            assert!(matches!(
                queue_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
        }
        let patch_unknown_role_err = db
            .update_session(
                &agent.id,
                &json!({ "role": "unknown", "title": "No Write" }),
            )
            .unwrap_err();
        assert!(matches!(
            patch_unknown_role_err,
            crate::DbError::InvalidInput {
                code: "invalid_session_role",
                ..
            }
        ));

        assert_eq!(db.head_seq().unwrap(), head_before);
        let stored_legacy = db.get_session(&legacy.id).unwrap();
        assert_eq!(stored_legacy.role, "legacy-custom");
        assert_eq!(stored_legacy.title.as_deref(), Some("Keep Title"));
        assert_eq!(stored_legacy.archived_at, None);
        assert!(serde_json::to_value(&stored_legacy).is_err());
        let stored_alias = db.get_session(&legacy_alias.id).unwrap();
        assert_eq!(stored_alias.role, "explorer");
        assert_eq!(stored_alias.title.as_deref(), Some("Keep Alias Title"));
        assert!(serde_json::to_value(&stored_alias).is_err());
        assert_eq!(
            db.get_session(&agent.id).unwrap().title.as_deref(),
            Some("Web Session")
        );

        let snap_sessions = db.snapshot_sessions().unwrap();
        assert!(
            snap_sessions
                .iter()
                .all(|s| s.id != legacy.id && s.id != legacy_alias.id)
        );
        assert!(snap_sessions.iter().any(|s| s.id == agent.id));
        assert!(snap_sessions.iter().any(|s| s.id == worker.id));
        let snap_json = json!(snap_sessions);
        assert!(snap_json.as_array().unwrap().iter().all(|s| matches!(
            s["role"].as_str(),
            Some("agent" | "worker" | "pm" | "orchestrator")
        )));
        for target_id in [&legacy.id, &legacy_alias.id] {
            assert!(matches!(
                db.session_snapshot(target_id, None),
                Err(crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                })
            ));
        }
        let resumable = db.list_resumable_sessions(None).unwrap();
        assert!(
            resumable
                .iter()
                .all(|s| s.id != legacy.id && s.id != legacy_alias.id)
        );
    }

    #[test]
    fn fork_session_writes_canonical_started_by_and_forked_from_and_read_normalizes_legacy_rows() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({ "name": "ForkContract", "path": "/tmp/fork-contract" }))
            .unwrap();
        let (source, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "provider": "claude",
                    "title": "Source session",
                    "cwd": "/tmp/fork-contract"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (forked, _) = db
            .fork_session(
                &source.id,
                &json!({ "turnId": "turn-42" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked.started_by, json!({ "kind": "user" }));
        assert_eq!(
            forked.forked_from,
            Some(json!({
                "sessionId": source.id,
                "checkpoint": null,
                "kind": "fork",
                "turnId": "turn-42"
            }))
        );

        let (legacy_input_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "provider": "codex",
                    "startedBy": "human",
                    "forkedFrom": source.id,
                    "cwd": "/tmp/fork-contract"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(legacy_input_sess.started_by, json!({ "kind": "user" }));
        assert_eq!(
            legacy_input_sess.forked_from,
            Some(json!({
                "sessionId": source.id,
                "checkpoint": null,
                "kind": "fork"
            }))
        );

        for (raw_started_by, raw_forked_from, expected_started_by, expected_forked_from) in [
            (
                r#""human""#,
                Some(source.id.as_str()),
                json!({ "kind": "user" }),
                Some(json!({
                    "sessionId": source.id,
                    "checkpoint": null,
                    "kind": "fork"
                })),
            ),
            (
                "human",
                Some(r#"{"sessionId":"legacy-src","kind":"handoff"}"#),
                json!({ "kind": "user" }),
                Some(json!({
                    "sessionId": "legacy-src",
                    "checkpoint": null,
                    "kind": "handoff"
                })),
            ),
            (
                r#"{"kind":"human"}"#,
                Some(
                    r#"{"sessionId":"legacy-src","checkpoint":2,"kind":"review","reviewedSha":"abc123"}"#,
                ),
                json!({ "kind": "user" }),
                Some(json!({
                    "sessionId": "legacy-src",
                    "checkpoint": 2,
                    "kind": "review",
                    "reviewedSha": "abc123"
                })),
            ),
            (r#""schedule""#, None, json!({ "kind": "automation" }), None),
        ] {
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET started_by = ?1, forked_from = ?2 WHERE id = ?3",
                    rusqlite::params![raw_started_by, raw_forked_from, legacy_input_sess.id],
                )?;
                Ok(())
            })
            .unwrap();
            let loaded = db.get_session(&legacy_input_sess.id).unwrap();
            assert_eq!(loaded.started_by, expected_started_by);
            assert_eq!(loaded.forked_from, expected_forked_from);
        }
    }

    #[test]
    fn create_session_derives_git_branch_and_detached_head_sha_while_ignoring_forged_client_branch()
    {
        let root =
            std::env::temp_dir().join(format!("af-db-branch-802-{}", crate::write::new_uuid()));
        let git_repo = root.join("git-repo");
        let non_git_dir = root.join("non-git");
        std::fs::create_dir_all(&git_repo).unwrap();
        std::fs::create_dir_all(&non_git_dir).unwrap();

        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(&git_repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "Tester")
                .env("GIT_AUTHOR_EMAIL", "tester@example.com")
                .env("GIT_COMMITTER_NAME", "Tester")
                .env("GIT_COMMITTER_EMAIL", "tester@example.com")
                .args(args)
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        run_git(&["init", "-b", "feat/c04-real"]);
        std::fs::write(git_repo.join("README.md"), "hello\n").unwrap();
        run_git(&["add", "README.md"]);
        run_git(&["commit", "-m", "initial"]);
        let head_sha = run_git(&["rev-parse", "HEAD"]);

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();

        let (git_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": git_repo.to_string_lossy(),
                    "branch": "forged/evil-branch",
                    "baseBranch": "forged/evil-base"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create git session");
        assert_eq!(git_sess.branch.as_deref(), Some("feat/c04-real"));
        assert_eq!(git_sess.base_branch, None);

        let (non_git_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": non_git_dir.to_string_lossy(),
                    "branch": "forged/non-git",
                    "baseBranch": "forged/base"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create non-git session");
        assert_eq!(non_git_sess.branch, None);
        assert_eq!(non_git_sess.base_branch, None);

        run_git(&["checkout", "--detach", "HEAD"]);
        let (detached_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": git_repo.to_string_lossy(),
                    "branch": "forged/detached"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create detached head session");
        assert_eq!(detached_sess.branch.as_deref(), Some(head_sha.as_str()));
        assert_eq!(detached_sess.base_branch, None);

        let (derived_sess, _) = db
            .create_derived_session(
                &json!({
                    "provider": "codex",
                    "role": "agent",
                    "cwd": non_git_dir.to_string_lossy()
                }),
                Some("af/review/c04-child"),
                Some("feat/c04-real"),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create derived session");
        assert_eq!(derived_sess.branch.as_deref(), Some("af/review/c04-child"));
        assert_eq!(derived_sess.base_branch.as_deref(), Some("feat/c04-real"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn archived_worker_and_agent_reject_turn_and_queue_writes_while_preserving_stop_patch_and_pm_code()
     {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        for role in ["worker", "agent"] {
            let (sess, _) = db
                .create_session(
                    &json!({
                        "provider": "claude",
                        "role": role,
                        "cwd": "/tmp"
                    }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("create session");
            db.set_session_archived(&sess.id, true).expect("archive");

            for action in ["messages", "steer", "compact"] {
                let err = db
                    .append_session_turn_message(
                        &sess.id,
                        action,
                        &json!({ "text": "blocked while archived" }),
                        TurnOrigin::Owner,
                    )
                    .expect_err("archived non-role session must reject non-stop writes");
                assert!(
                    matches!(
                        err,
                        crate::DbError::Conflict {
                            code: "session_archived",
                            ..
                        }
                    ),
                    "{role}/{action}: {err:?}"
                );
            }

            let queue_err = db
                .enqueue_session_message(&sess.id, &json!({ "text": "blocked queue" }), None, None)
                .expect_err("archived non-role session must reject queue enqueue");
            assert!(matches!(
                queue_err,
                crate::DbError::Conflict {
                    code: "session_archived",
                    ..
                }
            ));

            let int_ok = db
                .append_session_turn_message(&sess.id, "interrupt", &json!({}), TurnOrigin::Owner)
                .expect("interrupt must stay allowed for termination");
            assert_eq!(int_ok["ok"], json!(true));
            let stop_ok = db
                .append_session_turn_message(&sess.id, "stop", &json!({}), TurnOrigin::Owner)
                .expect("stop must stay allowed for termination");
            assert_eq!(stop_ok["ok"], json!(true));

            let (patched, _) = db
                .update_session(&sess.id, &json!({ "title": "Renamed while archived" }))
                .expect("metadata patch on archived worker/agent remains allowed");
            assert_eq!(patched.title.as_deref(), Some("Renamed while archived"));

            db.set_session_archived(&sess.id, false).expect("unarchive");
            let restored_ok = db
                .append_session_turn_message(
                    &sess.id,
                    "messages",
                    &json!({ "text": "allowed after restore" }),
                    TurnOrigin::Owner,
                )
                .expect("writes succeed after unarchive");
            assert_eq!(restored_ok["ok"], json!(true));
        }

        let (pm_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create pm");
        db.set_session_archived(&pm_sess.id, true)
            .expect("archive pm");
        let pm_err = db
            .append_session_turn_message(
                &pm_sess.id,
                "messages",
                &json!({ "text": "blocked pm" }),
                TurnOrigin::Owner,
            )
            .expect_err("archived pm must keep role_session_archived");
        assert!(matches!(
            pm_err,
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
    }

    #[test]
    fn bulk_dismiss_and_restore_leave_finished_notices_alone() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        db.with_conn(|conn| {
            for (id, status) in [("open", "open"), ("done", "resolved"), ("gone", "dismissed")] {
                conn.execute(
                    "INSERT INTO inbox_items (id, kind, status, title, created_at, updated_at) VALUES (?1, 'message', ?2, ?1, '2026-12-23T00:00:00Z', '2026-12-23T00:00:00Z')",
                    [id, status],
                )?;
            }
            Ok(())
        })
        .unwrap();
        let ids = ["open", "done", "gone"].map(str::to_string);
        let states = || ids.clone().map(|id| db.get_inbox_item(&id).unwrap().status);
        let changed_ids = |after: i64| {
            db.list_events_after(after, 100)
                .unwrap()
                .into_iter()
                .filter(|event| event.event_type == "inbox.updated")
                .map(|event| (event.seq, event.payload["id"].as_str().unwrap().to_string()))
                .collect::<Vec<_>>()
        };

        assert_eq!(db.dismiss_open_inbox_items(&ids, None).unwrap(), 1);
        assert_eq!(states(), ["dismissed", "resolved", "dismissed"]);
        let dismissed = changed_ids(0);
        assert_eq!(
            dismissed
                .iter()
                .map(|(_, id)| id.as_str())
                .collect::<Vec<_>>(),
            ["open"]
        );

        let after = dismissed.last().unwrap().0;
        assert_eq!(
            db.reopen_dismissed_inbox_items(&["open".into(), "done".into()], None)
                .unwrap(),
            1
        );
        assert_eq!(states(), ["open", "resolved", "dismissed"]);
        assert_eq!(
            changed_ids(after)
                .iter()
                .map(|(_, id)| id.as_str())
                .collect::<Vec<_>>(),
            ["open"]
        );
    }

    #[test]
    fn unarchive_refuses_role_sessions_and_archived_projects_without_writes() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (project, _) = db
            .create_project(&json!({"name": "ArchProj", "path": "/tmp/arch-proj"}))
            .unwrap();
        for role in ["pm", "orchestrator"] {
            let (sess, _) = db
                .create_session(
                    &json!({
                        "provider": "claude",
                        "role": role,
                        "projectId": if role == "pm" { json!(project.id) } else { Value::Null },
                        "cwd": "/tmp/arch-proj"
                    }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap();
            let (archived, _) = db.set_session_archived(&sess.id, true).unwrap();
            let before_seq = db.head_seq().unwrap();
            let err = db.set_session_archived(&sess.id, false).unwrap_err();
            assert!(matches!(
                err,
                crate::DbError::Conflict {
                    code: "role_session_archived",
                    ..
                }
            ));
            let after = db.get_session(&sess.id).unwrap();
            assert_eq!(after.archived_at, archived.archived_at);
            assert_eq!(after.status, "archived");
            assert_eq!(db.head_seq().unwrap(), before_seq);
        }

        let (agent, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "projectId": project.id,
                    "cwd": "/tmp/arch-proj"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (agent_archived, _) = db.set_session_archived(&agent.id, true).unwrap();
        db.archive_project(&project.id).unwrap();
        let before_seq = db.head_seq().unwrap();
        let err = db.set_session_archived(&agent.id, false).unwrap_err();
        assert!(matches!(
            err,
            crate::DbError::Conflict {
                code: "project_archived",
                ..
            }
        ));
        let after = db.get_session(&agent.id).unwrap();
        assert_eq!(after.archived_at, agent_archived.archived_at);
        assert_eq!(after.status, "archived");
        assert_eq!(db.head_seq().unwrap(), before_seq);
    }

    #[test]
    fn archived_role_session_allows_stop_and_queue_delete_only() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (pm, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.append_session_turn_message(
            &pm.id,
            "messages",
            &json!({"text": "running"}),
            TurnOrigin::Owner,
        )
        .unwrap();
        let queued = db
            .append_session_turn_message(
                &pm.id,
                "messages",
                &json!({"text": "waiting"}),
                TurnOrigin::Owner,
            )
            .unwrap();
        let queued_tid = queued["turnId"].as_str().unwrap().to_string();
        db.set_session_archived(&pm.id, true).unwrap();

        assert!(matches!(
            db.append_session_turn_message(
                &pm.id,
                "messages",
                &json!({"text": "send"}),
                TurnOrigin::Owner,
            )
            .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.append_session_turn_message(&pm.id, "compact", &json!({}), TurnOrigin::Owner,)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.update_session(&pm.id, &json!({"title": "renamed"}))
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.enqueue_session_message(&pm.id, &json!({"text": "q"}), None, None)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.change_queued_owner_turn(&pm.id, &queued_tid, Some("edited"))
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.put_queued_owner_turn_first(&pm.id, &queued_tid)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));

        let remaining = db
            .change_queued_owner_turn(&pm.id, &queued_tid, None)
            .unwrap();
        assert!(remaining.is_empty());
        assert_eq!(db.get_session(&pm.id).unwrap().status, "archived");
        assert_eq!(
            db.append_session_turn_message(&pm.id, "interrupt", &json!({}), TurnOrigin::Owner)
                .unwrap()["ok"],
            json!(true)
        );
        assert_eq!(
            db.append_session_turn_message(&pm.id, "stop", &json!({}), TurnOrigin::Owner)
                .unwrap()["ok"],
            json!(true)
        );

        let (agent, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.append_session_turn_message(
            &agent.id,
            "messages",
            &json!({"text": "running"}),
            TurnOrigin::Owner,
        )
        .unwrap();
        let agent_q = db
            .append_session_turn_message(
                &agent.id,
                "messages",
                &json!({"text": "waiting"}),
                TurnOrigin::Owner,
            )
            .unwrap();
        let agent_q_tid = agent_q["turnId"].as_str().unwrap().to_string();
        db.set_session_archived(&agent.id, true).unwrap();
        assert!(matches!(
            db.change_queued_owner_turn(&agent.id, &agent_q_tid, None)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "session_archived",
                ..
            }
        ));
    }
}
