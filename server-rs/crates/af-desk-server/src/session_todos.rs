use std::path::Path;

use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::session_todos::{
    ERR_TODO_PERMISSION_CHANGED, ERR_TODO_READ_DISABLED, ERR_TODO_WRITE_DISABLED,
    SESSION_TODO_HISTORY_DEFAULT_LIMIT, SESSION_TODO_HISTORY_MAX_LIMIT, SessionTodoState,
    TodoPlanApplyOutcome, is_non_user_started_by, is_session_or_project_archived_on_conn,
};
use af_desk_db::settings::try_read_settings_json;
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::policy::{AutonomyInput, AutonomyLevel, ElevationGrant, effective_autonomy};
use af_protocol::session_todos::{
    SESSION_TODO_MAX_ENTRY_ID_CHARS, TodoPlanChangeEnvelope, TodoSessionScopeKind,
    TodoTrackingCapability, TodoTrackingContext, TodoTrackingDecision, TodoTrackingMode,
    is_valid_id, resolve_todo_tracking_mode,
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
use crate::routes_wave0::json_response_opts;

pub const SESSION_TODO_COMPLETION_AUTHORITY: &str = "session_todo_plan";
pub const ERR_TODO_SESSION_SCOPE_MISMATCH: &str = "todo_session_scope_mismatch";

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
    let archived = is_session_or_project_archived_on_conn(conn, session).unwrap_or(true);
    let cap = todo_tracking_capability_for_provider(&session.provider);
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
            host_harness_disabled: crate::work_items::is_class_b_work_items_disabled(),
        },
    )
}

fn settings_fingerprint(settings: &Value) -> Result<String, DbError> {
    let bytes = serde_json::to_vec(settings)?;
    Ok(sha256_hex(&bytes))
}

fn read_settings_fail_closed_for_read(data_dir: &Path) -> Result<Value, DbError> {
    try_read_settings_json(data_dir).map_err(|err| DbError::Forbidden {
        code: ERR_TODO_READ_DISABLED,
        message: format!("todo reads are disabled because settings could not be read: {err}"),
    })
}

fn read_settings_fail_closed_for_write(data_dir: &Path) -> Result<Value, DbError> {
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
                || caps.mcp_sse;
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
}
