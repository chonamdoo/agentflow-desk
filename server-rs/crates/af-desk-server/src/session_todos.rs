use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::session_todos::{
    ERR_TODO_IDEMPOTENCY_MISMATCH, ERR_TODO_PERMISSION_CHANGED, ERR_TODO_READ_DISABLED,
    ERR_TODO_REVISION_CONFLICT, ERR_TODO_SESSION_ARCHIVED, ERR_TODO_SINGLE_WRITER_CONFLICT,
    ERR_TODO_WRITE_DISABLED, SESSION_TODO_HISTORY_DEFAULT_LIMIT, SESSION_TODO_HISTORY_MAX_LIMIT,
    SessionTodoState, SessionTodosStore, TodoPlanApplyOutcome, is_non_user_started_by,
    is_session_or_project_archived_on_conn,
};
use af_desk_db::settings::try_read_settings_json;
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::policy::{AutonomyInput, AutonomyLevel, ElevationGrant, effective_autonomy};
use af_protocol::session_todos::{
    SESSION_TODO_MAX_ENTRY_ID_CHARS, TodoPlanChangeEnvelope, TodoPlanChangeSemantics,
    TodoPlanEntry, TodoPlanSource, TodoSessionScopeKind, TodoTrackingCapability,
    TodoTrackingContext, TodoTrackingDecision, TodoTrackingMode, is_valid_id,
    resolve_todo_tracking_mode,
};
use af_redact::sha256_hex;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::{RouteRequest, parse_query_map, run_db};
use crate::providers::SupportedProvider;
use crate::providers::live_progress::{
    NormalizedTodoChangeSemantics, NormalizedTodoEntry, NormalizedTodoPlanChange,
    TodoEnvelopeContext,
};
use crate::routes_wave0::json_response_opts;

pub const SESSION_TODO_COMPLETION_AUTHORITY: &str = "session_todo_plan";
pub const ERR_TODO_SESSION_SCOPE_MISMATCH: &str = "todo_session_scope_mismatch";
pub const LIVE_SESSION_TODO_ACTOR: &str = "session_runner:live";

#[derive(Debug, Clone, Copy)]
pub struct LiveTodoPlanPersistCtx<'a> {
    pub data_dir: &'a Path,
    pub actor: &'a str,
    pub session_id: &'a str,
    pub root_thread_id: &'a str,
    pub turn_id: &'a str,
    pub attempt_id: &'a str,
    pub authorized_estop_epoch: i64,
    pub op_seq: u64,
    pub seed_entries: &'a [NormalizedTodoEntry],
    pub aborted: Option<&'a AtomicBool>,
}

#[derive(Debug)]
pub enum LiveTodoPlanPersistOutcome {
    Persisted(Box<TodoPlanApplyOutcome>),
    SkippedNoop,
    SkippedDisabled,
    SkippedIncompleteOrUnconfirmed,
    SkippedStaleTurnOrEstop,
    SkippedConflict,
    SkippedCapExceeded,
    SkippedAborted,
    Error(DbError),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplySessionTodoRequest {
    envelope: TodoPlanChangeEnvelope,
}

fn state_fields(state: Option<&SessionTodoState>) -> Value {
    match state {
        Some(s) => json!({
            "activeTodoPlan": s.snapshot,
            "trackingMode": s.tracking_mode,
            "attemptId": s.attempt_id,
            "sourceCursor": s.source_cursor,
            "createdAt": s.created_at,
            "updatedAt": s.updated_at,
            "entryTimestamps": s.entry_timestamps,
        }),
        None => json!({
            "activeTodoPlan": Value::Null,
            "trackingMode": Value::Null,
            "attemptId": Value::Null,
            "sourceCursor": Value::Null,
            "createdAt": Value::Null,
            "updatedAt": Value::Null,
            "entryTimestamps": [],
        }),
    }
}

fn is_valid_todo_route_sid(sid: &str) -> bool {
    if sid.is_empty() || sid == "." || sid == ".." {
        return false;
    }
    !sid.bytes()
        .any(|b| matches!(b, b'/' | b'\\' | b'?' | b'#' | b'%'))
}

fn parse_plan_id_query(raw_query: Option<&str>) -> Result<Option<String>, &'static str> {
    let query = parse_query_map(raw_query);
    let Some(raw) = query.get("planId") else {
        return Ok(None);
    };
    if !is_valid_id(raw, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
        return Err("Invalid planId query parameter");
    }
    Ok(Some(raw.clone()))
}

fn parse_history_limit_query(raw_query: Option<&str>) -> Result<usize, &'static str> {
    let query = parse_query_map(raw_query);
    let Some(raw) = query.get("limit") else {
        return Ok(SESSION_TODO_HISTORY_DEFAULT_LIMIT);
    };
    let parsed = raw
        .trim()
        .parse::<usize>()
        .map_err(|_| "Invalid limit query parameter")?;
    if parsed == 0 {
        return Err("limit must be >= 1");
    }
    Ok(parsed.min(SESSION_TODO_HISTORY_MAX_LIMIT))
}

fn todo_tracking_capability_for_provider(provider_id: &str) -> TodoTrackingCapability {
    SupportedProvider::from_id(provider_id)
        .map(SupportedProvider::todo_tracking_capability)
        .unwrap_or(TodoTrackingCapability::UNKNOWN_FAIL_CLOSED)
}

struct TodoDecisionFacts<'a> {
    archived: bool,
    actor: &'a str,
    base_profile: ToolProfile,
    policy: TurnPermissionPolicy,
    unattended_non_full: bool,
    is_work_task: bool,
    is_read_only_chat: bool,
    is_role_or_bot: bool,
    plan_mode: bool,
    host_harness_disabled: bool,
}

fn resolve_decision_from_facts(
    cap: &TodoTrackingCapability,
    facts: &TodoDecisionFacts<'_>,
) -> TodoTrackingDecision {
    let (session_scope, permission_allows_mutation) = if facts.archived {
        (TodoSessionScopeKind::ArchivedOrDeleted, false)
    } else if matches!(facts.base_profile, ToolProfile::NoTools) {
        (TodoSessionScopeKind::NoTools, false)
    } else if matches!(facts.policy, TurnPermissionPolicy::UnattendedReject)
        || facts.unattended_non_full
    {
        (TodoSessionScopeKind::UnattendedReject, false)
    } else if facts.actor.starts_with("mobile:readonly") {
        (TodoSessionScopeKind::MobileReadonly, false)
    } else if facts.is_work_task {
        (TodoSessionScopeKind::WorkTaskClosed, false)
    } else if facts.is_read_only_chat
        || facts.is_role_or_bot
        || facts.plan_mode
        || matches!(facts.base_profile, ToolProfile::ReadOnlyExplorer)
        || matches!(facts.policy, TurnPermissionPolicy::ReadOnly)
    {
        (TodoSessionScopeKind::ReadOnlyExplorer, false)
    } else {
        (TodoSessionScopeKind::Standard, true)
    };
    let context = TodoTrackingContext {
        permission_allows_mutation,
        host_harness_disabled: facts.host_harness_disabled,
        native_confirmed_disabled: false,
        work_task_todo_explicitly_opened: false,
        session_scope,
    };
    resolve_todo_tracking_mode(cap, &context)
}

fn has_table_on_conn(conn: &Connection, table_name: &str) -> Result<bool, DbError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [table_name],
            |r| r.get(0),
        )
        .optional()?;
    Ok(exists.is_some())
}

fn find_automation_id_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<String>, DbError> {
    if !has_table_on_conn(conn, "automation_runs")? {
        return Ok(None);
    }
    let sql = format!(
        "SELECT r.automation_id FROM automation_runs r
         JOIN sessions s ON s.id = r.session_id
         WHERE r.session_id = ?1 AND {}
         ORDER BY r.started_at DESC
         LIMIT 1",
        af_desk_db::write::automation_run_owns_session_sql("s")
    );
    conn.query_row(&sql, [session_id], |r| r.get(0))
        .optional()
        .map_err(DbError::from)
}

fn is_unattended_on_conn(conn: &Connection, session: &SessionRecord) -> bool {
    crate::session_runner::is_unattended_session(session)
        || !matches!(find_automation_id_on_conn(conn, &session.id), Ok(None))
}

fn automation_id_for_session_on_conn(conn: &Connection, session: &SessionRecord) -> Option<String> {
    session
        .started_by
        .get("automationId")
        .or_else(|| session.started_by.get("automation_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| find_automation_id_on_conn(conn, &session.id).ok().flatten())
}

fn automation_grant_on_conn(conn: &Connection, automation_id: &str) -> ElevationGrant {
    let key = format!("automation_autonomy_actor:{automation_id}");
    if !has_table_on_conn(conn, "policy_flags").unwrap_or(false) {
        return ElevationGrant::Absent;
    }
    let actor_flag: Result<Option<String>, _> = conn
        .query_row(
            "SELECT value FROM policy_flags WHERE key = ?1 LIMIT 1",
            [key],
            |r| r.get(0),
        )
        .optional();
    match actor_flag {
        Ok(Some(actor)) => crate::policy_shadow::elevation_grant_for_actor(&actor),
        Ok(None) => {
            if !has_table_on_conn(conn, "automations").unwrap_or(false) {
                return ElevationGrant::Absent;
            }
            let created_ms = conn
                .query_row(
                    "SELECT created_at FROM automations WHERE id = ?1 LIMIT 1",
                    [automation_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
                .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw.trim()).ok())
                .map(|dt| dt.timestamp_millis());
            let Some(created_ms) = created_ms else {
                return ElevationGrant::Absent;
            };
            let since_ms = conn
                .query_row(
                    "SELECT value FROM policy_flags WHERE key = ?1 LIMIT 1",
                    [af_desk_db::write::POLICY_ACTOR_TRACKING_SINCE_KEY],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
                .and_then(|raw| raw.trim().parse::<i64>().ok());
            if since_ms.is_some_and(|s| created_ms < s) {
                ElevationGrant::Owner
            } else {
                ElevationGrant::Absent
            }
        }
        Err(_) => ElevationGrant::Absent,
    }
}

fn stored_grant_on_conn(conn: &Connection, session: &SessionRecord) -> ElevationGrant {
    if let Some(raw_val) = session
        .start_meta
        .as_ref()
        .and_then(|meta| meta.get("elevationGrant"))
        .filter(|v| !v.is_null())
    {
        return crate::policy_shadow::elevation_grant_from_str(raw_val.as_str())
            .unwrap_or(ElevationGrant::Absent);
    }
    if let Some(auto_id) = automation_id_for_session_on_conn(conn, session) {
        return automation_grant_on_conn(conn, &auto_id);
    }
    if crate::session_runner::is_unattended_session(session) {
        ElevationGrant::Absent
    } else {
        ElevationGrant::Owner
    }
}

fn extract_fork_id_from_value(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Object(_) => val
            .get("sessionId")
            .or_else(|| val.get("session_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        _ => None,
    }
}

fn forked_from_session_id_on_conn(conn: &Connection, session: &SessionRecord) -> Option<String> {
    if let Some(id) = session
        .forked_from
        .as_ref()
        .and_then(extract_fork_id_from_value)
    {
        return Some(id);
    }
    let raw = conn
        .query_row(
            "SELECT forked_from FROM sessions WHERE id = ?1 LIMIT 1",
            [session.id.as_str()],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()?;
    if let Ok(parsed) = serde_json::from_str::<Value>(&raw) {
        extract_fork_id_from_value(&parsed)
    } else {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }
}

fn effective_parent_session_id_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    grant: ElevationGrant,
) -> Option<String> {
    let pid = session
        .parent_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let fork_src = forked_from_session_id_on_conn(conn, session);
    if grant == ElevationGrant::Owner && fork_src.as_deref() == Some(pid) {
        None
    } else {
        Some(pid.to_string())
    }
}

fn resolve_raw_autonomy_on_conn(
    conn: &Connection,
    settings: &Value,
    session: &SessionRecord,
) -> String {
    let project_row = session.project_id.as_deref().and_then(|pid| {
        conn.query_row(
            "SELECT autonomy, autonomy_mode FROM projects WHERE id = ?1 LIMIT 1",
            [pid],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .ok()
        .flatten()
    });
    let settings_autonomy = settings
        .get("autonomy")
        .and_then(|a| a.get("default"))
        .and_then(Value::as_str);
    crate::session_runner::resolve_effective_session_autonomy(
        session,
        project_row.as_ref().and_then(|(a, _)| a.as_deref()),
        project_row.as_ref().map(|(_, m)| m.as_str()),
        settings_autonomy,
    )
}

fn shape_cap_for_session(session: &SessionRecord) -> AutonomyLevel {
    if af_desk_db::models::is_read_only_chat(session.forked_from.as_ref())
        || session.plan_mode
        || crate::session_runner::tool_profile_for_session_role(&session.role)
            != ToolProfile::WriteWorker
    {
        AutonomyLevel::ReadOnly
    } else {
        AutonomyLevel::Full
    }
}

fn resolve_parent_cap_by_id_on_conn(
    conn: &Connection,
    settings: &Value,
    parent_id: Option<&str>,
) -> AutonomyLevel {
    let mut visited = std::collections::HashSet::new();
    let mut current_id = parent_id.map(ToString::to_string);
    let mut cap = AutonomyLevel::Full;
    for _ in 0..8 {
        let Some(pid) = current_id else {
            break;
        };
        if !visited.insert(pid.clone()) {
            break;
        }
        let Ok(parent) =
            af_desk_db::session_todos::get_session_for_permission_cap_on_conn(conn, &pid)
        else {
            return AutonomyLevel::ReadOnly;
        };
        let parent_req = resolve_raw_autonomy_on_conn(conn, settings, &parent);
        let parent_grant = stored_grant_on_conn(conn, &parent);
        let parent_input = AutonomyInput {
            requested: AutonomyLevel::from_str_lossy(Some(&parent_req))
                .unwrap_or(AutonomyLevel::WorkspaceAuto),
            owner_cap: crate::policy_shadow::read_owner_cap_level(settings),
            unattended_cap: crate::policy_shadow::read_unattended_cap_level(settings),
            shape_cap: shape_cap_for_session(&parent),
            parent_cap: AutonomyLevel::Full,
            grant: parent_grant,
            attended: !is_unattended_on_conn(conn, &parent),
            is_blackbox: crate::policy_shadow::is_blackbox_session_fields(
                &parent.role,
                parent.start_meta.as_ref(),
                settings,
                &parent.provider,
                parent.model.as_deref(),
            ),
        };
        let (parent_eff, _) = effective_autonomy(&parent_input);
        cap = cap.min(parent_eff);
        current_id = effective_parent_session_id_on_conn(conn, &parent, parent_grant);
    }
    cap
}

fn running_auto_turn_origin_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<String>, DbError> {
    if !has_table_on_conn(conn, "completion_check_chains")? || !has_table_on_conn(conn, "turns")? {
        return Ok(None);
    }
    conn.query_row(
        "SELECT c.origin_autonomy FROM completion_check_chains c
         JOIN turns t ON t.session_id = c.session_id
         WHERE c.session_id = ?1 AND c.state = 'retry_running'
           AND t.status = 'running' AND t.kind = ?2
         LIMIT 1",
        params![
            session_id,
            af_desk_db::completion_checks::COMPLETION_CHECK_TURN_KIND
        ],
        |r| r.get(0),
    )
    .optional()
    .map_err(DbError::from)
}

fn effective_session_autonomy_on_conn(
    conn: &Connection,
    settings: &Value,
    session: &SessionRecord,
) -> String {
    let raw = resolve_raw_autonomy_on_conn(conn, settings, session);
    let grant = stored_grant_on_conn(conn, session);
    let attended = !is_unattended_on_conn(conn, session);
    let eff_pid = effective_parent_session_id_on_conn(conn, session, grant);
    let mut parent_cap = resolve_parent_cap_by_id_on_conn(conn, settings, eff_pid.as_deref());
    if grant != ElevationGrant::Owner
        && let Some(fork_src_id) = forked_from_session_id_on_conn(conn, session)
    {
        parent_cap = parent_cap.min(resolve_parent_cap_by_id_on_conn(
            conn,
            settings,
            Some(&fork_src_id),
        ));
    }
    let model_for_bb = session
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let is_blackbox = crate::policy_shadow::is_blackbox_session_fields(
        &session.role,
        session.start_meta.as_ref(),
        settings,
        &session.provider,
        model_for_bb,
    );
    let requested =
        AutonomyLevel::from_str_lossy(Some(&raw)).unwrap_or(AutonomyLevel::WorkspaceAuto);
    let requested = match running_auto_turn_origin_on_conn(conn, &session.id) {
        Ok(None) => requested,
        Ok(Some(origin)) => {
            let cap = crate::completion_checks::parse_autonomy_level_fail_closed(&origin);
            if cap.rank() < requested.rank() {
                cap
            } else {
                requested
            }
        }
        Err(_) => AutonomyLevel::ReadOnly,
    };
    let (autonomy, _) = effective_autonomy(&AutonomyInput {
        requested,
        owner_cap: crate::policy_shadow::read_owner_cap_level(settings),
        unattended_cap: crate::policy_shadow::read_unattended_cap_level(settings),
        shape_cap: shape_cap_for_session(session),
        parent_cap,
        grant,
        attended,
        is_blackbox,
    });
    autonomy.as_str().to_string()
}

fn is_work_task_session_on_conn(conn: &Connection, session_id: &str) -> bool {
    if !has_table_on_conn(conn, "pm_swarm_slices").unwrap_or(true) {
        return false;
    }
    conn.query_row(
        "SELECT 1 FROM pm_swarm_slices WHERE session_id = ?1 LIMIT 1",
        [session_id],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .map(|row| row.is_some())
    .unwrap_or(true)
}

fn resolve_session_todo_decision_on_conn(
    conn: &Connection,
    settings: &Value,
    actor: &str,
    session: &SessionRecord,
) -> TodoTrackingDecision {
    resolve_session_todo_decision_with_capability_on_conn(conn, settings, actor, session, None)
}

pub(crate) fn resolve_session_todo_decision_with_capability_on_conn(
    conn: &Connection,
    settings: &Value,
    actor: &str,
    session: &SessionRecord,
    capability_override: Option<TodoTrackingCapability>,
) -> TodoTrackingDecision {
    let archived = is_session_or_project_archived_on_conn(conn, session).unwrap_or(true);
    let cap = capability_override
        .unwrap_or_else(|| todo_tracking_capability_for_provider(&session.provider));
    let effective_autonomy = effective_session_autonomy_on_conn(conn, settings, session);
    let base_profile = crate::session_runner::effective_session_tool_profile_with_autonomy(
        session,
        &effective_autonomy,
    );
    let policy = crate::session_runner::resolve_turn_permission_policy_with_effective(
        session,
        base_profile,
        &effective_autonomy,
    );
    let unattended =
        is_unattended_on_conn(conn, session) || is_non_user_started_by(&session.started_by);
    let unattended_non_full =
        unattended && (session.plan_mode || !effective_autonomy.eq_ignore_ascii_case("full"));
    let is_work_task = is_work_task_session_on_conn(conn, &session.id);
    let is_read_only_chat = af_desk_db::models::is_read_only_chat(session.forked_from.as_ref());
    let is_role_or_bot = is_non_user_started_by(&session.started_by)
        || matches!(
            session.role.trim().to_ascii_lowercase().as_str(),
            "orchestrator" | "pm" | "bot" | "role"
        );
    resolve_decision_from_facts(
        &cap,
        &TodoDecisionFacts {
            archived,
            actor,
            base_profile,
            policy,
            unattended_non_full,
            is_work_task,
            is_read_only_chat,
            is_role_or_bot,
            plan_mode: session.plan_mode,
            host_harness_disabled: crate::mcp_schema_compat::is_class_b_off(),
        },
    )
}

pub(crate) fn settings_fingerprint(settings: &Value) -> Result<String, DbError> {
    let bytes = serde_json::to_vec(settings)?;
    Ok(sha256_hex(&bytes))
}

fn read_settings_fail_closed_for_read(data_dir: &Path) -> Result<Value, DbError> {
    try_read_settings_json(data_dir).map_err(|err| DbError::Forbidden {
        code: ERR_TODO_READ_DISABLED,
        message: format!("todo reads are disabled because settings could not be read: {err}"),
    })
}

pub(crate) fn read_settings_fail_closed_for_write(data_dir: &Path) -> Result<Value, DbError> {
    try_read_settings_json(data_dir).map_err(|err| DbError::Forbidden {
        code: ERR_TODO_WRITE_DISABLED,
        message: format!("todo writes are disabled because settings could not be read: {err}"),
    })
}

pub fn session_allows_todo_reads_with_settings(
    db: &DeskDb,
    settings: &Value,
    actor: &str,
    session: &SessionRecord,
) -> bool {
    db.with_conn(|conn| {
        Ok(
            resolve_session_todo_decision_on_conn(conn, settings, actor, session)
                .allows_read_updates,
        )
    })
    .unwrap_or(false)
}

pub fn session_allows_todo_reads(
    db: &DeskDb,
    data_dir: &Path,
    actor: &str,
    session: &SessionRecord,
) -> bool {
    let Ok(settings) = try_read_settings_json(data_dir) else {
        return false;
    };
    session_allows_todo_reads_with_settings(db, &settings, actor, session)
}

fn ensure_todo_read_allowed_on_conn(
    conn: &Connection,
    settings: &Value,
    actor: &str,
    session: &SessionRecord,
) -> Result<(), DbError> {
    let decision = resolve_session_todo_decision_on_conn(conn, settings, actor, session);
    if !decision.allows_read_updates {
        return Err(DbError::Forbidden {
            code: ERR_TODO_READ_DISABLED,
            message: format!(
                "todo reads are not allowed in {} mode ({})",
                decision.mode.as_str(),
                decision.reason.as_str()
            ),
        });
    }
    Ok(())
}

fn decision_allows_todo_writes(decision: TodoTrackingDecision) -> bool {
    matches!(
        decision.mode,
        TodoTrackingMode::NativeStructuredPlanTool | TodoTrackingMode::FallbackMcpTodoTool
    )
}

pub(crate) fn bounded_todo_id(prefix: &str, raw: &str) -> String {
    let candidate = format!("{prefix}-{raw}");
    if is_valid_id(&candidate, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
        return candidate;
    }
    let digest = sha256_hex(raw.as_bytes());
    let short = &digest[..digest.len().min(32)];
    format!("{prefix}-{short}")
}

fn is_same_turn_attempt(existing: &SessionTodoState, turn_id: &str, attempt_id: &str) -> bool {
    existing.snapshot.turn_id == turn_id && existing.attempt_id == attempt_id
}

fn compare_numeric_cursor(
    existing: Option<&str>,
    incoming: Option<&str>,
) -> Option<std::cmp::Ordering> {
    let (Some(prev), Some(next)) = (existing, incoming) else {
        return None;
    };
    match (prev.trim().parse::<u64>(), next.trim().parse::<u64>()) {
        (Ok(prev_num), Ok(next_num)) => Some(next_num.cmp(&prev_num)),
        _ => None,
    }
}

fn is_aborted(ctx: LiveTodoPlanPersistCtx<'_>) -> bool {
    ctx.aborted.is_some_and(|flag| flag.load(Ordering::Acquire))
}

fn should_record_cursor_on_noop(
    existing: &SessionTodoState,
    turn_id: &str,
    attempt_id: &str,
    incoming_cursor: Option<&str>,
) -> bool {
    let Some(next) = incoming_cursor else {
        return false;
    };
    if !is_same_turn_attempt(existing, turn_id, attempt_id) {
        return true;
    }
    match existing.source_cursor.as_deref() {
        Some(_) => {
            compare_numeric_cursor(existing.source_cursor.as_deref(), Some(next))
                == Some(std::cmp::Ordering::Greater)
        }
        None => true,
    }
}

enum InitialSeedMerge {
    NotApplicable,
    Materialized(NormalizedTodoPlanChange),
    CapExceeded,
}

fn materialize_initial_patch_from_seed(
    change: &NormalizedTodoPlanChange,
    seed_entries: &[NormalizedTodoEntry],
) -> InitialSeedMerge {
    if change.semantics != NormalizedTodoChangeSemantics::PatchById || seed_entries.is_empty() {
        return InitialSeedMerge::NotApplicable;
    }
    let mut merged: Vec<NormalizedTodoEntry> = seed_entries.to_vec();
    if !change.remove_ids.is_empty() {
        merged.retain(|entry| {
            entry
                .id
                .as_deref()
                .is_none_or(|id| !change.remove_ids.iter().any(|rem| rem == id))
        });
    }
    for patch_entry in &change.entries {
        if let Some(patch_id) = patch_entry.id.as_deref()
            && let Some(existing_entry) = merged
                .iter_mut()
                .find(|entry| entry.id.as_deref() == Some(patch_id))
        {
            existing_entry.text = patch_entry.text.clone();
            existing_entry.status = patch_entry.status;
        } else if merged.len() < af_protocol::session_todos::SESSION_TODO_MAX_ENTRIES {
            merged.push(patch_entry.clone());
        } else {
            return InitialSeedMerge::CapExceeded;
        }
    }
    let explicit_empty = merged.is_empty();
    InitialSeedMerge::Materialized(NormalizedTodoPlanChange {
        provider_item_id: change.provider_item_id.clone(),
        item_status: change.item_status,
        semantics: if explicit_empty {
            NormalizedTodoChangeSemantics::ExplicitClear
        } else {
            NormalizedTodoChangeSemantics::ReplaceComplete
        },
        entries: merged,
        remove_ids: Vec::new(),
        complete_input: true,
        confirmed: true,
        explicit_empty,
        truncated_count: 0,
        skipped_count: 0,
        malformed_count: 0,
        source_cursor: change.source_cursor.clone(),
    })
}

fn advance_source_cursor_on_db(
    db: &DeskDb,
    ctx: LiveTodoPlanPersistCtx<'_>,
    expected_settings_sha: &str,
    expected_decision: TodoTrackingDecision,
    expected_plan_revision: u64,
    incoming_cursor: &str,
) -> Result<bool, DbError> {
    let next_cursor = incoming_cursor.trim();
    if next_cursor.is_empty()
        || !is_valid_id(
            next_cursor,
            af_protocol::session_todos::SESSION_TODO_MAX_CURSOR_CHARS,
        )
    {
        return Ok(false);
    }
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction()?;
        if is_aborted(ctx) {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "live todo cursor update aborted".to_string(),
            });
        }
        let current_settings = read_settings_fail_closed_for_write(ctx.data_dir)?;
        if settings_fingerprint(&current_settings)? != expected_settings_sha {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "settings changed before live todo cursor update".to_string(),
            });
        }
        let current = af_desk_db::session_todos::get_session_on_conn(&tx, ctx.session_id)?;
        current.validate_wire_role()?;
        if resolve_session_todo_decision_on_conn(&tx, &current_settings, ctx.actor, &current)
            != expected_decision
        {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "session permission decision changed before live todo cursor update"
                    .to_string(),
            });
        }
        if !is_turn_running_and_estop_ok_on_conn(
            &tx,
            &current,
            ctx.turn_id,
            ctx.authorized_estop_epoch,
        )? {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "turn closed or emergency stop changed before live todo cursor update"
                    .to_string(),
            });
        }
        let row: Option<(i64, String, String, Option<String>)> = tx
            .query_row(
                "SELECT plan_revision, turn_id, attempt_id, source_cursor
                 FROM session_todo_plans
                 WHERE session_id = ?1 LIMIT 1",
                [ctx.session_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((rev, turn_id, attempt_id, stored_cursor)) = row else {
            return Ok(false);
        };
        if u64::try_from(rev).ok() != Some(expected_plan_revision) {
            return Ok(false);
        }
        if is_aborted(ctx) {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "live todo cursor update aborted".to_string(),
            });
        }
        if turn_id != ctx.turn_id || attempt_id != ctx.attempt_id {
            tx.execute(
                "UPDATE session_todo_plans
                 SET turn_id = ?2, attempt_id = ?3, tracking_mode = ?4, source_cursor = ?5
                 WHERE session_id = ?1",
                params![
                    ctx.session_id,
                    ctx.turn_id,
                    ctx.attempt_id,
                    expected_decision.mode.as_str(),
                    next_cursor
                ],
            )?;
            tx.commit()?;
            return Ok(true);
        }
        let advances = match stored_cursor.as_deref() {
            Some(_) => {
                compare_numeric_cursor(stored_cursor.as_deref(), Some(next_cursor))
                    == Some(std::cmp::Ordering::Greater)
            }
            None => true,
        };
        if !advances {
            return Ok(false);
        }
        tx.execute(
            "UPDATE session_todo_plans SET source_cursor = ?2 WHERE session_id = ?1",
            params![ctx.session_id, next_cursor],
        )?;
        tx.commit()?;
        Ok(true)
    })
}

pub(crate) fn is_turn_running_and_estop_ok_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    turn_id: &str,
    authorized_estop_epoch: i64,
) -> Result<bool, DbError> {
    let turn_status: Option<String> = conn
        .query_row(
            "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session.id, turn_id],
            |r| r.get(0),
        )
        .optional()?;
    if !matches!(turn_status.as_deref(), Some("running" | "starting")) {
        return Ok(false);
    }
    let estop_now = af_desk_db::write_bots::is_estop_on_conn(conn)?;
    if estop_now {
        return Ok(false);
    }
    if !session.is_af_bound() {
        let epoch_now = af_desk_db::write_bots::estop_epoch_on_conn(conn)?;
        if epoch_now != authorized_estop_epoch {
            return Ok(false);
        }
    }
    Ok(true)
}

fn entry_semantic_eq(a: &TodoPlanEntry, b: &TodoPlanEntry) -> bool {
    a.entry_id == b.entry_id
        && a.native_id == b.native_id
        && a.position == b.position
        && a.text == b.text
        && a.status == b.status
        && a.source == b.source
        && a.supersedes_id == b.supersedes_id
}

pub(crate) fn preserve_patch_positions(
    existing: Option<&SessionTodoState>,
    envelope: &mut TodoPlanChangeEnvelope,
) {
    if envelope.semantics != TodoPlanChangeSemantics::Patch {
        return;
    }
    let mut existing_positions: BTreeMap<&str, u32> = BTreeMap::new();
    let mut next_pos: u32 = 0;
    if let Some(prev) = existing {
        for entry in &prev.snapshot.entries {
            existing_positions.insert(entry.entry_id.as_str(), entry.position);
            next_pos = next_pos.max(entry.position.saturating_add(1));
        }
    }
    for entry in &mut envelope.entries {
        if let Some(&pos) = existing_positions.get(entry.entry_id.as_str()) {
            entry.position = pos;
        } else {
            entry.position = next_pos;
            next_pos = next_pos.saturating_add(1);
        }
    }
}

fn is_noop_envelope(
    existing: Option<&SessionTodoState>,
    envelope: &TodoPlanChangeEnvelope,
) -> bool {
    match envelope.semantics {
        TodoPlanChangeSemantics::Clear => {
            existing.is_some_and(|prev| !prev.snapshot.active && prev.snapshot.entries.is_empty())
        }
        TodoPlanChangeSemantics::ReplaceComplete => {
            let Some(prev) = existing else {
                return false;
            };
            let next_active = !envelope.entries.is_empty();
            if prev.snapshot.active != next_active
                || prev.snapshot.entries.len() != envelope.entries.len()
            {
                return false;
            }
            prev.snapshot
                .entries
                .iter()
                .zip(envelope.entries.iter())
                .all(|(a, b)| entry_semantic_eq(a, b))
        }
        TodoPlanChangeSemantics::Patch => {
            let Some(prev) = existing else {
                return envelope.entries.is_empty();
            };
            let prev_by_id: BTreeMap<&str, &TodoPlanEntry> = prev
                .snapshot
                .entries
                .iter()
                .map(|entry| (entry.entry_id.as_str(), entry))
                .collect();
            let mut next_ids: BTreeSet<&str> = prev_by_id.keys().copied().collect();
            for remove_id in &envelope.remove {
                if next_ids.remove(remove_id.as_str()) {
                    return false;
                }
            }
            for entry in &envelope.entries {
                match prev_by_id.get(entry.entry_id.as_str()) {
                    Some(prev_entry) if entry_semantic_eq(prev_entry, entry) => {}
                    _ => return false,
                }
                next_ids.insert(entry.entry_id.as_str());
            }
            prev.snapshot.active == !next_ids.is_empty()
        }
        TodoPlanChangeSemantics::Split => false,
    }
}

pub fn persist_live_todo_plan_change_on_db(
    db: &DeskDb,
    ctx: LiveTodoPlanPersistCtx<'_>,
    change: &NormalizedTodoPlanChange,
) -> LiveTodoPlanPersistOutcome {
    for _attempt in 0..2 {
        match persist_live_todo_plan_change_once(db, ctx, change, None, None) {
            LiveTodoPlanPersistOutcome::SkippedConflict => continue,
            other => return other,
        }
    }
    LiveTodoPlanPersistOutcome::SkippedConflict
}

fn persist_live_todo_plan_change_once(
    db: &DeskDb,
    ctx: LiveTodoPlanPersistCtx<'_>,
    change: &NormalizedTodoPlanChange,
    capability_override: Option<TodoTrackingCapability>,
    before_final_abort_check: Option<&dyn Fn()>,
) -> LiveTodoPlanPersistOutcome {
    if is_aborted(ctx) {
        return LiveTodoPlanPersistOutcome::SkippedAborted;
    }
    if !change.confirmed
        || matches!(
            change.semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        )
    {
        return LiveTodoPlanPersistOutcome::SkippedIncompleteOrUnconfirmed;
    }

    let settings = match read_settings_fail_closed_for_write(ctx.data_dir) {
        Ok(value) => value,
        Err(_) => return LiveTodoPlanPersistOutcome::SkippedDisabled,
    };
    let expected_settings_sha = match settings_fingerprint(&settings) {
        Ok(sha) => sha,
        Err(err) => return LiveTodoPlanPersistOutcome::Error(err),
    };
    let existing = match db.get_session_todos(ctx.session_id) {
        Ok(state) => state,
        Err(err) => return LiveTodoPlanPersistOutcome::Error(err),
    };
    if let Some(prev) = existing.as_ref()
        && is_same_turn_attempt(prev, ctx.turn_id, ctx.attempt_id)
        && compare_numeric_cursor(
            prev.source_cursor.as_deref(),
            change.source_cursor.as_deref(),
        ) == Some(std::cmp::Ordering::Less)
    {
        return LiveTodoPlanPersistOutcome::SkippedNoop;
    }

    let precheck = db.with_conn(|conn| {
        let read = conn.unchecked_transaction()?;
        let session = af_desk_db::session_todos::get_session_on_conn(&read, ctx.session_id)?;
        session.validate_wire_role()?;
        let decision = resolve_session_todo_decision_with_capability_on_conn(
            &read,
            &settings,
            ctx.actor,
            &session,
            capability_override,
        );
        let turn_and_estop_ok = is_turn_running_and_estop_ok_on_conn(
            &read,
            &session,
            ctx.turn_id,
            ctx.authorized_estop_epoch,
        )?;
        Ok((decision, turn_and_estop_ok))
    });
    let (expected_decision, turn_and_estop_ok) = match precheck {
        Ok(pair) => pair,
        Err(DbError::NotFound { .. }) => {
            return LiveTodoPlanPersistOutcome::SkippedStaleTurnOrEstop;
        }
        Err(err) => return LiveTodoPlanPersistOutcome::Error(err),
    };
    if expected_decision.mode != TodoTrackingMode::NativeStructuredPlanTool {
        return LiveTodoPlanPersistOutcome::SkippedDisabled;
    }
    if !turn_and_estop_ok {
        return LiveTodoPlanPersistOutcome::SkippedStaleTurnOrEstop;
    }

    let (plan_id, generation, base_revision) = match existing.as_ref() {
        Some(prev) if prev.snapshot.active => (
            prev.snapshot.plan_id.clone(),
            prev.snapshot.generation,
            prev.snapshot.plan_revision,
        ),
        Some(prev) => (
            prev.snapshot.plan_id.clone(),
            if matches!(
                change.semantics,
                NormalizedTodoChangeSemantics::ExplicitClear
            ) {
                prev.snapshot.generation
            } else {
                prev.snapshot.generation.saturating_add(1)
            },
            prev.snapshot.plan_revision,
        ),
        None => (bounded_todo_id("plan", ctx.root_thread_id), 1, 0),
    };

    let seeded_change = if existing.is_none() {
        match materialize_initial_patch_from_seed(change, ctx.seed_entries) {
            InitialSeedMerge::NotApplicable => None,
            InitialSeedMerge::Materialized(merged) => Some(merged),
            InitialSeedMerge::CapExceeded => {
                return LiveTodoPlanPersistOutcome::SkippedCapExceeded;
            }
        }
    } else {
        None
    };
    let effective_change = seeded_change.as_ref().unwrap_or(change);

    let op_raw = format!("{}:{}:{}", ctx.turn_id, ctx.attempt_id, ctx.op_seq);
    let operation_id = bounded_todo_id("live", &op_raw);
    let correlation_id = bounded_todo_id("turn", ctx.turn_id);
    let mut envelope = match effective_change.to_envelope(&TodoEnvelopeContext {
        session_id: ctx.session_id,
        root_thread_id: ctx.root_thread_id,
        turn_id: ctx.turn_id,
        attempt_id: ctx.attempt_id,
        generation,
        plan_id: &plan_id,
        source: TodoPlanSource::NativeTool,
        operation_id: &operation_id,
        base_revision,
        correlation_id: &correlation_id,
    }) {
        Ok(env) => env,
        Err(_) => return LiveTodoPlanPersistOutcome::SkippedIncompleteOrUnconfirmed,
    };
    preserve_patch_positions(existing.as_ref(), &mut envelope);
    if is_noop_envelope(existing.as_ref(), &envelope) {
        if let Some(prev) = existing.as_ref()
            && should_record_cursor_on_noop(
                prev,
                ctx.turn_id,
                ctx.attempt_id,
                envelope.source_cursor.as_deref(),
            )
            && let Some(next_cursor) = envelope.source_cursor.as_deref()
        {
            match advance_source_cursor_on_db(
                db,
                ctx,
                &expected_settings_sha,
                expected_decision,
                prev.snapshot.plan_revision,
                next_cursor,
            ) {
                Ok(_) => {}
                Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    ..
                }) => {
                    return if is_aborted(ctx) {
                        LiveTodoPlanPersistOutcome::SkippedAborted
                    } else {
                        LiveTodoPlanPersistOutcome::SkippedStaleTurnOrEstop
                    };
                }
                Err(err) => return LiveTodoPlanPersistOutcome::Error(err),
            }
        }
        return LiveTodoPlanPersistOutcome::SkippedNoop;
    }

    match db.apply_session_todo_change_with_recheck(
        &envelope,
        expected_decision.mode,
        |tx, current| {
            if is_aborted(ctx) {
                return Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    message: "live todo write aborted before commit".to_string(),
                });
            }
            let current_settings = read_settings_fail_closed_for_write(ctx.data_dir)?;
            let current_sha = settings_fingerprint(&current_settings)?;
            if current_sha != expected_settings_sha {
                return Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    message: "settings changed before live todo write".to_string(),
                });
            }
            let current_decision = resolve_session_todo_decision_with_capability_on_conn(
                tx,
                &current_settings,
                ctx.actor,
                current,
                capability_override,
            );
            if current_decision != expected_decision {
                return Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    message: "session permission decision changed before live todo write"
                        .to_string(),
                });
            }
            if !is_turn_running_and_estop_ok_on_conn(
                tx,
                current,
                ctx.turn_id,
                ctx.authorized_estop_epoch,
            )? {
                return Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    message: "turn closed or emergency stop changed before live todo write"
                        .to_string(),
                });
            }
            if let Some(hook) = before_final_abort_check {
                hook();
            }
            if is_aborted(ctx) {
                return Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    message: "live todo write aborted before commit".to_string(),
                });
            }
            Ok(())
        },
    ) {
        Ok(outcome) => LiveTodoPlanPersistOutcome::Persisted(Box::new(outcome)),
        Err(DbError::Conflict {
            code: ERR_TODO_SESSION_ARCHIVED | ERR_TODO_PERMISSION_CHANGED,
            ..
        })
        | Err(DbError::NotFound { .. }) => {
            if is_aborted(ctx) {
                LiveTodoPlanPersistOutcome::SkippedAborted
            } else {
                LiveTodoPlanPersistOutcome::SkippedStaleTurnOrEstop
            }
        }
        Err(DbError::Conflict {
            code:
                ERR_TODO_REVISION_CONFLICT
                | ERR_TODO_SINGLE_WRITER_CONFLICT
                | ERR_TODO_IDEMPOTENCY_MISMATCH,
            ..
        }) => LiveTodoPlanPersistOutcome::SkippedConflict,
        Err(DbError::Forbidden {
            code: ERR_TODO_WRITE_DISABLED,
            ..
        }) => LiveTodoPlanPersistOutcome::SkippedDisabled,
        Err(err) => LiveTodoPlanPersistOutcome::Error(err),
    }
}

fn apply_todo_write_on_db_with_hook<F>(
    db: &DeskDb,
    data_dir: &Path,
    actor: &str,
    sid: &str,
    envelope: &TodoPlanChangeEnvelope,
    before_write_tx: F,
) -> Result<TodoPlanApplyOutcome, DbError>
where
    F: FnOnce(),
{
    let settings = read_settings_fail_closed_for_write(data_dir)?;
    let expected_settings_sha = settings_fingerprint(&settings)?;
    let expected_decision = db.with_conn(|conn| {
        let read = conn.unchecked_transaction()?;
        let session = af_desk_db::session_todos::get_session_on_conn(&read, sid)?;
        session.validate_wire_role()?;
        Ok(resolve_session_todo_decision_on_conn(
            &read, &settings, actor, &session,
        ))
    })?;
    if !decision_allows_todo_writes(expected_decision) {
        return Err(DbError::Forbidden {
            code: ERR_TODO_WRITE_DISABLED,
            message: format!(
                "todo writes are not allowed in {} mode ({})",
                expected_decision.mode.as_str(),
                expected_decision.reason.as_str()
            ),
        });
    }
    before_write_tx();
    db.apply_session_todo_change_with_recheck(envelope, expected_decision.mode, |tx, current| {
        let current_settings = read_settings_fail_closed_for_write(data_dir)?;
        let current_sha = settings_fingerprint(&current_settings)?;
        if current_sha != expected_settings_sha {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "settings changed before todo write".to_string(),
            });
        }
        let current_decision =
            resolve_session_todo_decision_on_conn(tx, &current_settings, actor, current);
        if current_decision != expected_decision {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "session permission decision changed before todo write".to_string(),
            });
        }
        Ok(())
    })
}

fn head_empty_response(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    *resp.body_mut() = Full::new(Bytes::new());
    resp
}

pub async fn handle_session_todos_route(
    method: &Method,
    sid: String,
    action: &str,
    ctx: &RouteRequest<'_>,
) -> Option<Response<Full<Bytes>>> {
    if action == "todos" {
        if !is_valid_todo_route_sid(&sid) {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_session_id",
                "Invalid session ID path parameter",
            ));
        }
        if matches!(*method, Method::GET | Method::HEAD) {
            let sid_read = sid.clone();
            let data_dir = ctx.data_dir.to_path_buf();
            let actor = ctx.actor.to_string();
            let res = run_db(ctx.db, move |db| {
                let settings = read_settings_fail_closed_for_read(&data_dir)?;
                db.read_session_todos_with_conn(&sid_read, |conn, session| {
                    ensure_todo_read_allowed_on_conn(conn, &settings, &actor, session)
                })
            })
            .await;
            let resp = match res {
                Ok(state) => {
                    let mut payload = state_fields(state.as_ref());
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("sessionId".to_string(), Value::String(sid));
                        obj.insert(
                            "completionAuthority".to_string(),
                            Value::String(SESSION_TODO_COMPLETION_AUTHORITY.to_string()),
                        );
                        obj.insert("isRunDoneTruth".to_string(), Value::Bool(false));
                    }
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => ctx.db_error(err),
            };
            return Some(if *method == Method::HEAD {
                head_empty_response(resp)
            } else {
                resp
            });
        }
        if *method == Method::PUT {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let req: ApplySessionTodoRequest = match serde_json::from_value(body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_todo_payload",
                        &err.to_string(),
                    ));
                }
            };
            if req.envelope.session_id != sid {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    ERR_TODO_SESSION_SCOPE_MISMATCH,
                    "envelope.sessionId must match the session ID in the URL path",
                ));
            }
            let sid_write = sid.clone();
            let data_dir = ctx.data_dir.to_path_buf();
            let actor = ctx.actor.to_string();
            let res = run_db(ctx.db, move |db| {
                apply_todo_write_on_db_with_hook(
                    db,
                    &data_dir,
                    &actor,
                    &sid_write,
                    &req.envelope,
                    || {},
                )
            })
            .await;
            if let Ok(ref outcome) = res
                && !outcome.deduplicated
            {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            return Some(match res {
                Ok(outcome) => {
                    let status =
                        if !outcome.deduplicated && outcome.state.snapshot.plan_revision == 1 {
                            StatusCode::CREATED
                        } else {
                            StatusCode::OK
                        };
                    let mut payload = state_fields(Some(&outcome.state));
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("sessionId".to_string(), Value::String(sid));
                        obj.insert("changed".to_string(), Value::Bool(outcome.changed));
                        obj.insert(
                            "deduplicated".to_string(),
                            Value::Bool(outcome.deduplicated),
                        );
                        obj.insert("assignedIds".to_string(), json!(outcome.assigned_ids));
                        obj.insert("activeCount".to_string(), json!(outcome.active_count));
                        obj.insert("seq".to_string(), json!(outcome.state.snapshot.last_seq));
                        obj.insert(
                            "completionAuthority".to_string(),
                            Value::String(SESSION_TODO_COMPLETION_AUTHORITY.to_string()),
                        );
                        obj.insert("isRunDoneTruth".to_string(), Value::Bool(false));
                    }
                    json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => ctx.db_error(err),
            });
        }
        return None;
    }

    if action == "todos/history" && matches!(*method, Method::GET | Method::HEAD) {
        if !is_valid_todo_route_sid(&sid) {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_session_id",
                "Invalid session ID path parameter",
            ));
        }
        let plan_id = match parse_plan_id_query(ctx.raw_query) {
            Ok(id) => id,
            Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_query", msg)),
        };
        let limit = match parse_history_limit_query(ctx.raw_query) {
            Ok(val) => val,
            Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_query", msg)),
        };
        let sid_read = sid.clone();
        let pid_query = plan_id.clone();
        let data_dir = ctx.data_dir.to_path_buf();
        let actor = ctx.actor.to_string();
        let res = run_db(ctx.db, move |db| {
            let settings = read_settings_fail_closed_for_read(&data_dir)?;
            db.read_session_todo_history_with_conn(
                &sid_read,
                pid_query.as_deref(),
                limit,
                |conn, session| ensure_todo_read_allowed_on_conn(conn, &settings, &actor, session),
            )
        })
        .await;
        let resp = match res {
            Ok(history) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "sessionId": sid,
                    "planId": plan_id,
                    "limit": limit,
                    "history": history,
                    "completionAuthority": SESSION_TODO_COMPLETION_AUTHORITY,
                    "isRunDoneTruth": false,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => ctx.db_error(err),
        };
        return Some(if *method == Method::HEAD {
            head_empty_response(resp)
        } else {
            resp
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use af_protocol::session_todos::{
        TodoCaptureKind, TodoNativeAvailability, TodoTrackingMode, TodoTrackingReason,
    };
    use serde_json::json;

    use crate::providers::BotRouting;

    use super::*;

    fn standard_facts() -> TodoDecisionFacts<'static> {
        TodoDecisionFacts {
            archived: false,
            actor: "desktop_owner:local-human",
            base_profile: ToolProfile::WriteWorker,
            policy: TurnPermissionPolicy::WorkspaceAutoEdit,
            unattended_non_full: false,
            is_work_task: false,
            is_read_only_chat: false,
            is_role_or_bot: false,
            plan_mode: false,
            host_harness_disabled: false,
        }
    }

    #[test]
    fn resolve_decision_enforces_host_harness_disabled_only_for_fallback() {
        let fallback_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Unavailable,
            capture_kind: TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let enabled = resolve_decision_from_facts(&fallback_cap, &standard_facts());
        assert_eq!(enabled.mode, TodoTrackingMode::FallbackMcpTodoTool);

        let disabled = resolve_decision_from_facts(
            &fallback_cap,
            &TodoDecisionFacts {
                host_harness_disabled: true,
                ..standard_facts()
            },
        );
        assert_eq!(disabled.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(disabled.reason, TodoTrackingReason::HostHarnessDisabled);

        let no_mcp_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Unavailable,
            capture_kind: TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: false,
        };
        let no_mcp_decision = resolve_decision_from_facts(&no_mcp_cap, &standard_facts());
        assert_eq!(no_mcp_decision.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(no_mcp_decision.reason, TodoTrackingReason::McpUnavailable);

        let native_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Available,
            capture_kind: TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let native_with_b_off = resolve_decision_from_facts(
            &native_cap,
            &TodoDecisionFacts {
                host_harness_disabled: true,
                ..standard_facts()
            },
        );
        assert_eq!(
            native_with_b_off.mode,
            TodoTrackingMode::NativeStructuredPlanTool
        );

        for provider in SupportedProvider::ALL {
            let caps = provider.descriptor().capabilities;
            let expected_scoped = matches!(caps.room_routing, BotRouting::DeskMcpTools)
                || matches!(caps.bot_routing, BotRouting::DeskMcpTools)
                || provider.supports_session_work_tools_mcp();
            assert_eq!(
                todo_tracking_capability_for_provider(provider.id()).scoped_mcp,
                expected_scoped,
                "{}",
                provider.id()
            );
        }

        let unknown_cap = todo_tracking_capability_for_provider("unregistered-provider-xyz");
        let unknown_decision = resolve_decision_from_facts(&unknown_cap, &standard_facts());
        assert_eq!(unknown_decision.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(
            unknown_decision.reason,
            TodoTrackingReason::UnknownCapabilityFailClosed
        );
        assert_eq!(
            todo_tracking_capability_for_provider(SupportedProvider::Claude.id()),
            TodoTrackingCapability {
                native_availability: TodoNativeAvailability::Available,
                capture_kind: TodoCaptureKind::Delta,
                can_disable_native: false,
                scoped_mcp: true,
            }
        );
        assert_eq!(
            todo_tracking_capability_for_provider(SupportedProvider::Codex.id()),
            TodoTrackingCapability {
                native_availability: TodoNativeAvailability::Available,
                capture_kind: TodoCaptureKind::Snapshot,
                can_disable_native: false,
                scoped_mcp: true,
            }
        );
        assert_eq!(
            todo_tracking_capability_for_provider(SupportedProvider::Agy.id()),
            TodoTrackingCapability {
                native_availability: TodoNativeAvailability::Available,
                capture_kind: TodoCaptureKind::Snapshot,
                can_disable_native: false,
                scoped_mcp: true,
            }
        );
    }

    #[cfg(feature = "synthetic-provider")]
    #[test]
    fn synthetic_provider_reports_non_mcp_scoped_capability() {
        for provider in [
            SupportedProvider::Synthetic,
            SupportedProvider::SyntheticLocal,
        ] {
            let cap = todo_tracking_capability_for_provider(provider.id());
            assert!(!cap.scoped_mcp, "{}", provider.id());
            let decision = resolve_decision_from_facts(&cap, &standard_facts());
            assert_eq!(decision.mode, TodoTrackingMode::ObserveOnly);
            assert_eq!(decision.reason, TodoTrackingReason::McpUnavailable);
        }
    }

    #[test]
    fn resolve_decision_denies_mobile_readonly_on_blocked_sessions_and_allows_normal() {
        let cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Available,
            capture_kind: TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        };

        let ro_normal = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                ..standard_facts()
            },
        );
        assert_eq!(ro_normal.mode, TodoTrackingMode::Disabled);
        assert!(ro_normal.allows_read_updates);

        let ro_archived = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                archived: true,
                actor: "mobile:readonly:dev-1",
                ..standard_facts()
            },
        );
        assert_eq!(ro_archived.mode, TodoTrackingMode::Disabled);
        assert!(!ro_archived.allows_read_updates);

        let ro_no_tools = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                base_profile: ToolProfile::NoTools,
                ..standard_facts()
            },
        );
        assert_eq!(ro_no_tools.mode, TodoTrackingMode::Disabled);
        assert!(!ro_no_tools.allows_read_updates);

        let ro_unattended = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                policy: TurnPermissionPolicy::UnattendedReject,
                unattended_non_full: true,
                ..standard_facts()
            },
        );
        assert_eq!(ro_unattended.mode, TodoTrackingMode::Disabled);
        assert!(!ro_unattended.allows_read_updates);

        let ro_unattended_flag_only = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                unattended_non_full: true,
                ..standard_facts()
            },
        );
        assert_eq!(ro_unattended_flag_only.mode, TodoTrackingMode::Disabled);
        assert!(!ro_unattended_flag_only.allows_read_updates);

        let wt = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                is_work_task: true,
                ..standard_facts()
            },
        );
        assert_eq!(wt.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(wt.reason, TodoTrackingReason::WorkTaskScopeClosed);

        let bot = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                policy: TurnPermissionPolicy::FullBypass,
                is_role_or_bot: true,
                ..standard_facts()
            },
        );
        assert_eq!(bot.mode, TodoTrackingMode::ObserveOnly);
    }

    #[test]
    fn is_non_user_started_by_fails_closed_on_malformed_inputs() {
        assert!(is_non_user_started_by(&json!({
            "kind": "automation",
            "botId": "b1"
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": "user",
            "botId": "b1"
        })));
        assert!(is_non_user_started_by(&json!({ "kind": 123 })));
        assert!(is_non_user_started_by(&json!({ "kind": true })));
        assert!(is_non_user_started_by(&json!({ "type": 456 })));
        assert!(is_non_user_started_by(&json!({
            "kind": null,
            "type": "automation"
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": null,
            "type": 123
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": "user",
            "type": 123
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": "user",
            "type": "automation"
        })));
        assert!(is_non_user_started_by(&json!([1, 2])));
        assert!(is_non_user_started_by(&json!(true)));
        assert!(is_non_user_started_by(&json!(42)));
        assert!(!is_non_user_started_by(&json!({ "kind": "user" })));
        assert!(!is_non_user_started_by(&json!({ "kind": null })));
        assert!(!is_non_user_started_by(&json!({
            "kind": null,
            "type": null
        })));
        assert!(!is_non_user_started_by(&json!(null)));
    }

    #[test]
    fn session_allows_todo_reads_blocks_bot_id_started_by_on_non_full_and_plan_mode() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-unit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");

        let seed = |sid: &str, autonomy: &str, plan_mode: bool| {
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO sessions
                         (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                          plan_mode, status, cwd, created_at, updated_at)
                     VALUES (?1, 'worker', ?2, 'todo policy test', ?3, 'write',
                             'claude', ?4, ?5, 'idle', '/tmp/todo-test',
                             '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                    af_desk_db::rusqlite::params![
                        sid,
                        r#"{"kind":"user","botId":"b1"}"#,
                        format!("wk-{sid}"),
                        autonomy,
                        i64::from(plan_mode),
                    ],
                )?;
                Ok(())
            })
            .expect("seed session");
        };

        seed("s-bot-std", "standard", false);
        seed("s-bot-full-plan", "full", true);
        let s_std = db.get_session("s-bot-std").expect("std session");
        let s_plan = db.get_session("s-bot-full-plan").expect("plan session");

        for actor in ["desktop_owner:local-human", "mobile:readonly:dev-1"] {
            assert!(
                !session_allows_todo_reads(&db, &data_dir, actor, &s_std),
                "expected deny for {actor} on non-full botId session"
            );
            assert!(
                !session_allows_todo_reads(&db, &data_dir, actor, &s_plan),
                "expected deny for {actor} on full+plan_mode botId session"
            );
        }

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn query_validators_and_sid_guard_reject_invalid_inputs() {
        assert!(parse_plan_id_query(Some("planId=bad%E2%80%AEid")).is_err());
        assert!(parse_plan_id_query(Some("planId=bad%E2%80%8Bid")).is_err());
        assert_eq!(
            parse_plan_id_query(Some("planId=plan-1")),
            Ok(Some("plan-1".to_string()))
        );
        assert_eq!(
            parse_history_limit_query(None),
            Ok(SESSION_TODO_HISTORY_DEFAULT_LIMIT)
        );
        assert!(parse_history_limit_query(Some("limit=0")).is_err());
        assert!(parse_history_limit_query(Some("limit=abc")).is_err());
        assert_eq!(
            parse_history_limit_query(Some("limit=9999")),
            Ok(SESSION_TODO_HISTORY_MAX_LIMIT)
        );
        assert!(is_valid_todo_route_sid("sess-1"));
        for bad in [
            ".", "..", "a%2fb", "a%252fb", "a%2eb", "a%5cb", "a%3fb", "a%23b", "a?b", "a#b",
            "a%20b", "a/b", "",
        ] {
            assert!(!is_valid_todo_route_sid(bad), "{bad}");
        }
    }

    #[test]
    fn corrupt_settings_json_fails_closed_for_reads_and_writes() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-badset-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        std::fs::write(data_dir.join("settings.json"), "{corrupt-json").expect("write bad json");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                      plan_mode, status, cwd, created_at, updated_at)
                 VALUES ('s-badset', 'worker', '{\"kind\":\"user\"}', 'test', 'wk-badset',
                         'write', 'claude', 'full', 0, 'idle', '/tmp/todo-test',
                         '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed session");
        let session = db.get_session("s-badset").expect("get session");
        assert!(!session_allows_todo_reads(
            &db,
            &data_dir,
            "desktop_owner:local-human",
            &session
        ));
        assert!(!session_allows_todo_reads(
            &db,
            &data_dir,
            "mobile:readonly:dev-1",
            &session
        ));
        assert!(matches!(
            read_settings_fail_closed_for_read(&data_dir),
            Err(DbError::Forbidden {
                code: ERR_TODO_READ_DISABLED,
                ..
            })
        ));
        assert!(matches!(
            read_settings_fail_closed_for_write(&data_dir),
            Err(DbError::Forbidden {
                code: ERR_TODO_WRITE_DISABLED,
                ..
            })
        ));
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    fn test_todo_envelope(session_id: &str, op_id: &str) -> TodoPlanChangeEnvelope {
        serde_json::from_value(json!({
            "sessionId": session_id,
            "rootThreadId": format!("thr-{session_id}"),
            "turnId": "turn-1",
            "attemptId": "att-1",
            "generation": 1,
            "planId": "plan-1",
            "source": "native_tool",
            "operationId": op_id,
            "baseRevision": 0,
            "semantics": "replace_complete",
            "entries": [{
                "entryId": "e1",
                "position": 0,
                "entryRevision": 1,
                "text": "Verify write guard",
                "status": "pending",
                "source": "native_tool"
            }],
            "remove": [],
            "completeInput": true,
            "confirmed": true,
            "correlationId": format!("corr-{op_id}")
        }))
        .expect("envelope")
    }

    #[test]
    fn real_settings_json_owner_cap_flip_rejects_write_with_permission_changed() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-capflip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        std::fs::write(
            data_dir.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "full" } }).to_string(),
        )
        .expect("write initial settings");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                      plan_mode, status, cwd, created_at, updated_at)
                 VALUES ('s-capflip', 'worker', '{\"kind\":\"user\"}', 'test', 'wk-capflip',
                         'write', 'claude', 'full', 0, 'idle', '/tmp/todo-test',
                         '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed session");

        let env = test_todo_envelope("s-capflip", "op-capflip-1");
        let err = apply_todo_write_on_db_with_hook(
            &db,
            &data_dir,
            "desktop_owner:local-human",
            "s-capflip",
            &env,
            || {
                std::fs::write(
                    data_dir.join("settings.json"),
                    json!({ "autonomy": { "ownerCap": "read_only" } }).to_string(),
                )
                .expect("downgrade ownerCap");
            },
        )
        .expect_err("ownerCap flip must reject with todo_permission_changed");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                ..
            }
        ));
        let count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM session_todos WHERE session_id = 's-capflip'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count");
        assert_eq!(count, 0);
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn deep_parent_and_fork_chain_recheck_rejects_distant_ancestor_change() {
        for ancestor in ["p-6", "f-6"] {
            let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db");
            let data_dir = std::env::temp_dir().join(format!(
                "af-session-todos-deep-{ancestor}-{}",
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&data_dir).expect("create temp data dir");

            db.with_conn(|conn| {
                let insert =
                    |id: &str, parent: Option<&str>, fork: Option<&str>, start_meta: &str| {
                        conn.execute(
                            "INSERT INTO sessions
                             (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                              plan_mode, status, cwd, parent_session_id, forked_from, start_meta,
                              created_at, updated_at)
                         VALUES (?1, 'worker', '{\"kind\":\"user\"}', 'test', ?2,
                                 'write', 'claude', 'full', 0, 'idle', '/tmp/todo-test',
                                 ?3, ?4, ?5, '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                            params![id, format!("wk-{id}"), parent, fork, start_meta],
                        )
                    };
                insert("p-6", None, None, "{}")?;
                for (child, parent) in [
                    ("p-5", "p-6"),
                    ("p-4", "p-5"),
                    ("p-3", "p-4"),
                    ("p-2", "p-3"),
                    ("p-1", "p-2"),
                ] {
                    insert(child, Some(parent), None, "{}")?;
                }
                insert("f-6", None, None, "{}")?;
                for (child, fork) in [
                    ("f-5", "f-6"),
                    ("f-4", "f-5"),
                    ("f-3", "f-4"),
                    ("f-2", "f-3"),
                    ("f-1", "f-2"),
                ] {
                    insert(
                        child,
                        Some(fork),
                        Some(&json!({ "sessionId": fork }).to_string()),
                        r#"{"elevationGrant":"absent"}"#,
                    )?;
                }
                insert(
                    "s-deep",
                    Some("p-1"),
                    Some(&json!({ "sessionId": "f-1" }).to_string()),
                    r#"{"elevationGrant":"absent"}"#,
                )?;
                Ok(())
            })
            .expect("seed 13-node parent+fork graph");

            let env = test_todo_envelope("s-deep", "op-deep-1");
            let err = apply_todo_write_on_db_with_hook(
                &db,
                &data_dir,
                "desktop_owner:local-human",
                "s-deep",
                &env,
                || {
                    db.with_conn(|conn| {
                        conn.execute(
                            "UPDATE sessions SET autonomy = 'read_only', plan_mode = 1 WHERE id = ?1",
                            [ancestor],
                        )?;
                        Ok(())
                    })
                    .expect("downgrade distant ancestor");
                },
            )
            .expect_err("distant ancestor change past combined 8 nodes must reject");
            assert!(
                matches!(
                    err,
                    DbError::Conflict {
                        code: ERR_TODO_PERMISSION_CHANGED,
                        ..
                    }
                ),
                "ancestor={ancestor}: {err:?}"
            );
            let count: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM session_todos WHERE session_id = 's-deep'",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .expect("count");
            assert_eq!(count, 0, "ancestor={ancestor}");
            let _ = std::fs::remove_dir_all(&data_dir);
        }
    }

    #[test]
    fn deleted_parent_session_does_not_force_live_fork_to_readonly() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-delpar-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                      plan_mode, status, cwd, created_at, updated_at, deleted_at)
                 VALUES ('s-del-parent', 'worker', '{\"kind\":\"user\"}', 'test', 'wk-dp',
                         'write', 'claude', 'full', 0, 'idle', '/tmp/todo-test',
                         '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z', '2026-12-26T01:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                      plan_mode, status, cwd, parent_session_id, forked_from, start_meta,
                      created_at, updated_at)
                 VALUES ('s-live-fork', 'worker', '{\"kind\":\"user\"}', 'test', 'wk-lf',
                         'write', 'claude', 'full', 0, 'idle', '/tmp/todo-test',
                         's-del-parent', ?1, ?2,
                         '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                params![
                    json!({ "sessionId": "s-del-parent" }).to_string(),
                    r#"{"elevationGrant":"absent"}"#,
                ],
            )?;
            Ok(())
        })
        .expect("seed deleted parent and live fork");

        assert!(matches!(
            db.get_session("s-del-parent"),
            Err(DbError::NotFound {
                code: "session_not_found",
                ..
            })
        ));
        let env = test_todo_envelope("s-live-fork", "op-live-fork-1");
        let outcome = apply_todo_write_on_db_with_hook(
            &db,
            &data_dir,
            "desktop_owner:local-human",
            "s-live-fork",
            &env,
            || {},
        )
        .expect("live fork with deleted full parent must stay writable");
        assert_eq!(
            outcome.state.tracking_mode,
            TodoTrackingMode::NativeStructuredPlanTool
        );
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    fn seed_live_session_and_turn(
        db: &DeskDb,
        sid: &str,
        provider: &str,
        turn_id: &str,
        turn_status: &str,
    ) {
        let tid = format!("thr-{sid}");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                      plan_mode, status, cwd, created_at, updated_at)
                 VALUES (?1, 'worker', '{\"kind\":\"user\"}', 'live todo test', ?2,
                         'write', ?3, 'full', 0, 'idle', '/tmp/todo-live',
                         '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                params![sid, format!("wk-{sid}"), provider],
            )?;
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at)
                 VALUES (?1, ?2, '2026-12-26T00:00:00Z')",
                params![sid, tid],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, kind, status, started_at)
                 VALUES (?1, ?2, ?3, 'messages', ?4, '2026-12-26T00:00:00Z')",
                params![sid, turn_id, tid, turn_status],
            )?;
            Ok(())
        })
        .expect("seed live session and turn");
    }

    fn sample_change(
        semantics: crate::providers::live_progress::NormalizedTodoChangeSemantics,
        entries: Vec<crate::providers::live_progress::NormalizedTodoEntry>,
        remove_ids: Vec<String>,
        complete_input: bool,
        confirmed: bool,
        source_cursor: Option<&str>,
    ) -> NormalizedTodoPlanChange {
        let explicit_empty = semantics == NormalizedTodoChangeSemantics::ExplicitClear;
        NormalizedTodoPlanChange {
            provider_item_id: None,
            item_status: crate::providers::live_progress::NormalizedItemStatus::InProgress,
            semantics,
            entries,
            remove_ids,
            complete_input,
            confirmed,
            explicit_empty,
            truncated_count: 0,
            skipped_count: 0,
            malformed_count: usize::from(
                !complete_input && semantics == NormalizedTodoChangeSemantics::IncompleteSnapshot,
            ),
            source_cursor: source_cursor.map(ToString::to_string),
        }
    }

    #[test]
    fn live_todo_persist_handles_replace_patch_clear_dedup_cursor_and_preserves_work_items() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-live-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-live", "claude", "turn-1", "running");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO session_work_items
                     (id, session_id, project_id, origin_turn_seq, title, assignee,
                      depends_on_json, verbatim_constraint, status, evidence_ref,
                      revision, created_at, updated_at)
                 VALUES ('wi-keep', 's-live', NULL, 1, 'User checklist row', NULL,
                         '[]', 'Do not overwrite', 'open', NULL,
                         1, '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed user work item");

        let epoch = db.get_estop_epoch().expect("estop epoch");
        let ctx = |op_seq: u64| LiveTodoPlanPersistCtx {
            data_dir: &data_dir,
            actor: LIVE_SESSION_TODO_ACTOR,
            session_id: "s-live",
            root_thread_id: "thr-s-live",
            turn_id: "turn-1",
            attempt_id: "att-1",
            authorized_estop_epoch: epoch,
            op_seq,
            seed_entries: &[],
            aborted: None,
        };

        let first = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![
                NormalizedTodoEntry {
                    id: Some("a".to_string()),
                    text: "Inspect code".to_string(),
                    status: NormalizedTodoStatus::Completed,
                },
                NormalizedTodoEntry {
                    id: Some("b".to_string()),
                    text: "Fix bug".to_string(),
                    status: NormalizedTodoStatus::InProgress,
                },
            ],
            Vec::new(),
            true,
            true,
            Some("10"),
        );
        let out1 = persist_live_todo_plan_change_on_db(&db, ctx(1), &first);
        assert!(
            matches!(out1, LiveTodoPlanPersistOutcome::Persisted(ref o) if o.state.snapshot.plan_revision == 1 && !o.deduplicated)
        );

        let dup = persist_live_todo_plan_change_on_db(&db, ctx(2), &first);
        assert!(matches!(dup, LiveTodoPlanPersistOutcome::SkippedNoop));

        let stale_cursor = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("a".to_string()),
                text: "Stale overwrite".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            true,
            true,
            Some("9"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx(3), &stale_cursor),
            LiveTodoPlanPersistOutcome::SkippedNoop
        ));

        let incomplete = sample_change(
            NormalizedTodoChangeSemantics::IncompleteSnapshot,
            vec![],
            Vec::new(),
            false,
            true,
            Some("11"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx(4), &incomplete),
            LiveTodoPlanPersistOutcome::SkippedIncompleteOrUnconfirmed
        ));

        let unconfirmed = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![],
            Vec::new(),
            true,
            false,
            Some("12"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx(5), &unconfirmed),
            LiveTodoPlanPersistOutcome::SkippedIncompleteOrUnconfirmed
        ));

        let patch = sample_change(
            NormalizedTodoChangeSemantics::PatchById,
            vec![NormalizedTodoEntry {
                id: Some("b".to_string()),
                text: "Fix bug".to_string(),
                status: NormalizedTodoStatus::Completed,
            }],
            Vec::new(),
            false,
            true,
            Some("13"),
        );
        let out2 = persist_live_todo_plan_change_on_db(&db, ctx(6), &patch);
        match out2 {
            LiveTodoPlanPersistOutcome::Persisted(o) => {
                assert_eq!(o.state.snapshot.plan_revision, 2);
                assert_eq!(o.state.snapshot.entries.len(), 2);
                assert_eq!(o.state.snapshot.entries[0].entry_id, "a");
                assert_eq!(o.state.snapshot.entries[0].position, 0);
                assert_eq!(o.state.snapshot.entries[1].entry_id, "b");
                assert_eq!(o.state.snapshot.entries[1].position, 1);
                assert_eq!(
                    o.state.snapshot.entries[1].status,
                    af_protocol::session_todos::TodoStepStatus::Completed
                );
            }
            other => panic!("expected persisted patch, got {other:?}"),
        }

        let clear = sample_change(
            NormalizedTodoChangeSemantics::ExplicitClear,
            Vec::new(),
            Vec::new(),
            true,
            true,
            Some("14"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx(7), &clear),
            LiveTodoPlanPersistOutcome::Persisted(ref o) if o.state.snapshot.plan_revision == 3 && !o.state.snapshot.active && o.state.snapshot.entries.is_empty()
        ));
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx(8), &clear),
            LiveTodoPlanPersistOutcome::SkippedNoop
        ));

        let (wi_title, wi_status, wi_rev, ev_count): (String, String, i64, i64) = db
            .with_conn(|conn| {
                let wi = conn.query_row(
                    "SELECT title, status, revision FROM session_work_items WHERE session_id = 's-live' AND id = 'wi-keep'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                let cnt: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id = 's-live' AND type = 'session.todo_plan.changed'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((wi.0, wi.1, wi.2, cnt))
            })
            .expect("verify work item and event count");
        assert_eq!(wi_title, "User checklist row");
        assert_eq!(wi_status, "open");
        assert_eq!(wi_rev, 1);
        assert_eq!(ev_count, 3);

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn live_todo_persist_blocks_archived_estop_stale_turn_and_unknown_provider() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-guard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");

        seed_live_session_and_turn(&db, "s-stale", "claude", "turn-done", "completed");
        seed_live_session_and_turn(&db, "s-arch", "claude", "turn-arch", "running");
        seed_live_session_and_turn(&db, "s-estop", "claude", "turn-estop", "running");
        seed_live_session_and_turn(&db, "s-epoch", "claude", "turn-epoch", "running");
        seed_live_session_and_turn(
            &db,
            "s-unk",
            "unregistered-future-cli",
            "turn-unk",
            "running",
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET archived_at = '2026-12-26T01:00:00Z' WHERE id = 's-arch'",
                [],
            )?;
            Ok(())
        })
        .expect("archive session");

        let epoch = db.get_estop_epoch().expect("initial estop epoch");
        let change = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("x1".to_string()),
                text: "Should be blocked".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            true,
            true,
            None,
        );

        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                LiveTodoPlanPersistCtx {
                    data_dir: &data_dir,
                    actor: LIVE_SESSION_TODO_ACTOR,
                    session_id: "s-stale",
                    root_thread_id: "thr-s-stale",
                    turn_id: "turn-done",
                    attempt_id: "att-1",
                    authorized_estop_epoch: epoch,
                    op_seq: 1,
                    seed_entries: &[],
                    aborted: None,
                },
                &change,
            ),
            LiveTodoPlanPersistOutcome::SkippedStaleTurnOrEstop
        ));
        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                LiveTodoPlanPersistCtx {
                    data_dir: &data_dir,
                    actor: LIVE_SESSION_TODO_ACTOR,
                    session_id: "s-arch",
                    root_thread_id: "thr-s-arch",
                    turn_id: "turn-arch",
                    attempt_id: "att-1",
                    authorized_estop_epoch: epoch,
                    op_seq: 1,
                    seed_entries: &[],
                    aborted: None,
                },
                &change,
            ),
            LiveTodoPlanPersistOutcome::SkippedDisabled
        ));
        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                LiveTodoPlanPersistCtx {
                    data_dir: &data_dir,
                    actor: LIVE_SESSION_TODO_ACTOR,
                    session_id: "s-epoch",
                    root_thread_id: "thr-s-epoch",
                    turn_id: "turn-epoch",
                    attempt_id: "att-1",
                    authorized_estop_epoch: epoch + 1,
                    op_seq: 1,
                    seed_entries: &[],
                    aborted: None,
                },
                &change,
            ),
            LiveTodoPlanPersistOutcome::SkippedStaleTurnOrEstop
        ));
        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                LiveTodoPlanPersistCtx {
                    data_dir: &data_dir,
                    actor: LIVE_SESSION_TODO_ACTOR,
                    session_id: "s-unk",
                    root_thread_id: "thr-s-unk",
                    turn_id: "turn-unk",
                    attempt_id: "att-1",
                    authorized_estop_epoch: epoch,
                    op_seq: 1,
                    seed_entries: &[],
                    aborted: None,
                },
                &change,
            ),
            LiveTodoPlanPersistOutcome::SkippedDisabled
        ));

        db.set_estop_with_expired_approvals(true)
            .expect("engage estop");
        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                LiveTodoPlanPersistCtx {
                    data_dir: &data_dir,
                    actor: LIVE_SESSION_TODO_ACTOR,
                    session_id: "s-estop",
                    root_thread_id: "thr-s-estop",
                    turn_id: "turn-estop",
                    attempt_id: "att-1",
                    authorized_estop_epoch: epoch,
                    op_seq: 1,
                    seed_entries: &[],
                    aborted: None,
                },
                &change,
            ),
            LiveTodoPlanPersistOutcome::SkippedStaleTurnOrEstop
        ));

        let total_rows: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM session_todos", [], |r| r.get(0))?)
            })
            .expect("count session_todos");
        assert_eq!(total_rows, 0);

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn live_todo_persist_skips_fallback_provider_writes() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-fb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-fb", "claude", "turn-fb", "running");
        let epoch = db.get_estop_epoch().expect("estop epoch");
        let fallback_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Unavailable,
            capture_kind: TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let change = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("f1".to_string()),
                text: "Fallback must not accept native stream".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            true,
            true,
            None,
        );
        let outcome = persist_live_todo_plan_change_once(
            &db,
            LiveTodoPlanPersistCtx {
                data_dir: &data_dir,
                actor: LIVE_SESSION_TODO_ACTOR,
                session_id: "s-fb",
                root_thread_id: "thr-s-fb",
                turn_id: "turn-fb",
                attempt_id: "att-fb",
                authorized_estop_epoch: epoch,
                op_seq: 1,
                seed_entries: &[],
                aborted: None,
            },
            &change,
            Some(fallback_cap),
            None,
        );
        assert!(matches!(
            outcome,
            LiveTodoPlanPersistOutcome::SkippedDisabled
        ));
        let count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM session_todos WHERE session_id = 's-fb'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count fallback rows");
        assert_eq!(count, 0);
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn initial_explicit_clear_persists_empty_plan_and_deduplicates_repeat() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-clr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-clr", "claude", "turn-1", "running");
        let epoch = db.get_estop_epoch().expect("estop epoch");
        let ctx = |op_seq: u64| LiveTodoPlanPersistCtx {
            data_dir: &data_dir,
            actor: LIVE_SESSION_TODO_ACTOR,
            session_id: "s-clr",
            root_thread_id: "thr-s-clr",
            turn_id: "turn-1",
            attempt_id: "att-1",
            authorized_estop_epoch: epoch,
            op_seq,
            seed_entries: &[],
            aborted: None,
        };
        let clear = sample_change(
            NormalizedTodoChangeSemantics::ExplicitClear,
            Vec::new(),
            Vec::new(),
            true,
            true,
            Some("1"),
        );
        match persist_live_todo_plan_change_on_db(&db, ctx(1), &clear) {
            LiveTodoPlanPersistOutcome::Persisted(o) => {
                assert_eq!(o.state.snapshot.plan_revision, 1);
                assert!(!o.state.snapshot.active);
                assert!(o.state.snapshot.entries.is_empty());
            }
            other => panic!("expected initial explicit clear to persist, got {other:?}"),
        }
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx(2), &clear),
            LiveTodoPlanPersistOutcome::SkippedNoop
        ));
        let stored = db
            .get_session_todos("s-clr")
            .expect("read todos")
            .expect("empty plan state must exist");
        assert_eq!(stored.snapshot.plan_revision, 1);
        assert!(!stored.snapshot.active);
        assert!(stored.snapshot.entries.is_empty());
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn cursor_is_attempt_scoped_allows_equal_and_advances_on_noop_content() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-cur-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-cur", "claude", "turn-1", "running");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, kind, status, started_at)
                 VALUES ('s-cur', 'turn-2', 'thr-s-cur', 'messages', 'running', '2026-12-26T00:01:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed turn-2");
        let epoch = db.get_estop_epoch().expect("estop epoch");
        let ctx =
            |turn_id: &'static str, attempt_id: &'static str, op_seq: u64| LiveTodoPlanPersistCtx {
                data_dir: &data_dir,
                actor: LIVE_SESSION_TODO_ACTOR,
                session_id: "s-cur",
                root_thread_id: "thr-s-cur",
                turn_id,
                attempt_id,
                authorized_estop_epoch: epoch,
                op_seq,
                seed_entries: &[],
                aborted: None,
            };

        let snap_a_10 = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("a".to_string()),
                text: "State A".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            true,
            true,
            Some("10"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx("turn-1", "att-1", 1), &snap_a_10),
            LiveTodoPlanPersistOutcome::Persisted(ref o) if o.state.snapshot.plan_revision == 1
        ));

        let patch_same_cursor = sample_change(
            NormalizedTodoChangeSemantics::PatchById,
            vec![NormalizedTodoEntry {
                id: Some("b".to_string()),
                text: "Same cursor sibling".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            false,
            true,
            Some("10"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx("turn-1", "att-1", 2), &patch_same_cursor),
            LiveTodoPlanPersistOutcome::Persisted(ref o)
                if o.state.snapshot.plan_revision == 2 && o.state.snapshot.entries.len() == 2
        ));

        let noop_higher_cursor = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![
                NormalizedTodoEntry {
                    id: Some("a".to_string()),
                    text: "State A".to_string(),
                    status: NormalizedTodoStatus::Pending,
                },
                NormalizedTodoEntry {
                    id: Some("b".to_string()),
                    text: "Same cursor sibling".to_string(),
                    status: NormalizedTodoStatus::Pending,
                },
            ],
            Vec::new(),
            true,
            true,
            Some("12"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                ctx("turn-1", "att-1", 3),
                &noop_higher_cursor
            ),
            LiveTodoPlanPersistOutcome::SkippedNoop
        ));
        let after_noop = db
            .get_session_todos("s-cur")
            .expect("read after noop")
            .expect("plan exists");
        assert_eq!(after_noop.snapshot.plan_revision, 2);
        assert_eq!(after_noop.source_cursor.as_deref(), Some("12"));

        let late_11 = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("a".to_string()),
                text: "Late stale B".to_string(),
                status: NormalizedTodoStatus::Completed,
            }],
            Vec::new(),
            true,
            true,
            Some("11"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx("turn-1", "att-1", 4), &late_11),
            LiveTodoPlanPersistOutcome::SkippedNoop
        ));

        let next_turn_cursor_1 = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("c".to_string()),
                text: "New turn reset cursor".to_string(),
                status: NormalizedTodoStatus::InProgress,
            }],
            Vec::new(),
            true,
            true,
            Some("1"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx("turn-2", "att-2", 1), &next_turn_cursor_1),
            LiveTodoPlanPersistOutcome::Persisted(ref o)
                if o.state.snapshot.plan_revision == 3
                    && o.state.source_cursor.as_deref() == Some("1")
                    && o.state.snapshot.entries.len() == 1
                    && o.state.snapshot.entries[0].entry_id == "c"
        ));

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn initial_patch_with_seed_entries_materializes_full_plan_snapshot() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-seed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-seed", "claude", "turn-seed", "running");
        let epoch = db.get_estop_epoch().expect("estop epoch");
        let seed_entries = vec![
            NormalizedTodoEntry {
                id: Some("t-1".to_string()),
                text: "Step 1".to_string(),
                status: NormalizedTodoStatus::Completed,
            },
            NormalizedTodoEntry {
                id: Some("t-2".to_string()),
                text: "Step 2".to_string(),
                status: NormalizedTodoStatus::InProgress,
            },
            NormalizedTodoEntry {
                id: Some("t-3".to_string()),
                text: "Step 3".to_string(),
                status: NormalizedTodoStatus::Pending,
            },
        ];
        let patch = sample_change(
            NormalizedTodoChangeSemantics::PatchById,
            vec![NormalizedTodoEntry {
                id: Some("t-2".to_string()),
                text: "Step 2".to_string(),
                status: NormalizedTodoStatus::Completed,
            }],
            Vec::new(),
            false,
            true,
            Some("1"),
        );
        match persist_live_todo_plan_change_on_db(
            &db,
            LiveTodoPlanPersistCtx {
                data_dir: &data_dir,
                actor: LIVE_SESSION_TODO_ACTOR,
                session_id: "s-seed",
                root_thread_id: "thr-s-seed",
                turn_id: "turn-seed",
                attempt_id: "att-seed",
                authorized_estop_epoch: epoch,
                op_seq: 1,
                seed_entries: &seed_entries,
                aborted: None,
            },
            &patch,
        ) {
            LiveTodoPlanPersistOutcome::Persisted(o) => {
                assert_eq!(o.state.snapshot.plan_revision, 1);
                assert_eq!(o.state.snapshot.entries.len(), 3);
                assert_eq!(o.state.snapshot.entries[0].entry_id, "t-1");
                assert_eq!(o.state.snapshot.entries[1].entry_id, "t-2");
                assert_eq!(
                    o.state.snapshot.entries[1].status,
                    af_protocol::session_todos::TodoStepStatus::Completed
                );
                assert_eq!(o.state.snapshot.entries[2].entry_id, "t-3");
            }
            other => panic!("expected seeded snapshot, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn seed_merge_overflow_skips_instead_of_overwriting_and_last_removal_clears() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-cap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-cap", "claude", "turn-cap", "running");
        seed_live_session_and_turn(&db, "s-rmlast", "claude", "turn-rm", "running");
        let epoch = db.get_estop_epoch().expect("estop epoch");

        let full_seed: Vec<NormalizedTodoEntry> = (0
            ..af_protocol::session_todos::SESSION_TODO_MAX_ENTRIES)
            .map(|i| NormalizedTodoEntry {
                id: Some(format!("legacy-{i}")),
                text: format!("Legacy step {i}"),
                status: NormalizedTodoStatus::Pending,
            })
            .collect();
        let create_257th = sample_change(
            NormalizedTodoChangeSemantics::PatchById,
            vec![NormalizedTodoEntry {
                id: Some("extra-257".to_string()),
                text: "Overflow entry".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            false,
            true,
            Some("1"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                LiveTodoPlanPersistCtx {
                    data_dir: &data_dir,
                    actor: LIVE_SESSION_TODO_ACTOR,
                    session_id: "s-cap",
                    root_thread_id: "thr-s-cap",
                    turn_id: "turn-cap",
                    attempt_id: "att-cap",
                    authorized_estop_epoch: epoch,
                    op_seq: 1,
                    seed_entries: &full_seed,
                    aborted: None,
                },
                &create_257th,
            ),
            LiveTodoPlanPersistOutcome::SkippedCapExceeded
        ));
        assert!(db.get_session_todos("s-cap").expect("read s-cap").is_none());

        let one_seed = vec![NormalizedTodoEntry {
            id: Some("only-1".to_string()),
            text: "Sole legacy item".to_string(),
            status: NormalizedTodoStatus::Pending,
        }];
        let remove_last = sample_change(
            NormalizedTodoChangeSemantics::PatchById,
            Vec::new(),
            vec!["only-1".to_string()],
            false,
            true,
            Some("1"),
        );
        match persist_live_todo_plan_change_on_db(
            &db,
            LiveTodoPlanPersistCtx {
                data_dir: &data_dir,
                actor: LIVE_SESSION_TODO_ACTOR,
                session_id: "s-rmlast",
                root_thread_id: "thr-s-rmlast",
                turn_id: "turn-rm",
                attempt_id: "att-rm",
                authorized_estop_epoch: epoch,
                op_seq: 1,
                seed_entries: &one_seed,
                aborted: None,
            },
            &remove_last,
        ) {
            LiveTodoPlanPersistOutcome::Persisted(o) => {
                assert_eq!(o.state.snapshot.plan_revision, 1);
                assert!(!o.state.snapshot.active);
                assert!(o.state.snapshot.entries.is_empty());
            }
            other => panic!("expected explicit clear when last seed removed, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn new_attempt_noop_records_baseline_cursor_and_drops_stale_followup() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-base-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-base", "claude", "turn-1", "running");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, kind, status, started_at)
                 VALUES ('s-base', 'turn-2', 'thr-s-base', 'messages', 'running', '2026-12-26T00:01:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed turn-2");
        let epoch = db.get_estop_epoch().expect("estop epoch");
        let ctx =
            |turn_id: &'static str, attempt_id: &'static str, op_seq: u64| LiveTodoPlanPersistCtx {
                data_dir: &data_dir,
                actor: LIVE_SESSION_TODO_ACTOR,
                session_id: "s-base",
                root_thread_id: "thr-s-base",
                turn_id,
                attempt_id,
                authorized_estop_epoch: epoch,
                op_seq,
                seed_entries: &[],
                aborted: None,
            };

        let state_a = |cursor: &str| {
            sample_change(
                NormalizedTodoChangeSemantics::ReplaceComplete,
                vec![NormalizedTodoEntry {
                    id: Some("a".to_string()),
                    text: "Same item".to_string(),
                    status: NormalizedTodoStatus::InProgress,
                }],
                Vec::new(),
                true,
                true,
                Some(cursor),
            )
        };
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx("turn-1", "att-1", 1), &state_a("5")),
            LiveTodoPlanPersistOutcome::Persisted(ref o) if o.state.snapshot.plan_revision == 1
        ));
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx("turn-2", "att-2", 1), &state_a("12")),
            LiveTodoPlanPersistOutcome::SkippedNoop
        ));
        let after_baseline = db
            .get_session_todos("s-base")
            .expect("read after baseline")
            .expect("plan exists");
        assert_eq!(after_baseline.snapshot.plan_revision, 1);
        assert_eq!(after_baseline.snapshot.turn_id, "turn-2");
        assert_eq!(after_baseline.attempt_id, "att-2");
        assert_eq!(after_baseline.source_cursor.as_deref(), Some("12"));

        let stale_11 = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("a".to_string()),
                text: "Stale regression".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            true,
            true,
            Some("11"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(&db, ctx("turn-2", "att-2", 2), &stale_11),
            LiveTodoPlanPersistOutcome::SkippedNoop
        ));
        let final_state = db
            .get_session_todos("s-base")
            .expect("read final")
            .expect("plan exists");
        assert_eq!(final_state.snapshot.plan_revision, 1);
        assert_eq!(final_state.snapshot.entries[0].text, "Same item");

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn aborted_flag_prevents_live_todo_mutation_and_commit() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-abort-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-abort", "claude", "turn-abort", "running");
        let epoch = db.get_estop_epoch().expect("estop epoch");
        let aborted = AtomicBool::new(true);
        let change = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("ab1".to_string()),
                text: "Must not commit".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            true,
            true,
            Some("1"),
        );
        assert!(matches!(
            persist_live_todo_plan_change_on_db(
                &db,
                LiveTodoPlanPersistCtx {
                    data_dir: &data_dir,
                    actor: LIVE_SESSION_TODO_ACTOR,
                    session_id: "s-abort",
                    root_thread_id: "thr-s-abort",
                    turn_id: "turn-abort",
                    attempt_id: "att-abort",
                    authorized_estop_epoch: epoch,
                    op_seq: 1,
                    seed_entries: &[],
                    aborted: Some(&aborted),
                },
                &change,
            ),
            LiveTodoPlanPersistOutcome::SkippedAborted
        ));
        assert!(
            db.get_session_todos("s-abort")
                .expect("read s-abort")
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn advance_source_cursor_updates_tracking_mode_after_cleared_fallback_attempt() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-mode-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-mode", "claude", "turn-fb", "completed");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, kind, status, started_at)
                 VALUES ('s-mode', 'turn-nat', 'thr-s-mode', 'messages', 'running', '2026-12-26T00:01:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed native turn");

        let clear_fallback: TodoPlanChangeEnvelope = serde_json::from_value(json!({
            "sessionId": "s-mode",
            "rootThreadId": "thr-s-mode",
            "turnId": "turn-fb",
            "attemptId": "att-fb",
            "generation": 1,
            "planId": "plan-mode",
            "source": "fallback_mcp",
            "operationId": "op-fb-clear",
            "baseRevision": 0,
            "semantics": "clear",
            "entries": [],
            "remove": [],
            "completeInput": true,
            "confirmed": true,
            "correlationId": "corr-fb-clear"
        }))
        .expect("clear fallback env");
        db.apply_session_todo_change(&clear_fallback, TodoTrackingMode::FallbackMcpTodoTool)
            .expect("apply cleared fallback");

        let epoch = db.get_estop_epoch().expect("epoch");
        let settings = read_settings_fail_closed_for_write(&data_dir).expect("settings");
        let settings_sha = settings_fingerprint(&settings).expect("sha");
        let native_decision = TodoTrackingDecision {
            mode: TodoTrackingMode::NativeStructuredPlanTool,
            reason: TodoTrackingReason::NativeStructuredAvailable,
            expose_fallback_mcp: false,
            reject_direct_fallback_call: true,
            preserves_existing_scope_tools: true,
            allows_read_updates: true,
        };
        let ctx = LiveTodoPlanPersistCtx {
            data_dir: &data_dir,
            actor: LIVE_SESSION_TODO_ACTOR,
            session_id: "s-mode",
            root_thread_id: "thr-s-mode",
            turn_id: "turn-nat",
            attempt_id: "att-nat",
            authorized_estop_epoch: epoch,
            op_seq: 1,
            seed_entries: &[],
            aborted: None,
        };
        let advanced =
            advance_source_cursor_on_db(&db, ctx, &settings_sha, native_decision, 1, "10")
                .expect("advance cursor with mode update");
        assert!(advanced);
        let after = db
            .get_session_todos("s-mode")
            .expect("read")
            .expect("plan exists");
        assert_eq!(after.snapshot.turn_id, "turn-nat");
        assert_eq!(after.attempt_id, "att-nat");
        assert_eq!(
            after.tracking_mode,
            TodoTrackingMode::NativeStructuredPlanTool
        );

        let native_write = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![crate::providers::live_progress::NormalizedTodoEntry {
                id: Some("n1".to_string()),
                text: "Native follow-up".to_string(),
                status: crate::providers::live_progress::NormalizedTodoStatus::InProgress,
            }],
            Vec::new(),
            true,
            true,
            Some("11"),
        );
        let outcome = persist_live_todo_plan_change_on_db(&db, ctx, &native_write);
        assert!(
            matches!(outcome, LiveTodoPlanPersistOutcome::Persisted(ref o)
                if o.state.tracking_mode == TodoTrackingMode::NativeStructuredPlanTool
                    && o.state.snapshot.plan_revision == 2),
            "expected native write to succeed without single-writer conflict, got {outcome:?}"
        );
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn in_tx_abort_check_rejects_commit_when_flag_flips() {
        use crate::providers::live_progress::{NormalizedTodoEntry, NormalizedTodoStatus};

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-txab-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        seed_live_session_and_turn(&db, "s-txab", "claude", "turn-txab", "running");
        let epoch = db.get_estop_epoch().expect("estop epoch");
        let aborted = AtomicBool::new(false);
        let change = sample_change(
            NormalizedTodoChangeSemantics::ReplaceComplete,
            vec![NormalizedTodoEntry {
                id: Some("tx1".to_string()),
                text: "Must roll back on in-TX abort".to_string(),
                status: NormalizedTodoStatus::Pending,
            }],
            Vec::new(),
            true,
            true,
            Some("1"),
        );
        let flip_abort = || {
            aborted.store(true, Ordering::Release);
        };
        let outcome = persist_live_todo_plan_change_once(
            &db,
            LiveTodoPlanPersistCtx {
                data_dir: &data_dir,
                actor: LIVE_SESSION_TODO_ACTOR,
                session_id: "s-txab",
                root_thread_id: "thr-s-txab",
                turn_id: "turn-txab",
                attempt_id: "att-txab",
                authorized_estop_epoch: epoch,
                op_seq: 1,
                seed_entries: &[],
                aborted: Some(&aborted),
            },
            &change,
            None,
            Some(&flip_abort),
        );
        assert!(matches!(
            outcome,
            LiveTodoPlanPersistOutcome::SkippedAborted
        ));
        assert!(aborted.load(Ordering::Acquire));
        assert!(
            db.get_session_todos("s-txab")
                .expect("read s-txab")
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
