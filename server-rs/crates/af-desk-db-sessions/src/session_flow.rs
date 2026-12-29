use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

use crate::SessionsDb;
use crate::session_read::get_session_on_conn;
use crate::session_todos::is_session_or_project_archived_on_conn;
use af_desk_db_core::models::SessionRecord;
use af_desk_db_core::{
    DbError, allowed_projects_param, append_event_on_conn, in_allowed_projects, now_iso,
};
pub use af_protocol::session_flow::{
    MAX_SESSION_FLOW_OWNER_NAME_LEN, MAX_SESSION_FLOW_PROVIDER_ID_LEN,
    MAX_SESSION_FLOW_STEP_ID_LEN, MAX_SESSION_FLOW_STEP_LABEL_LEN, MAX_SESSION_FLOW_STEPS,
    PatchSessionFlowRequest, SESSION_FLOW_EVENT_UPDATED, SessionFlowOwnerKind, SessionFlowResponse,
    SessionFlowStep, SessionFlowStepStatus,
};

fn has_control_char(text: &str) -> bool {
    text.chars().any(char::is_control)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    truncate_chars(&out, max_chars).trim().to_string()
}

fn sanitize_or_fallback(raw: &str, max_chars: usize, fallback: &str) -> String {
    let sanitized = sanitize_single_line(raw, max_chars);
    if sanitized.is_empty() {
        fallback.to_string()
    } else {
        sanitized
    }
}

fn is_valid_provider_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_SESSION_FLOW_PROVIDER_ID_LEN
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn normalize_provider_id_hint(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    is_valid_provider_id(&trimmed).then_some(trimmed)
}

fn unique_step_id(used: &mut HashSet<String>, base: &str) -> String {
    let candidate = sanitize_or_fallback(base, MAX_SESSION_FLOW_STEP_ID_LEN, "step");
    if used.insert(candidate.clone()) {
        return candidate;
    }
    let mut index = 2usize;
    loop {
        let suffix = format!("-{index}");
        let prefix_max = MAX_SESSION_FLOW_STEP_ID_LEN.saturating_sub(suffix.len());
        let prefix = truncate_chars(&candidate, prefix_max)
            .trim_end()
            .to_string();
        let next = format!("{prefix}{suffix}");
        if used.insert(next.clone()) {
            return next;
        }
        index += 1;
    }
}

fn map_work_item_status(raw: &str) -> SessionFlowStepStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "verified_done" => SessionFlowStepStatus::Done,
        "in_progress" => SessionFlowStepStatus::Active,
        "blocked" => SessionFlowStepStatus::Failed,
        _ => SessionFlowStepStatus::Pending,
    }
}

fn map_work_item_owner(
    assignee: Option<&str>,
    session_provider: &str,
) -> (SessionFlowOwnerKind, String, Option<String>) {
    if let Some(raw) = assignee.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = raw.to_ascii_lowercase();
        if matches!(lower.as_str(), "human" | "user" | "owner" | "me" | "나") {
            return (
                SessionFlowOwnerKind::Human,
                sanitize_or_fallback(raw, MAX_SESSION_FLOW_OWNER_NAME_LEN, "나"),
                None,
            );
        }
        if lower.starts_with("bot:") {
            let bot_name = raw[4..].trim();
            let label = if bot_name.is_empty() { raw } else { bot_name };
            return (
                SessionFlowOwnerKind::Bot,
                sanitize_or_fallback(label, MAX_SESSION_FLOW_OWNER_NAME_LEN, "bot"),
                None,
            );
        }
        return (
            SessionFlowOwnerKind::Provider,
            sanitize_or_fallback(raw, MAX_SESSION_FLOW_OWNER_NAME_LEN, "agent"),
            normalize_provider_id_hint(raw),
        );
    }
    let fallback = session_provider.trim();
    (
        SessionFlowOwnerKind::Provider,
        sanitize_or_fallback(fallback, MAX_SESSION_FLOW_OWNER_NAME_LEN, "agent"),
        normalize_provider_id_hint(fallback),
    )
}

fn map_child_session_status(status: &str, ended_at: Option<&str>) -> SessionFlowStepStatus {
    match status.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" | "succeeded" | "ended" => SessionFlowStepStatus::Done,
        "failed" | "error" | "interrupted" | "cancelled" | "canceled" => {
            SessionFlowStepStatus::Failed
        }
        "waiting" => SessionFlowStepStatus::WaitingHuman,
        "running" | "starting" | "queued" => SessionFlowStepStatus::Active,
        "stopped" => {
            if ended_at.is_some() {
                SessionFlowStepStatus::Done
            } else {
                SessionFlowStepStatus::Failed
            }
        }
        "idle" if ended_at.is_some() => SessionFlowStepStatus::Done,
        _ => SessionFlowStepStatus::Pending,
    }
}

pub fn validate_session_flow_steps(
    steps: &[SessionFlowStep],
) -> Result<Vec<SessionFlowStep>, DbError> {
    if steps.len() > MAX_SESSION_FLOW_STEPS {
        return Err(DbError::InvalidInput {
            code: "too_many_flow_steps",
            message: format!("Flow must contain at most {MAX_SESSION_FLOW_STEPS} steps"),
        });
    }
    let mut seen_ids = HashSet::with_capacity(steps.len());
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        let id = step.id.trim();
        if id.is_empty()
            || id.chars().count() > MAX_SESSION_FLOW_STEP_ID_LEN
            || has_control_char(id)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_flow_step_id",
                message: format!(
                    "Step id must be 1..={MAX_SESSION_FLOW_STEP_ID_LEN} printable characters"
                ),
            });
        }
        if !seen_ids.insert(id.to_string()) {
            return Err(DbError::InvalidInput {
                code: "duplicate_flow_step_id",
                message: format!("Duplicate flow step id '{id}'"),
            });
        }
        let label = step.label.trim();
        if label.is_empty()
            || label.chars().count() > MAX_SESSION_FLOW_STEP_LABEL_LEN
            || has_control_char(label)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_flow_step_label",
                message: format!(
                    "Step label must be 1..={MAX_SESSION_FLOW_STEP_LABEL_LEN} single-line characters"
                ),
            });
        }
        let owner_name = step.owner_name.trim();
        if owner_name.is_empty()
            || owner_name.chars().count() > MAX_SESSION_FLOW_OWNER_NAME_LEN
            || has_control_char(owner_name)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_flow_owner_name",
                message: format!(
                    "Owner name must be 1..={MAX_SESSION_FLOW_OWNER_NAME_LEN} single-line characters"
                ),
            });
        }
        let provider_id = match step.provider_id.as_deref() {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    let normalized = trimmed.to_ascii_lowercase();
                    if !is_valid_provider_id(&normalized) {
                        return Err(DbError::InvalidInput {
                            code: "invalid_flow_provider_id",
                            message: format!(
                                "providerId must be 1..={MAX_SESSION_FLOW_PROVIDER_ID_LEN} ASCII identifier characters"
                            ),
                        });
                    }
                    Some(normalized)
                }
            }
        };
        out.push(SessionFlowStep {
            id: id.to_string(),
            label: label.to_string(),
            status: step.status,
            owner_kind: step.owner_kind,
            owner_name: owner_name.to_string(),
            provider_id,
        });
    }
    Ok(out)
}

enum StepReference<'a> {
    Manual,
    InvalidReserved,
    Session {
        prefix: &'static str,
        raw_ref: &'a str,
        trimmed_ref: &'a str,
    },
}

fn parse_step_reference(step_id: &str) -> StepReference<'_> {
    let trimmed = step_id.trim();
    let matched = trimmed
        .strip_prefix("child:")
        .map(|rest| ("child:", rest))
        .or_else(|| {
            trimmed
                .strip_prefix("delegation-")
                .map(|rest| ("delegation-", rest))
        });
    let Some((prefix, raw_ref)) = matched else {
        return StepReference::Manual;
    };
    let trimmed_ref = raw_ref.trim();
    if trimmed_ref.is_empty() {
        return StepReference::InvalidReserved;
    }
    StepReference::Session {
        prefix,
        raw_ref,
        trimmed_ref,
    }
}

fn normalize_session_id(raw: &str) -> String {
    sanitize_single_line(raw, raw.chars().count())
}

fn derive_session_step_base(prefix: &str, session_id: &str) -> String {
    sanitize_or_fallback(
        &format!("{prefix}{session_id}"),
        MAX_SESSION_FLOW_STEP_ID_LEN,
        "step",
    )
}

fn strip_dedup_suffix(ref_id: &str) -> Option<&str> {
    let (prefix, suffix) = ref_id.rsplit_once('-')?;
    if prefix.is_empty() || suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(prefix)
}

fn is_blank_or_dedup_only_ref(ref_id: &str) -> bool {
    let trimmed = ref_id.trim();
    if trimmed.is_empty() || normalize_session_id(trimmed).is_empty() {
        return true;
    }
    if let Some(digits) = trimmed.strip_prefix('-')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    strip_dedup_suffix(ref_id).is_some_and(|base| normalize_session_id(base).is_empty())
        || strip_dedup_suffix(trimmed).is_some_and(|base| normalize_session_id(base).is_empty())
}

fn matches_base_or_dedup_suffix(step_id: &str, base: &str) -> bool {
    if step_id == base {
        return true;
    }
    let Some((prefix, suffix)) = step_id.rsplit_once('-') else {
        return false;
    };
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let max_prefix = MAX_SESSION_FLOW_STEP_ID_LEN.saturating_sub(suffix.len() + 1);
    let expected = truncate_chars(base, max_prefix).trim_end().to_string();
    prefix == expected
}

struct SessionEntry {
    raw: String,
    normalized: String,
    child_base: String,
    delegation_base: String,
    child_normalized_base: String,
    delegation_normalized_base: String,
}

impl SessionEntry {
    fn new(raw: String) -> Self {
        let normalized = normalize_session_id(&raw);
        let child_base = derive_session_step_base("child:", &raw);
        let delegation_base = derive_session_step_base("delegation-", &raw);
        let child_normalized_base = derive_session_step_base("child:", &normalized);
        let delegation_normalized_base = derive_session_step_base("delegation-", &normalized);
        Self {
            raw,
            normalized,
            child_base,
            delegation_base,
            child_normalized_base,
            delegation_normalized_base,
        }
    }

    fn base_for(&self, prefix: &str) -> &str {
        if prefix == "child:" {
            &self.child_base
        } else {
            &self.delegation_base
        }
    }

    fn normalized_base_for(&self, prefix: &str) -> &str {
        if prefix == "child:" {
            &self.child_normalized_base
        } else {
            &self.delegation_normalized_base
        }
    }
}

struct ForeignSessionIndex {
    entries: Vec<SessionEntry>,
    exact: HashSet<String>,
    trimmed: HashSet<String>,
    normalized: HashSet<String>,
    child_bases: HashSet<String>,
    delegation_bases: HashSet<String>,
}

impl ForeignSessionIndex {
    fn from_ids(ids: impl IntoIterator<Item = String>) -> Self {
        let mut entries = Vec::new();
        let mut exact = HashSet::new();
        let mut trimmed = HashSet::new();
        let mut normalized = HashSet::new();
        let mut child_bases = HashSet::new();
        let mut delegation_bases = HashSet::new();
        for raw in ids {
            let entry = SessionEntry::new(raw);
            exact.insert(entry.raw.clone());
            trimmed.insert(entry.raw.trim().to_string());
            normalized.insert(entry.normalized.clone());
            child_bases.insert(entry.child_base.clone());
            delegation_bases.insert(entry.delegation_base.clone());
            child_bases.insert(entry.child_normalized_base.clone());
            delegation_bases.insert(entry.delegation_normalized_base.clone());
            entries.push(entry);
        }
        Self {
            entries,
            exact,
            trimmed,
            normalized,
            child_bases,
            delegation_bases,
        }
    }

    fn contains_id(&self, candidate: &str) -> bool {
        self.exact.contains(candidate)
            || self.trimmed.contains(candidate)
            || self.normalized.contains(candidate)
    }

    fn contains_base(&self, prefix: &str, candidate: &str) -> bool {
        let bases = if prefix == "child:" {
            &self.child_bases
        } else {
            &self.delegation_bases
        };
        bases.contains(candidate)
    }
}

struct ScopeSessionIndex {
    foreign: ForeignSessionIndex,
    allowed: Vec<SessionEntry>,
}

impl ScopeSessionIndex {
    fn load_on_conn(conn: &Connection, allowed_json: &str) -> Result<Self, DbError> {
        let foreign_sql = format!(
            "SELECT id FROM sessions WHERE project_id IS NULL OR TRIM(project_id) = '' OR NOT ({})",
            in_allowed_projects("project_id", 1)
        );
        let mut foreign_stmt = conn.prepare(&foreign_sql)?;
        let foreign_ids = foreign_stmt
            .query_map([allowed_json], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;

        let allowed_sql = format!(
            "SELECT id FROM sessions WHERE project_id IS NOT NULL AND TRIM(project_id) != '' AND ({})",
            in_allowed_projects("project_id", 1)
        );
        let mut allowed_stmt = conn.prepare(&allowed_sql)?;
        let allowed_ids = allowed_stmt
            .query_map([allowed_json], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Self {
            foreign: ForeignSessionIndex::from_ids(foreign_ids),
            allowed: allowed_ids.into_iter().map(SessionEntry::new).collect(),
        })
    }

    fn is_step_forbidden(&self, step_id: &str) -> bool {
        let (prefix, raw_ref, trimmed_ref) = match parse_step_reference(step_id) {
            StepReference::Manual => return false,
            StepReference::InvalidReserved => return true,
            StepReference::Session {
                prefix,
                raw_ref,
                trimmed_ref,
            } => (prefix, raw_ref, trimmed_ref),
        };
        let trimmed_step_id = step_id.trim();
        let is_truncated = trimmed_step_id.chars().count() >= MAX_SESSION_FLOW_STEP_ID_LEN;
        let raw_base = strip_dedup_suffix(raw_ref);
        let trimmed_base = strip_dedup_suffix(trimmed_ref);
        let sanitized_ref = sanitize_single_line(trimmed_ref, MAX_SESSION_FLOW_STEP_ID_LEN);
        let sanitized_base = strip_dedup_suffix(&sanitized_ref);
        let normalized_raw = normalize_session_id(raw_ref);
        let normalized_raw_base = raw_base.map(normalize_session_id);
        let normalized_trimmed_base = trimmed_base.map(normalize_session_id);
        let normalized_sanitized_base = sanitized_base.map(normalize_session_id);

        if self.foreign.normalized.contains("")
            && (is_blank_or_dedup_only_ref(raw_ref)
                || is_blank_or_dedup_only_ref(trimmed_ref)
                || is_blank_or_dedup_only_ref(&sanitized_ref))
        {
            return true;
        }

        if self.foreign.contains_id(raw_ref)
            || self.foreign.contains_id(trimmed_ref)
            || self.foreign.contains_id(&sanitized_ref)
            || self.foreign.contains_id(&normalized_raw)
            || raw_base.is_some_and(|b| self.foreign.contains_id(b))
            || trimmed_base.is_some_and(|b| self.foreign.contains_id(b))
            || sanitized_base.is_some_and(|b| self.foreign.contains_id(b))
            || normalized_raw_base
                .as_deref()
                .is_some_and(|b| self.foreign.contains_id(b))
            || normalized_trimmed_base
                .as_deref()
                .is_some_and(|b| self.foreign.contains_id(b))
            || normalized_sanitized_base
                .as_deref()
                .is_some_and(|b| self.foreign.contains_id(b))
        {
            return true;
        }

        let canonical_raw = format!("{prefix}{raw_ref}");
        let canonical_trimmed = format!("{prefix}{trimmed_ref}");
        let canonical_sanitized = format!("{prefix}{sanitized_ref}");

        if self.foreign.contains_base(prefix, trimmed_step_id)
            || self.foreign.contains_base(prefix, &canonical_raw)
            || self.foreign.contains_base(prefix, &canonical_trimmed)
            || self.foreign.contains_base(prefix, &canonical_sanitized)
        {
            return true;
        }

        for entry in &self.foreign.entries {
            let base = entry.base_for(prefix);
            let normalized_base = entry.normalized_base_for(prefix);
            let dedup_match = matches_base_or_dedup_suffix(trimmed_step_id, base)
                || matches_base_or_dedup_suffix(&canonical_raw, base)
                || matches_base_or_dedup_suffix(&canonical_trimmed, base)
                || matches_base_or_dedup_suffix(&canonical_sanitized, base)
                || matches_base_or_dedup_suffix(&canonical_sanitized, normalized_base);
            let prefix_match = is_truncated
                && (entry.raw.starts_with(raw_ref)
                    || entry.raw.starts_with(trimmed_ref)
                    || raw_base.is_some_and(|b| entry.raw.starts_with(b))
                    || trimmed_base.is_some_and(|b| entry.raw.starts_with(b))
                    || entry.normalized.starts_with(&sanitized_ref)
                    || sanitized_base.is_some_and(|b| entry.normalized.starts_with(b)));
            if dedup_match || prefix_match {
                return true;
            }
        }

        let mut has_allowed = false;
        for entry in &self.allowed {
            let base = entry.base_for(prefix);
            let exact_match = raw_ref == entry.raw || trimmed_ref == entry.raw;
            if exact_match || matches_base_or_dedup_suffix(trimmed_step_id, base) {
                has_allowed = true;
                break;
            }
        }
        !has_allowed
    }
}

fn has_reserved_step(steps: &[SessionFlowStep]) -> bool {
    steps
        .iter()
        .any(|step| !matches!(parse_step_reference(&step.id), StepReference::Manual))
}

fn filter_steps_for_scope_on_conn(
    conn: &Connection,
    steps: Vec<SessionFlowStep>,
    allowed_project_ids: Option<&[String]>,
) -> Result<(Vec<SessionFlowStep>, bool), DbError> {
    let Some(allowed) = allowed_project_ids else {
        return Ok((steps, false));
    };
    if !has_reserved_step(&steps) {
        return Ok((steps, false));
    }
    if allowed.iter().all(|id| id.trim().is_empty()) {
        let mut kept = Vec::with_capacity(steps.len());
        let mut hidden = false;
        for step in steps {
            if matches!(parse_step_reference(&step.id), StepReference::Manual) {
                kept.push(step);
            } else {
                hidden = true;
            }
        }
        return Ok((kept, hidden));
    }
    let allowed_json = allowed_projects_param(Some(allowed)).unwrap_or_default();
    let index = ScopeSessionIndex::load_on_conn(conn, &allowed_json)?;
    let mut kept = Vec::with_capacity(steps.len());
    let mut hidden = false;
    for step in steps {
        if index.is_step_forbidden(&step.id) {
            hidden = true;
        } else {
            kept.push(step);
        }
    }
    Ok((kept, hidden))
}

fn has_forbidden_step_on_conn(
    conn: &Connection,
    steps: &[SessionFlowStep],
    allowed: &[String],
) -> Result<bool, DbError> {
    if !has_reserved_step(steps) {
        return Ok(false);
    }
    if allowed.iter().all(|id| id.trim().is_empty()) {
        return Ok(true);
    }
    let allowed_json = allowed_projects_param(Some(allowed)).unwrap_or_default();
    let index = ScopeSessionIndex::load_on_conn(conn, &allowed_json)?;
    Ok(steps.iter().any(|step| index.is_step_forbidden(&step.id)))
}

fn load_persisted_steps_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<Vec<SessionFlowStep>>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT steps_json FROM session_flows WHERE session_id = ?1 LIMIT 1",
            [session_id],
            |row| row.get(0),
        )
        .optional()?;
    match raw {
        Some(json_str) => {
            let steps: Vec<SessionFlowStep> = serde_json::from_str(&json_str)?;
            Ok(Some(steps))
        }
        None => Ok(None),
    }
}

fn derive_session_flow_steps_on_conn(
    conn: &Connection,
    session: &SessionRecord,
) -> Result<Vec<SessionFlowStep>, DbError> {
    let mut steps = Vec::new();
    let mut used_ids = HashSet::new();

    let mut work_stmt = conn.prepare(
        "SELECT id, title, assignee, status
         FROM session_work_items
         WHERE session_id = ?1 AND status != 'dropped_by_user'
         ORDER BY pinned DESC, origin_turn_seq ASC, created_at ASC, id ASC
         LIMIT ?2",
    )?;
    let work_rows =
        work_stmt.query_map(params![&session.id, MAX_SESSION_FLOW_STEPS as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
    for row in work_rows {
        let (id, title, assignee, status) = row?;
        let label = sanitize_single_line(&title, MAX_SESSION_FLOW_STEP_LABEL_LEN);
        if label.is_empty() {
            continue;
        }
        let (owner_kind, owner_name, provider_id) =
            map_work_item_owner(assignee.as_deref(), &session.provider);
        steps.push(SessionFlowStep {
            id: unique_step_id(&mut used_ids, &id),
            label,
            status: map_work_item_status(&status),
            owner_kind,
            owner_name,
            provider_id,
        });
    }

    if steps.len() < MAX_SESSION_FLOW_STEPS {
        let remaining = (MAX_SESSION_FLOW_STEPS - steps.len()) as i64;
        let child_sql = "SELECT id, title, role, provider, status, ended_at
             FROM sessions
             WHERE parent_session_id = ?1
               AND deleted_at IS NULL
               AND archived_at IS NULL
               AND lower(status) != 'archived'
               AND COALESCE(CASE WHEN forked_from IS NOT NULL AND json_valid(forked_from) THEN lower(trim(json_extract(forked_from, '$.kind'))) END, '') NOT IN ('fork', 'side_chat')
             ORDER BY created_at ASC, id ASC
             LIMIT ?2";
        let mut child_stmt = conn.prepare(child_sql)?;
        let child_rows = child_stmt.query_map(params![&session.id, remaining], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;
        for row in child_rows {
            let (id, title, role, provider, status, ended_at) = row?;
            let title_clean = title
                .as_deref()
                .map(|s| sanitize_single_line(s, MAX_SESSION_FLOW_STEP_LABEL_LEN))
                .filter(|s| !s.is_empty());
            let role_clean = {
                let s = sanitize_single_line(&role, MAX_SESSION_FLOW_STEP_LABEL_LEN);
                (!s.is_empty()).then_some(s)
            };
            let provider_label = {
                let s = sanitize_single_line(&provider, MAX_SESSION_FLOW_STEP_LABEL_LEN);
                (!s.is_empty()).then_some(s)
            };
            let label = title_clean
                .or(role_clean)
                .or(provider_label)
                .unwrap_or_else(|| "작업".to_string());
            let owner_src = provider.trim();
            steps.push(SessionFlowStep {
                id: unique_step_id(&mut used_ids, &derive_session_step_base("delegation-", &id)),
                label,
                status: map_child_session_status(&status, ended_at.as_deref()),
                owner_kind: SessionFlowOwnerKind::Provider,
                owner_name: sanitize_or_fallback(
                    owner_src,
                    MAX_SESSION_FLOW_OWNER_NAME_LEN,
                    "agent",
                ),
                provider_id: normalize_provider_id_hint(owner_src),
            });
        }
    }

    if steps.len() < MAX_SESSION_FLOW_STEPS {
        let remaining = (MAX_SESSION_FLOW_STEPS - steps.len()) as i64;
        let now = now_iso();
        let mut approval_stmt = conn.prepare(
            "SELECT approval_id, tool_name
             FROM session_tool_approvals
             WHERE session_id = ?1 AND status = 'pending' AND expires_at > ?2
             ORDER BY created_at ASC, approval_id ASC
             LIMIT ?3",
        )?;
        let approval_rows = approval_stmt
            .query_map(params![&session.id, &now, remaining], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
        for row in approval_rows {
            let (approval_id, tool_name) = row?;
            let sanitized_tool = sanitize_single_line(&tool_name, MAX_SESSION_FLOW_STEP_LABEL_LEN);
            let label = if sanitized_tool.is_empty() {
                "승인 대기".to_string()
            } else {
                sanitize_single_line(
                    &format!("승인 대기: {sanitized_tool}"),
                    MAX_SESSION_FLOW_STEP_LABEL_LEN,
                )
            };
            steps.push(SessionFlowStep {
                id: unique_step_id(&mut used_ids, &format!("approval-{approval_id}")),
                label,
                status: SessionFlowStepStatus::WaitingHuman,
                owner_kind: SessionFlowOwnerKind::Human,
                owner_name: "나".to_string(),
                provider_id: None,
            });
        }
    }

    if steps.len() < MAX_SESSION_FLOW_STEPS {
        let active_list_id: Option<String> = conn
            .query_row(
                "SELECT list_id
                 FROM session_human_check_requests
                 WHERE session_id = ?1 AND kind = 'list' AND status = 'ready' AND list_id IS NOT NULL
                 ORDER BY seq DESC
                 LIMIT 1",
                [&session.id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(list_id) = active_list_id {
            let remaining = (MAX_SESSION_FLOW_STEPS - steps.len()) as i64;
            let mut check_stmt = conn.prepare(
                "SELECT c.id, c.question
                 FROM session_human_checks c
                 WHERE c.session_id = ?1
                   AND c.list_id = ?2
                   AND NOT EXISTS (
                       SELECT 1
                       FROM session_human_check_results res
                       WHERE res.session_id = c.session_id
                         AND res.check_id = c.id
                   )
                 ORDER BY c.position ASC
                 LIMIT ?3",
            )?;
            let check_rows = check_stmt
                .query_map(params![&session.id, &list_id, remaining], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
            for row in check_rows {
                let (check_id, question) = row?;
                steps.push(SessionFlowStep {
                    id: unique_step_id(&mut used_ids, &format!("human-check-{check_id}")),
                    label: sanitize_or_fallback(
                        &question,
                        MAX_SESSION_FLOW_STEP_LABEL_LEN,
                        "사람 확인 대기",
                    ),
                    status: SessionFlowStepStatus::WaitingHuman,
                    owner_kind: SessionFlowOwnerKind::Human,
                    owner_name: "나".to_string(),
                    provider_id: None,
                });
            }
        }
    }

    if steps.len() < 2 {
        return Ok(Vec::new());
    }
    Ok(steps)
}

impl SessionsDb<'_> {
    pub fn get_session_flow(
        &self,
        session_id: &str,
        editable: bool,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<SessionFlowResponse, DbError> {
        self.with_conn(|conn| {
            let session = get_session_on_conn(conn, session_id)?;
            let archived = is_session_or_project_archived_on_conn(conn, &session)?;
            let (steps, has_hidden) = match load_persisted_steps_on_conn(conn, &session.id)? {
                Some(persisted) => {
                    filter_steps_for_scope_on_conn(conn, persisted, allowed_project_ids)?
                }
                None => {
                    let derived = derive_session_flow_steps_on_conn(conn, &session)?;
                    filter_steps_for_scope_on_conn(conn, derived, allowed_project_ids)?
                }
            };
            Ok(SessionFlowResponse {
                session_id: session.id,
                editable: editable && !archived && !has_hidden,
                steps,
            })
        })
    }

    pub fn set_session_flow(
        &self,
        session_id: &str,
        steps: &[SessionFlowStep],
        allowed_project_ids: Option<&[String]>,
    ) -> Result<(SessionFlowResponse, i64), DbError> {
        let normalized = validate_session_flow_steps(steps)?;
        let steps_json = serde_json::to_string(&normalized)?;
        self.with_write_tx(|tx| {
            let session = get_session_on_conn(tx, session_id)?;
            if is_session_or_project_archived_on_conn(tx, &session)? {
                return Err(DbError::Conflict {
                    code: "session_archived",
                    message: format!("Session '{}' is archived and read-only", session.id),
                });
            }
            if let Some(allowed) = allowed_project_ids {
                match load_persisted_steps_on_conn(tx, &session.id)? {
                    Some(existing) => {
                        if has_forbidden_step_on_conn(tx, &existing, allowed)? {
                            return Err(DbError::Forbidden {
                                code: "flow_contains_out_of_scope_steps",
                                message: "Session flow contains steps outside allowed projects"
                                    .to_string(),
                            });
                        }
                    }
                    None => {
                        let derived = derive_session_flow_steps_on_conn(tx, &session)?;
                        let (_, has_hidden) =
                            filter_steps_for_scope_on_conn(tx, derived, allowed_project_ids)?;
                        if has_hidden {
                            return Err(DbError::Forbidden {
                                code: "flow_contains_out_of_scope_steps",
                                message: "Session flow contains steps outside allowed projects"
                                    .to_string(),
                            });
                        }
                    }
                }
                if has_forbidden_step_on_conn(tx, &normalized, allowed)? {
                    return Err(DbError::Forbidden {
                        code: "flow_step_out_of_scope",
                        message: "Flow step references a session outside allowed projects"
                            .to_string(),
                    });
                }
            }
            tx.execute(
                "INSERT INTO session_flows (session_id, steps_json)
                 VALUES (?1, ?2)
                 ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                params![&session.id, &steps_json],
            )?;
            let seq = append_event_on_conn(
                tx,
                Some(&session.id),
                SESSION_FLOW_EVENT_UPDATED,
                &json!({
                    "sessionId": &session.id,
                    "stepCount": normalized.len(),
                }),
            )?;
            Ok((
                SessionFlowResponse {
                    session_id: session.id,
                    editable: true,
                    steps: normalized,
                },
                seq,
            ))
        })
    }
}
