#![forbid(unsafe_code)]

pub mod sharing;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::automation_guards_pr_feedback::{
    AdvanceAutomationCursorRequest, AutomationAdmissionMode, AutomationAdmissionOutcome,
    AutomationAdmissionRequest, AutomationGuardAdmissionStore, AutomationGuardDenyReason,
    count_active_concurrent_slots_on_conn, count_active_overlapping_slots_on_conn,
    count_utc_day_runs_on_conn,
};
use af_desk_db::automations_schedule::AutomationScheduleSnapshot;
use af_desk_db::write::{AutomationRunSpec, AutomationRunStateUpdate, now_millis};
use af_desk_db::write_sessions::{TurnEffortPatch, TurnOrigin, new_session_provider_id};
use af_desk_db::{
    AutomationRecord, AutomationRunRecord, DbError, DeskDb, read_automations_enabled,
    read_settings_json,
};
use chrono::SecondsFormat;
use serde_json::{Map, Value, json};
use tokio::sync::{broadcast, watch};
use url::Url;

use crate::approved_recall::RecallProjectScope;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::features::read_api::registry::Registry;
use crate::mobile_project_scope::{
    automation_run_in_scope, default_project_in_scope, retain_automations,
};
use crate::power_gate::PowerGate;
use crate::qa_browser::policy::decode_base64;
use crate::schedule::ParsedCron;
use crate::session_runner::{SpawnTurnParams, cancel_active_turn};
use crate::session_state::SessionRuntimeState;

const AUTOMATION_SCHEDULER_TICK_SECS: u64 = 15;
const RUN_WATCHER_TIMEOUT_SECS: u64 = 600;
const RUN_WATCHER_POLL_INTERVAL_MS: u64 = 250;
const RUN_WATCHER_FINAL_SETTLE_ATTEMPTS: usize = 5;
const RUN_WATCHER_FINAL_SETTLE_RETRY_MS: u64 = 50;
const LIST_UPCOMING_HORIZON_MS: i64 = 90 * 24 * 60 * 60 * 1000;
const MAX_IMPORT_ITEMS: usize = 200;
const MAX_IMPORT_FILES: usize = 50;
const MAX_IMPORT_FILE_CHARS: usize = 128 * 1024;
const MAX_IMPORT_TOTAL_CHARS: usize = 1024 * 1024;
const MAX_IMPORT_ZIP_BYTES: usize = 1024 * 1024;
const MAX_IMPORT_ZIP_ENTRIES: usize = 200;

#[derive(Clone)]
pub struct AutomationRuntime {
    pub db: Arc<DeskDb>,
    pub state: Arc<SessionRuntimeState>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
}

impl crate::session_pr_feedback::PrFeedbackRuntime for AutomationRuntime {
    fn db(&self) -> &Arc<DeskDb> {
        &self.db
    }

    fn state(&self) -> &Arc<SessionRuntimeState> {
        &self.state
    }

    fn realtime(&self) -> &Arc<Batch4State> {
        &self.realtime
    }

    fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    async fn dispatch_event_deferred(
        &self,
        event_type: &str,
        project_id: Option<&str>,
        payload: &Value,
        scope: &RecallProjectScope,
    ) -> bool {
        dispatch_automation_event_with_outcome(self, event_type, project_id, payload, scope)
            .await
            .1
    }
}

#[derive(Debug, Clone)]
pub struct AutomationSchedulerState {
    pub last_checked_ms: i64,
    pub audit_dedup: HashSet<String>,
}
impl AutomationSchedulerState {
    pub fn new(now_ms: i64) -> Self {
        Self {
            last_checked_ms: now_ms,
            audit_dedup: HashSet::new(),
        }
    }

    pub(crate) fn should_emit_audit(&mut self, key: String) -> bool {
        if self.audit_dedup.contains(&key) {
            return false;
        }
        if self.audit_dedup.len() > 2_048 {
            self.audit_dedup.clear();
        }
        self.audit_dedup.insert(key)
    }
}

#[derive(Debug)]
pub enum AutomationExecuteError {
    PolicyDenied(af_protocol::policy::PolicyDenyReason),
    ProviderUpdateInProgress,
    Conflict(Vec<Value>),
    Db(DbError),
}
impl From<DbError> for AutomationExecuteError {
    fn from(value: DbError) -> Self {
        Self::Db(value)
    }
}

fn lock_admission<'a>(
    db: &DeskDb,
    state: &'a SessionRuntimeState,
) -> Result<(std::sync::MutexGuard<'a, ()>, Option<std::fs::File>), DbError> {
    let guard = state
        .automation_admission
        .lock()
        .map_err(|_| DbError::Poisoned)?;
    let Some(path) = db.db_path() else {
        return Ok((guard, None));
    };
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW).mode(0o600);
    }
    let file = options.open(path.with_extension("automation.lock"))?;
    file.lock()?;
    Ok((guard, Some(file)))
}

struct RunDispatchOpts<'a> {
    triggered_by: &'a str,
    trigger_context: Option<&'a Value>,
    slot_work_key: Option<&'a str>,
    check_overlap: bool,
    force: bool,
    allow_when_disabled: bool,
    promote_run_id: Option<&'a str>,
    now_ms: Option<i64>,
    actor_grant: af_protocol::policy::ElevationGrant,
}

#[derive(Debug, Clone)]
pub(crate) struct AutomationGuardConfig {
    pub max_concurrent: i64,
    pub max_per_day: Option<i64>,
    pub quiet_hours: Option<Value>,
    pub catch_up_missed: bool,
    pub overlap_policy_skip: bool,
}

impl AutomationGuardConfig {
    pub(crate) fn effective_max_concurrent(&self, is_manual_force: bool) -> i64 {
        if self.max_concurrent == 1 && (is_manual_force || !self.overlap_policy_skip) {
            i64::MAX
        } else {
            self.max_concurrent
        }
    }
}

pub(crate) fn parse_and_validate_guards(guards: &Value) -> Result<AutomationGuardConfig, String> {
    if guards.is_null() {
        return Ok(AutomationGuardConfig {
            max_concurrent: 1,
            max_per_day: None,
            quiet_hours: None,
            catch_up_missed: false,
            overlap_policy_skip: true,
        });
    }
    let obj = guards
        .as_object()
        .ok_or_else(|| "guards must be an object or null".to_string())?;
    let max_concurrent = match obj.get("maxConcurrent") {
        None | Some(Value::Null) => 1,
        Some(v) => v
            .as_i64()
            .filter(|n| *n >= 1)
            .ok_or_else(|| "guards.maxConcurrent must be an integer >= 1".to_string())?,
    };
    let max_per_day = match obj.get("maxPerDay") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .filter(|n| *n >= 0)
                .ok_or_else(|| "guards.maxPerDay must be an integer >= 0 or null".to_string())?,
        ),
    };
    let quiet_hours = match obj.get("quietHours") {
        None | Some(Value::Null) => None,
        Some(v) => {
            crate::schedule::validate_quiet_hours_config(v)?;
            Some(v.clone())
        }
    };
    let catch_up_missed = match obj.get("catchUpMissed") {
        None | Some(Value::Null) => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| "guards.catchUpMissed must be a boolean".to_string())?,
    };
    let overlap_policy_skip = match obj.get("overlapPolicy").and_then(Value::as_str) {
        Some("run-anyway") => false,
        Some("skip-if-running" | "queue") | None => true,
        Some(other) => {
            return Err(format!("Unsupported guards.overlapPolicy: {other}"));
        }
    };
    Ok(AutomationGuardConfig {
        max_concurrent,
        max_per_day,
        quiet_hours,
        catch_up_missed,
        overlap_policy_skip,
    })
}

pub fn validate_guards_spec(guards: &Value) -> Result<(), String> {
    parse_and_validate_guards(guards).map(|_| ())
}

fn is_local_automation_timezone_rule(trigger: &Value) -> bool {
    jstr(trigger, "timezoneRule").is_some_and(|s| s.eq_ignore_ascii_case("local"))
}

fn schedule_version_for_automation(auto: &AutomationRecord, tz_name: Option<&str>) -> String {
    let expr = jstr(&auto.trigger, "cron")
        .or_else(|| jstr(&auto.trigger, "expression"))
        .unwrap_or("");
    let catch_up = auto
        .guards
        .get("catchUpMissed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let base = format!(
        "v1|{}|{}|{}",
        expr.trim(),
        tz_name.unwrap_or("").trim(),
        u8::from(catch_up)
    );
    if is_local_automation_timezone_rule(&auto.trigger) {
        format!("{base}|local")
    } else {
        base
    }
}

const LIVE_TICK_MAX_WINDOW_MS: i64 = 120_000;
const PROMOTE_OWNER_ACTOR: &str = "desktop_owner:automation_wait_promote";

fn conflict_db(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::Conflict {
        code,
        message: msg.into(),
    }
}

struct GuardAuditEvent<'a> {
    automation_id: &'a str,
    decision: &'a str,
    reason: &'a str,
    timezone: Option<&'a str>,
    limit: Option<i64>,
    observed: Option<i64>,
    next_eligible_at: Option<&'a str>,
}

fn emit_guard_audit_event(db: &DeskDb, event: GuardAuditEvent<'_>) {
    let payload = json!({
        "automationId": event.automation_id,
        "decision": event.decision,
        "reason": event.reason,
        "timezone": event.timezone,
        "limit": event.limit,
        "observed": event.observed,
        "nextEligibleAt": event.next_eligible_at,
    });
    let _ = db.append_event(None, "automation.guard.decision", &payload);
}

fn emit_guard_audit_event_for_slot(
    sched_state: &mut AutomationSchedulerState,
    db: &DeskDb,
    scope_key: &str,
    slot_key: &str,
    event: GuardAuditEvent<'_>,
) {
    let key = format!(
        "{}|{scope_key}|{slot_key}|{}|{}|{}",
        event.automation_id,
        event.decision,
        event.reason,
        event.next_eligible_at.unwrap_or("")
    );
    if !sched_state.should_emit_audit(key) {
        return;
    }
    emit_guard_audit_event(db, event);
}

fn read_cursor_snapshot(
    db: &DeskDb,
    automation_id: &str,
    project_scope_key: &str,
) -> Option<(String, i64, Option<i64>, Option<i64>)> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT schedule_version, evaluated_through_ms, last_claimed_slot_ms, pending_slot_ms
             FROM automation_schedule_cursors
             WHERE automation_id = ?1 AND project_scope_key = ?2
             LIMIT 1",
        )?;
        let mut rows = stmt.query([automation_id, project_scope_key])?;
        if let Some(row) = rows.next()? {
            Ok(Some((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
        } else {
            Ok(None)
        }
    })
    .ok()
    .flatten()
}

fn is_active_run_status(status: &str) -> bool {
    matches!(status, "queued" | "running")
}

fn bind_admitted_run_session(
    db: &DeskDb,
    run_id: &str,
    session_id: Option<&str>,
    status: &str,
    release_admission: bool,
    error_json: Option<&Value>,
) -> Result<AutomationRunRecord, DbError> {
    Ok(db
        .update_automation_run_state_checked(
            run_id,
            AutomationRunStateUpdate {
                status,
                session_id,
                clear_session_id: false,
                error: error_json,
                finished: release_admission,
                release_admission,
                expected_status: None,
                active_only: true,
            },
        )?
        .0)
}

fn release_failed_run_no_read(
    db: &DeskDb,
    run_id: &str,
    session_id: Option<&str>,
    clear_session_id: bool,
    expected_status: Option<&str>,
    err_message: &str,
) {
    let err_json = json!({ "message": err_message });
    if let Err(release_err) = db.update_automation_run_state_if_status(
        run_id,
        AutomationRunStateUpdate {
            status: "failed",
            session_id,
            clear_session_id,
            error: Some(&err_json),
            finished: true,
            release_admission: true,
            expected_status,
            active_only: true,
        },
    ) {
        eprintln!("failed to release automation run {run_id}: {release_err}");
    }
}

fn resolve_project_tz(db: &DeskDb, project_id: Option<&str>) -> Option<String> {
    if let Some(pid) = project_id
        && let Ok(proj) = db.get_project(pid)
        && let Some(tz) = proj.timezone.filter(|s| !s.trim().is_empty())
    {
        return Some(tz);
    }
    None
}

fn resolve_waiting_run_grant(
    db: &DeskDb,
    run: &AutomationRunRecord,
    promoter_actor: &str,
) -> af_protocol::policy::ElevationGrant {
    let promoter_grant = crate::policy_shadow::elevation_grant_for_actor(promoter_actor);
    let stored_grant = run
        .session_id
        .as_deref()
        .and_then(|sid| db.get_session(sid).ok())
        .and_then(|sess| sess.start_meta)
        .and_then(|meta| {
            crate::policy_shadow::elevation_grant_from_str(
                meta.get("elevationGrant").and_then(Value::as_str),
            )
        });
    match stored_grant {
        Some(queued_grant) => {
            crate::policy_shadow::narrow_elevation_grant(queued_grant, promoter_grant)
        }
        None => af_protocol::policy::ElevationGrant::Absent,
    }
}

struct PreparedRun {
    run: AutomationRunRecord,
    session: af_desk_db::SessionRecord,
    created_new_session: bool,
    prompt: String,
    turn_model: Option<af_desk_db::write_sessions::ChatTurnModel>,
    background_trigger: bool,
    elevation_grant: af_protocol::policy::ElevationGrant,
}

enum PreparedOutcome {
    Finished(Box<AutomationRunRecord>),
    FailUnregistered(String, DbError),
    Ready(Box<PreparedRun>),
}

struct ReadyTurn {
    run: AutomationRunRecord,
    session: af_desk_db::SessionRecord,
    thread_id: String,
    turn_id: String,
    prompt: String,
    elevation_grant: af_protocol::policy::ElevationGrant,
}

pub enum ManualRunOutcome {
    Started(AutomationRunRecord),
    Skipped(AutomationRunRecord),
    Queued {
        run: AutomationRunRecord,
        session_id: String,
        behind: Vec<String>,
    },
    Joined {
        session_id: String,
    },
}

pub use crate::automation_scope::jstr;

pub fn bad_db(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
    }
}

async fn run_db_err<T: Send + 'static>(
    db: &Arc<DeskDb>,
    f: impl FnOnce(&DeskDb) -> Result<T, DbError> + Send + 'static,
) -> Result<T, DbError> {
    let db = Arc::clone(db);
    tokio::task::spawn_blocking(move || f(&db))
        .await
        .map_err(|e| bad_db("internal_error", format!("db join failed: {e}")))?
}

pub fn slugify(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "automation".to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_valid_work_key(wk: &str) -> bool {
    wk.len() <= 200
        && wk.split_once(':').is_some_and(|(p, r)| {
            !r.trim().is_empty()
                && p.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
        })
}

fn default_guards_value(overrides: Option<&Value>) -> Value {
    let mut base = json!({
        "overlapPolicy": "skip-if-running",
        "maxConcurrent": 1,
        "maxPerDay": null,
        "quietHours": null,
        "catchUpMissed": false
    });
    if let (Some(dst), Some(src)) = (base.as_object_mut(), overrides.and_then(Value::as_object)) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    base
}

fn normalize_work_key(raw: Option<&str>, fallback_id: &str) -> String {
    match raw.map(str::trim) {
        Some(wk) if is_valid_work_key(wk) => wk.to_string(),
        Some(wk) if !wk.is_empty() => format!("automation:{}", slugify(wk)),
        _ => format!("automation:{fallback_id}"),
    }
}

fn run_spec<'a>(
    automation_id: &'a str,
    project_id: Option<&'a str>,
    triggered_by: &'a str,
    status: &'a str,
    session_id: Option<&'a str>,
    skip_reason: Option<&'a str>,
    work_key_override: Option<&'a str>,
) -> AutomationRunSpec<'a> {
    AutomationRunSpec {
        automation_id,
        project_id,
        triggered_by,
        status,
        session_id,
        skip_reason,
        work_key_override,
    }
}

pub fn run_to_work_summary(run: &AutomationRunRecord) -> Value {
    let mut c = run_to_contract(run);
    let obj = c.as_object_mut().expect("object");
    json!({
        "kind": "automation_run", "id": run.id, "sessionId": run.session_id,
        "projectId": run.project_id, "startedBy": obj.remove("startedBy").unwrap_or(Value::Null),
        "purpose": run.purpose, "workKey": obj.remove("workKey").unwrap_or(Value::Null),
        "scope": obj.remove("scope").unwrap_or(Value::Null), "progress": run.progress,
        "status": run.status, "startedAt": run.started_at,
    })
}

pub const AUTOMATION_CONTRACT_EVENTS: &[&str] = &[
    "session.finished",
    "session.failed",
    "session.needs_input",
    "session.pr_feedback",
    "pr.opened",
    "pr.merged",
    "pr.checks_failed",
    "pr.review_requested",
    "issue.opened",
    "issue.labeled",
    "issue.commented",
];

pub fn canonical_automation_event_name(event: &str) -> &str {
    match event.trim() {
        "github.issue.opened" => "issue.opened",
        other => other,
    }
}

pub fn normalize_trigger_for_contract(trigger: &Value) -> Value {
    match jstr(trigger, "type")
        .unwrap_or("manual")
        .to_ascii_lowercase()
        .as_str()
    {
        "cron" => {
            let expr = jstr(trigger, "expression")
                .or_else(|| jstr(trigger, "cron"))
                .unwrap_or("* * * * *");
            let mut out = json!({ "type": "cron", "expression": expr });
            if let Some(tz) = jstr(trigger, "timezone") {
                out["timezone"] = json!(tz);
            }
            if let Some(rule) = jstr(trigger, "timezoneRule")
                .and_then(af_desk_db::workflow_routine_webhook::parse_timezone_rule)
            {
                out["timezoneRule"] = json!(rule);
            }
            out
        }
        "event" => {
            let raw_event = jstr(trigger, "event").unwrap_or("session.finished");
            let mut out =
                json!({ "type": "event", "event": canonical_automation_event_name(raw_event) });
            if let Some(f) = trigger.get("filter").filter(|v| v.is_object()) {
                out["filter"] = f.clone();
            }
            out
        }
        _ => json!({ "type": "manual" }),
    }
}

fn normalize_action_for_contract(action: &Value, fallback_name: &str) -> Value {
    match jstr(action, "type").unwrap_or("start_session") {
        "message_pm" => {
            json!({ "type": "message_pm", "message": jstr(action, "message").unwrap_or(fallback_name) })
        }
        "triage" => {
            let mut out = json!({ "type": "triage" });
            if let Some(p) = action.get("policy").filter(|v| v.is_object()) {
                out["policy"] = p.clone();
            }
            if let Some(ins) = jstr(action, "instructions") {
                out["instructions"] = json!(ins);
            }
            out
        }
        _ => {
            let prompt = jstr(action, "prompt")
                .or_else(|| jstr(action, "text"))
                .or_else(|| jstr(action, "command"))
                .unwrap_or(fallback_name);
            let mut out = json!({ "type": "start_session", "prompt": prompt });
            for k in ["title", "provider", "model", "effort", "autonomy"] {
                if let Some(v) = jstr(action, k) {
                    out[k] = json!(v);
                }
            }
            out
        }
    }
}

pub fn run_to_contract(r: &AutomationRunRecord) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
    if let Some(obj) = v.as_object_mut() {
        if !matches!(
            jstr(&r.started_by, "kind"),
            Some("user" | "orchestrator" | "pm" | "automation")
        ) {
            obj.insert("startedBy".into(), json!({ "kind": "user" }));
        }
        if r.scope.get("projectId").is_none() {
            obj.insert("scope".into(), json!({ "projectId": r.project_id }));
        }
        obj.insert(
            "workKey".into(),
            json!(normalize_work_key(Some(&r.work_key), &r.automation_id)),
        );
        if r.status == "skipped" {
            let reason = match r.skip_reason.as_deref() {
                Some("skip_next") | None => "skipped_by_pm",
                Some(other) => other,
            };
            obj.insert("skipReason".into(), json!(reason));
        }
    }
    v
}

pub use crate::automation_scope::target_project_id;

fn compute_next_run_iso(
    auto: &AutomationRecord,
    pid: &str,
    project_tz: &HashMap<String, Option<String>>,
    now_ms: i64,
) -> Option<String> {
    let is_cron = jstr(&auto.trigger, "type").is_some_and(|t| t.eq_ignore_ascii_case("cron"));
    if !is_cron {
        return None;
    }
    let expr = jstr(&auto.trigger, "expression").or_else(|| jstr(&auto.trigger, "cron"))?;
    let parsed = ParsedCron::parse(expr).ok()?;
    let tz_name =
        jstr(&auto.trigger, "timezone").or_else(|| project_tz.get(pid).and_then(|t| t.as_deref()));
    let start_ms = now_ms.saturating_add(1);
    let end_ms = now_ms.saturating_add(LIST_UPCOMING_HORIZON_MS);
    let ts = if is_local_automation_timezone_rule(&auto.trigger) {
        parsed.expand_in_range_tz_local(start_ms, end_ms, tz_name, 1)
    } else {
        parsed.expand_in_range_tz(start_ms, end_ms, tz_name, 1)
    }
    .into_iter()
    .next()?;
    chrono::DateTime::from_timestamp_millis(ts)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
}

pub(crate) struct EffectiveProjectScheduleState {
    pub(crate) project_enabled: bool,
    pub(crate) enabled_override: Option<bool>,
    pub(crate) effective_auto_enabled: bool,
    pub(crate) global_paused: bool,
    pub(crate) project_schedule_paused: bool,
    pub(crate) paused: bool,
    pub(crate) enabled: bool,
    pub(crate) has_skip: bool,
}

pub(crate) fn resolve_project_schedule_state(
    auto: &AutomationRecord,
    pid: Option<&str>,
    snap: &AutomationScheduleSnapshot,
) -> EffectiveProjectScheduleState {
    let project_enabled = pid
        .and_then(|p| snap.project_enabled.get(p).copied())
        .unwrap_or(true);
    let proj_row = pid.and_then(|p| snap.schedules.get(&(auto.id.clone(), p.to_string())));
    let global_row = snap
        .schedules
        .get(&(auto.id.clone(), "_global".to_string()));
    let enabled_override = proj_row.and_then(|r| r.enabled_override);
    let effective_auto_enabled = enabled_override
        .or_else(|| global_row.and_then(|r| r.enabled_override))
        .unwrap_or(auto.enabled);
    let global_paused = global_row.is_some_and(|r| r.paused);
    let project_schedule_paused = proj_row.is_some_and(|r| r.paused);
    let paused = project_schedule_paused || global_paused;
    let enabled = project_enabled && effective_auto_enabled && !paused;
    let has_skip = proj_row.is_some_and(|r| r.skip_at.is_some())
        || global_row.is_some_and(|r| r.skip_at.is_some());
    EffectiveProjectScheduleState {
        project_enabled,
        enabled_override,
        effective_auto_enabled,
        global_paused,
        project_schedule_paused,
        paused,
        enabled,
        has_skip,
    }
}

pub use crate::automation_scope::is_bot_targeted_automation;

fn build_project_state_value(
    auto: &AutomationRecord,
    pid: &str,
    snap: &AutomationScheduleSnapshot,
    project_tz: &HashMap<String, Option<String>>,
    automations_enabled: bool,
    now_ms: i64,
) -> Value {
    let eff = resolve_project_schedule_state(auto, Some(pid), snap);
    let next_run_at = if automations_enabled && eff.enabled {
        compute_next_run_iso(auto, pid, project_tz, now_ms)
    } else {
        None
    };
    let skip_next_at = if eff.has_skip {
        next_run_at.clone()
    } else {
        None
    };
    json!({
        "projectId": pid,
        "enabled": eff.enabled,
        "enabledOverride": eff.enabled_override,
        "paused": eff.paused,
        "nextRunAt": next_run_at,
        "skipNextAt": skip_next_at,
    })
}

pub fn automation_to_contract(auto: &AutomationRecord) -> Value {
    let source = match auto.source.as_str() {
        "builtin" | "global_file" | "project_file" | "database" => auto.source.as_str(),
        _ => "database",
    };
    let created_by = auto
        .created_by
        .as_deref()
        .or_else(|| (auto.source == "imported").then_some("import"));
    let target = match target_project_id(&auto.target) {
        Some(pid) => json!({ "type": "project", "projectId": pid }),
        None => json!({ "type": "all_projects" }),
    };
    let mut auto_json = json!({
        "id": auto.id, "name": auto.name, "description": auto.description, "enabled": auto.enabled,
        "source": source, "templateId": auto.template_id, "trigger": normalize_trigger_for_contract(&auto.trigger),
        "action": normalize_action_for_contract(&auto.action, &auto.name), "target": target,
        "guards": default_guards_value(Some(&auto.guards)), "createdAt": auto.created_at, "updatedAt": auto.updated_at,
    });
    if let Some(wk) = auto.work_key.as_deref() {
        auto_json["workKey"] = json!(normalize_work_key(Some(wk), &auto.id));
    }
    if let Some(cb) = created_by {
        auto_json["createdBy"] = json!(cb);
    }
    if let Some(aa) = auto.approved_autonomy.as_deref() {
        auto_json["approvedAutonomy"] = json!(aa);
    }
    auto_json
}

struct AutomationListContext {
    snap: AutomationScheduleSnapshot,
    active_project_ids: Vec<String>,
    project_tz: HashMap<String, Option<String>>,
    automations_enabled: bool,
    now_ms: i64,
}

impl AutomationListContext {
    fn load(db: &DeskDb, data_dir: Option<&Path>) -> Result<Self, DbError> {
        let snap = db.load_automation_schedule_snapshot()?;
        let all_projects = db.list_projects(true)?;
        let mut active_project_ids = Vec::new();
        let mut project_tz: HashMap<String, Option<String>> = HashMap::new();
        for proj in all_projects {
            if proj.archived_at.is_none() {
                project_tz.insert(proj.id.clone(), proj.timezone);
                active_project_ids.push(proj.id);
            }
        }
        Ok(Self {
            snap,
            active_project_ids,
            project_tz,
            automations_enabled: data_dir
                .is_none_or(|dir| read_automations_enabled(&read_settings_json(dir))),
            now_ms: chrono::Utc::now().timestamp_millis(),
        })
    }
    fn list_item(
        &self,
        auto: &AutomationRecord,
        last_run: Option<&AutomationRunRecord>,
        scope_project_id: Option<&str>,
    ) -> Value {
        let source = match auto.source.as_str() {
            "builtin" | "global_file" | "project_file" | "database" => auto.source.as_str(),
            _ => "database",
        };
        let target_pid = target_project_id(&auto.target);
        let state_pids: Vec<&str> = if let Some(pid) = target_pid {
            vec![pid]
        } else if let Some(pid) = scope_project_id {
            vec![pid]
        } else {
            self.active_project_ids.iter().map(String::as_str).collect()
        };
        let states: Vec<Value> = state_pids
            .into_iter()
            .map(|pid| {
                build_project_state_value(
                    auto,
                    pid,
                    &self.snap,
                    &self.project_tz,
                    self.automations_enabled,
                    self.now_ms,
                )
            })
            .collect();
        json!({
            "automation": automation_to_contract(auto),
            "states": states,
            "lastRun": last_run.map(run_to_contract),
            "path": Value::Null,
            "readOnly": source != "database",
        })
    }
}

pub fn automation_to_list_item(
    db: &DeskDb,
    auto: &AutomationRecord,
    last_run: Option<&AutomationRunRecord>,
) -> Result<Value, DbError> {
    let context = AutomationListContext::load(db, db.db_path().and_then(|p| p.parent()))?;
    Ok(context.list_item(auto, last_run, None))
}

pub fn automation_matches_project(auto: &AutomationRecord, project_id: &str) -> bool {
    if let Some(target_pid) = target_project_id(&auto.target) {
        return target_pid == project_id;
    }
    if auto
        .target
        .get("botId")
        .or_else(|| auto.target.get("bot_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return false;
    }
    auto.target
        .as_object()
        .is_some_and(|o| o.is_empty() || jstr(&auto.target, "type") == Some("all_projects"))
}

pub fn build_automation_list_items(
    db: &DeskDb,
    data_dir: Option<&Path>,
    list: &[AutomationRecord],
    scope_project_id: Option<&str>,
    scope: &RecallProjectScope,
) -> Result<Vec<Value>, DbError> {
    let aliases = Registry::aliases(db)?;
    let runs = db.list_scheduled_runs(200)?;
    let mut latest: BTreeMap<String, &AutomationRunRecord> = BTreeMap::new();
    for r in &runs {
        if let Some(pid) = scope_project_id
            && r.project_id.as_deref() != Some(pid)
        {
            continue;
        }
        if latest.contains_key(&r.automation_id)
            || !automation_run_in_scope(db, &aliases, scope, &r.id)?
        {
            continue;
        }
        latest.insert(r.automation_id.clone(), r);
    }
    let mut context = AutomationListContext::load(db, data_dir)?;
    context
        .active_project_ids
        .retain(|id| scope.allows(Some(id), &aliases));
    let mut items = Vec::with_capacity(list.len());
    for auto in list {
        items.push(context.list_item(auto, latest.get(&auto.id).copied(), scope_project_id));
    }
    Ok(items)
}

pub fn build_automation_list_response(
    db: &DeskDb,
    data_dir: Option<&Path>,
    list: &[AutomationRecord],
    scope: &RecallProjectScope,
) -> Result<(usize, Vec<Value>), DbError> {
    let items = build_automation_list_items(db, data_dir, list, None, scope)?;
    let active = items
        .iter()
        .filter(|item| {
            item.get("states")
                .and_then(Value::as_array)
                .is_some_and(|states| {
                    states
                        .iter()
                        .any(|st| st.get("enabled").and_then(Value::as_bool) == Some(true))
                })
        })
        .count();
    Ok((active, items))
}

pub fn is_sharing_source_payload(body: &Value) -> bool {
    body.as_object().is_some_and(|o| {
        ["source", "files", "zipBase64", "text"]
            .iter()
            .any(|k| o.contains_key(*k))
    })
}

fn parse_yaml_scalar(raw: &str) -> Value {
    let s = raw.trim();
    if s.is_empty() || matches!(s, "null" | "~") {
        return Value::Null;
    }
    if s == "true" || s == "false" {
        return Value::Bool(s == "true");
    }
    if ((s.starts_with('{') && s.ends_with('}')) || (s.starts_with('[') && s.ends_with(']')))
        && let Ok(v) = serde_json::from_str::<Value>(s)
    {
        return v;
    }
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        return Value::String(
            serde_json::from_str::<String>(s).unwrap_or_else(|_| s[1..s.len() - 1].into()),
        );
    }
    if s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2 {
        return Value::String(s[1..s.len() - 1].replace("''", "'"));
    }
    s.parse::<i64>()
        .map(|n| json!(n))
        .or_else(|_| s.parse::<f64>().map(|f| json!(f)))
        .unwrap_or_else(|_| json!(s))
}

fn parse_yaml_block(
    lines: &[(usize, &str)],
    idx: &mut usize,
    min_indent: usize,
) -> Result<Value, String> {
    if *idx < lines.len() && (lines[*idx].1.starts_with("- ") || lines[*idx].1 == "-") {
        let mut arr = Vec::new();
        while *idx < lines.len() && lines[*idx].0 == min_indent {
            let Some(rest) = lines[*idx].1.strip_prefix('-').map(str::trim) else {
                break;
            };
            *idx += 1;
            if rest.is_empty() && *idx < lines.len() && lines[*idx].0 > min_indent {
                let next = lines[*idx].0;
                arr.push(parse_yaml_block(lines, idx, next)?);
            } else {
                arr.push(parse_yaml_scalar(rest));
            }
        }
        return Ok(Value::Array(arr));
    }
    let mut map = Map::new();
    while *idx < lines.len() && lines[*idx].0 == min_indent {
        let (k_raw, v_raw) = lines[*idx]
            .1
            .split_once(':')
            .ok_or_else(|| format!("Invalid YAML line: {}", lines[*idx].1))?;
        let key = k_raw
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        if key.is_empty() {
            return Err("Empty YAML key".to_string());
        }
        let val_str = v_raw.trim();
        *idx += 1;
        let val = if val_str.is_empty() && *idx < lines.len() && lines[*idx].0 > min_indent {
            let next = lines[*idx].0;
            parse_yaml_block(lines, idx, next)?
        } else {
            parse_yaml_scalar(val_str)
        };
        map.insert(key, val);
    }
    Ok(Value::Object(map))
}

fn parse_yaml_frontmatter(content: &str) -> Result<(Map<String, Value>, &str), String> {
    let rest = content
        .strip_prefix("---\r\n")
        .or_else(|| content.strip_prefix("---\n"))
        .ok_or_else(|| "Missing YAML frontmatter (the file must start with ---)".to_string())?;
    let mut off = 0usize;
    let mut found = None;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            found = Some((&rest[..off], &rest[off + line.len()..]));
            break;
        }
        off += line.len();
    }
    let (yaml_str, body) = found
        .or_else(|| (rest.trim_end_matches('\r') == "---").then_some(("", "")))
        .ok_or_else(|| "Unclosed YAML frontmatter (missing closing ---)".to_string())?;
    let lines: Vec<(usize, &str)> = yaml_str
        .lines()
        .filter_map(|raw| {
            let s = raw.trim_end_matches('\r');
            let t = s.trim();
            (!t.is_empty() && !t.starts_with('#'))
                .then_some((s.len() - s.trim_start_matches(' ').len(), t))
        })
        .collect();
    if lines.is_empty() {
        return Err("Empty YAML frontmatter".to_string());
    }
    let mut idx = 0usize;
    let Value::Object(map) = parse_yaml_block(&lines, &mut idx, lines[0].0)? else {
        return Err("Frontmatter must be a YAML mapping".to_string());
    };
    if idx < lines.len() {
        return Err(format!(
            "Unexpected YAML indentation near '{}'",
            lines[idx].1
        ));
    }
    Ok((map, body))
}

pub fn parse_markdown_automation_item(file_name: &str, content: &str) -> Value {
    let fail = |msg: String| json!({ "fileName": file_name, "automation": Value::Null, "error": msg, "fullPermissions": false });
    let (fm, body_raw) = match parse_yaml_frontmatter(content) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let fm_val = Value::Object(fm);
    let Some(name) = jstr(&fm_val, "name").map(ToString::to_string) else {
        return fail("name is required".to_string());
    };
    let trigger = match fm_val.get("trigger") {
        Some(Value::String(s)) if s.trim() == "manual" => json!({ "type": "manual" }),
        Some(t @ Value::Object(_)) => match jstr(t, "type").unwrap_or("") {
            "cron" => {
                let Some(expr) = jstr(t, "expression").or_else(|| jstr(t, "cron")) else {
                    return fail("cron trigger requires expression".to_string());
                };
                if let Err(e) = ParsedCron::parse(expr) {
                    return fail(format!("Invalid cron expression: {e}"));
                }
                let mut out = json!({ "type": "cron", "expression": expr });
                if let Some(tz) = jstr(t, "timezone") {
                    out["timezone"] = json!(tz);
                }
                if let Some(raw_rule) = t.get("timezoneRule").filter(|v| !v.is_null()) {
                    let Some(rule) = raw_rule
                        .as_str()
                        .and_then(af_desk_db::workflow_routine_webhook::parse_timezone_rule)
                    else {
                        return fail("timezoneRule must be 'legacy' or 'local'".to_string());
                    };
                    out["timezoneRule"] = json!(rule);
                }
                out
            }
            "event" => {
                let Some(ev) = jstr(t, "event") else {
                    return fail("event trigger requires event".to_string());
                };
                let mut out = json!({ "type": "event", "event": ev });
                if let Some(f) = t.get("filter").filter(|v| v.is_object()) {
                    out["filter"] = f.clone();
                }
                out
            }
            "manual" => json!({ "type": "manual" }),
            other => return fail(format!("Unsupported trigger type '{other}'")),
        },
        _ => return fail("trigger is required".to_string()),
    };
    let body = body_raw.trim();
    let action_kind = fm_val
        .get("action")
        .and_then(|v| v.as_str().or_else(|| jstr(v, "type")))
        .unwrap_or("start_session")
        .trim();
    let action = match action_kind {
        "start_session" | "prompt" => {
            if body.is_empty() {
                return fail("The Markdown body (the prompt) is empty".to_string());
            }
            let mut act = json!({ "type": "start_session", "prompt": body });
            for k in ["title", "provider", "model", "effort", "autonomy"] {
                if let Some(v) = fm_val
                    .get("action")
                    .and_then(|a| jstr(a, k))
                    .or_else(|| jstr(&fm_val, k))
                {
                    act[k] = json!(v);
                }
            }
            act
        }
        "message_pm" => {
            if body.is_empty() {
                return fail("The Markdown body (the message) is empty".to_string());
            }
            json!({ "type": "message_pm", "message": body })
        }
        "triage" => {
            let mut act = json!({ "type": "triage" });
            if let Some(p) = fm_val.get("policy").filter(|v| v.is_object()) {
                act["policy"] = p.clone();
            }
            if !body.is_empty() {
                act["instructions"] = json!(body);
            }
            act
        }
        other => return fail(format!("Unsupported action '{other}'")),
    };
    let stem = file_name.rsplit_once('.').map_or(file_name, |(s, _)| s);
    let work_key = match fm_val.get("workKey").and_then(Value::as_str).map(str::trim) {
        Some(wk) if is_valid_work_key(wk) => wk.to_string(),
        Some(bad) => return fail(format!("Invalid workKey '{bad}'")),
        None => format!("automation:{}", slugify(stem)),
    };
    json!({
        "fileName": file_name,
        "automation": {
            "name": name,
            "description": jstr(&fm_val, "description"),
            "trigger": trigger,
            "action": action,
            "guards": default_guards_value(fm_val.get("guards")),
            "workKey": work_key,
        },
        "error": Value::Null,
        "fullPermissions": jstr(&action, "autonomy") == Some("full"),
    })
}

fn u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

pub fn extract_zip_markdown_files(bytes: &[u8]) -> Result<Vec<(String, String)>, String> {
    if bytes.len() < 22 {
        return Err("Invalid zip archive".to_string());
    }
    if bytes.len() > MAX_IMPORT_ZIP_BYTES {
        return Err("Zip exceeds 1 MB limit".to_string());
    }
    let eocd = (bytes.len().saturating_sub(65_557)..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&i| &bytes[i..i + 4] == b"PK\x05\x06")
        .ok_or_else(|| "Invalid zip archive".to_string())?;
    let entries = u16_le(bytes, eocd + 10) as usize;
    if entries > MAX_IMPORT_ZIP_ENTRIES {
        return Err(format!(
            "Zip exceeds maximum of {MAX_IMPORT_ZIP_ENTRIES} entries"
        ));
    }
    let (cd_size, cd_off) = (
        u32_le(bytes, eocd + 12) as usize,
        u32_le(bytes, eocd + 16) as usize,
    );
    if cd_off.saturating_add(cd_size) > bytes.len() {
        return Err("Corrupt zip central directory".to_string());
    }
    let (mut cur, mut out) = (cd_off, Vec::new());
    for _ in 0..entries {
        if cur + 46 > cd_off + cd_size || &bytes[cur..cur + 4] != b"PK\x01\x02" {
            return Err("Corrupt zip central header".to_string());
        }
        let (method, comp_size) = (u16_le(bytes, cur + 10), u32_le(bytes, cur + 20) as usize);
        let (nl, el, cl) = (
            u16_le(bytes, cur + 28) as usize,
            u16_le(bytes, cur + 30) as usize,
            u16_le(bytes, cur + 32) as usize,
        );
        let lfh_off = u32_le(bytes, cur + 42) as usize;
        let name_end = cur + 46 + nl;
        if name_end > bytes.len() {
            return Err("Corrupt zip entry name".to_string());
        }
        let ename = String::from_utf8_lossy(&bytes[cur + 46..name_end]).into_owned();
        cur = name_end + el + cl;
        if ename.ends_with('/')
            || ename.starts_with("__MACOSX/")
            || !ename.to_ascii_lowercase().ends_with(".md")
        {
            continue;
        }
        if method != 0 {
            return Err(
                "Compressed zip entries are not supported; upload .md files or an uncompressed zip"
                    .to_string(),
            );
        }
        if lfh_off + 30 > bytes.len() || &bytes[lfh_off..lfh_off + 4] != b"PK\x03\x04" {
            return Err("Corrupt zip local header".to_string());
        }
        let start = lfh_off
            + 30
            + u16_le(bytes, lfh_off + 26) as usize
            + u16_le(bytes, lfh_off + 28) as usize;
        let end = start.saturating_add(comp_size);
        if end > bytes.len() {
            return Err("Corrupt zip entry data".to_string());
        }
        let content = String::from_utf8(bytes[start..end].to_vec())
            .map_err(|_| format!("Zip entry '{ename}' is not valid UTF-8"))?;
        out.push((
            ename.rsplit('/').next().unwrap_or(&ename).to_string(),
            content,
        ));
    }
    Ok(out)
}

pub fn extract_import_source_files(source: &Value) -> Result<Vec<(String, String)>, String> {
    let mut raw = Vec::new();
    if let Some(files) = source.get("files").and_then(Value::as_array) {
        if files.len() > MAX_IMPORT_FILES {
            return Err(format!("Cannot import more than {MAX_IMPORT_FILES} files"));
        }
        for (idx, f) in files.iter().enumerate() {
            let name = jstr(f, "name")
                .filter(|s| s.len() <= 255)
                .ok_or_else(|| format!("Import file #{idx} requires a valid name"))?
                .to_string();
            let content = f
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("Import file '{name}' requires string content"))?
                .to_string();
            raw.push((name, content));
        }
    }
    if let Some(zip_b64) = jstr(source, "zipBase64") {
        let bytes =
            decode_base64(zip_b64).ok_or_else(|| "Invalid zipBase64 payload".to_string())?;
        raw.extend(extract_zip_markdown_files(&bytes)?);
    }
    if let Some(text) = jstr(source, "text") {
        let hint = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("name:"))
            .map(|s| s.trim().trim_matches('"').trim_matches('\''))
            .filter(|s| !s.is_empty())
            .unwrap_or("pasted");
        raw.push((
            format!("{}.md", slugify(hint)),
            source["text"].as_str().unwrap_or(text).to_string(),
        ));
    }
    if raw.is_empty() {
        return Err("Pass files, a zip or pasted text".to_string());
    }
    if raw.len() > MAX_IMPORT_FILES {
        return Err(format!("Cannot import more than {MAX_IMPORT_FILES} files"));
    }
    let (mut total_chars, mut seen, mut out) =
        (0usize, HashSet::new(), Vec::with_capacity(raw.len()));
    for (name, content) in raw {
        if content.len() > MAX_IMPORT_FILE_CHARS {
            return Err(format!("File '{name}' exceeds 128 KB limit"));
        }
        total_chars = total_chars.saturating_add(content.len());
        if total_chars > MAX_IMPORT_TOTAL_CHARS {
            return Err("Import exceeds 1 MB total character limit".to_string());
        }
        let candidate = if seen.insert(name.clone()) {
            name
        } else {
            let (stem, ext) = name
                .rsplit_once('.')
                .map_or((name.as_str(), ""), |(s, e)| (s, e));
            let mut n = 2usize;
            loop {
                let next = if ext.is_empty() {
                    format!("{stem} ({n})")
                } else {
                    format!("{stem} ({n}).{ext}")
                };
                if seen.insert(next.clone()) {
                    break next;
                }
                n += 1;
            }
        };
        out.push((candidate, content));
    }
    Ok(out)
}

pub fn preview_sharing_source(source: &Value) -> Result<Vec<Value>, String> {
    Ok(extract_import_source_files(source)?
        .into_iter()
        .map(|(n, c)| parse_markdown_automation_item(&n, &c))
        .collect())
}

pub fn import_sharing_source(
    db: &DeskDb,
    source: &Value,
    project_id: Option<&str>,
    select: Option<&[String]>,
    actor: &str,
) -> Result<(Vec<Value>, Vec<Value>), DbError> {
    let items = preview_sharing_source(source).map_err(|msg| bad_db("invalid_request", msg))?;
    let target = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(pid) => json!({ "type": "project", "projectId": pid }),
        None => json!({ "type": "all_projects" }),
    };
    let (mut created, mut failed) = (Vec::new(), Vec::new());
    for item in items {
        let fname = item["fileName"].as_str().unwrap_or_default().to_string();
        if let Some(sel) = select
            && !sel.iter().any(|s| s == &fname)
        {
            continue;
        }
        if let Some(err) = item["error"].as_str() {
            failed.push(json!({ "fileName": fname, "error": err }));
            continue;
        }
        let d = &item["automation"];
        if let Err((_, msg)) =
            crate::timezone::validate_local_cron_trigger_timezone(&d["trigger"], None, true)
        {
            failed.push(json!({ "fileName": fname, "error": msg }));
            continue;
        }
        let rec = db.create_automation_with_actor(
            &json!({
                "name": d["name"], "description": d["description"], "enabled": false,
                "source": "database", "createdBy": "import", "trigger": d["trigger"],
                "action": d["action"], "target": target, "guards": d["guards"], "workKey": d["workKey"],
            }),
            actor,
        )?;
        created.push(automation_to_list_item(db, &rec, None)?);
    }
    Ok((created, failed))
}

pub fn rewrite_automation_link_url(raw_url: &str) -> Result<(String, bool), String> {
    let parsed = Url::parse(raw_url).map_err(|_| "Invalid URL".to_string())?;
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    if host == "github.com" && segs.len() >= 5 && segs[2] == "blob" {
        return Ok((
            format!(
                "https://raw.githubusercontent.com/{}/{}/{}",
                segs[0],
                segs[1],
                segs[3..].join("/")
            ),
            false,
        ));
    }
    if host == "gist.github.com" && !segs.is_empty() {
        let gid = if segs.len() >= 2 && segs[1] != "raw" {
            segs[1]
        } else {
            segs[0]
        };
        if !gid.is_empty()
            && gid
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Ok((format!("https://api.github.com/gists/{gid}"), true));
        }
    }
    Ok((raw_url.to_string(), false))
}

fn json_item_to_markdown(item: &Value) -> String {
    let name = jstr(item, "name").unwrap_or("automation");
    let trigger = normalize_trigger_for_contract(item.get("trigger").unwrap_or(&Value::Null));
    let action = item.get("action").unwrap_or(&Value::Null);
    let prompt = jstr(action, "prompt")
        .or_else(|| jstr(action, "message"))
        .or_else(|| jstr(action, "text"))
        .unwrap_or(name);
    let act_kind = match jstr(action, "type") {
        Some("message_pm") => "message_pm",
        Some("triage") => "triage",
        _ => "start_session",
    };
    let mut lines = vec![
        format!("name: {}", serde_json::to_string(name).unwrap_or_default()),
        format!("trigger: {trigger}"),
        format!("action: {act_kind}"),
    ];
    if let Some(desc) = jstr(item, "description") {
        lines.push(format!(
            "description: {}",
            serde_json::to_string(desc).unwrap_or_default()
        ));
    }
    if let Some(wk) = jstr(item, "workKey") {
        lines.push(format!(
            "workKey: {}",
            serde_json::to_string(wk).unwrap_or_default()
        ));
    }
    format!("---\n{}\n---\n{prompt}\n", lines.join("\n"))
}

pub fn parse_downloaded_link_payload(
    url: &str,
    is_gist_api: bool,
    content_type: &str,
    body: &[u8],
) -> Result<(Value, Vec<Value>), String> {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("text/html") || ct.contains("application/xhtml+xml") {
        return Err(
            "Web pages cannot be imported; link to a raw .md, .zip, GitHub file, or gist"
                .to_string(),
        );
    }
    let files: Vec<Value> = if is_gist_api {
        let gist: Value =
            serde_json::from_slice(body).map_err(|_| "Invalid gist response".to_string())?;
        let map = gist
            .get("files")
            .and_then(Value::as_object)
            .ok_or_else(|| "Gist has no files".to_string())?;
        let mut out = Vec::new();
        for (fname, fobj) in map {
            if fname.to_ascii_lowercase().ends_with(".md") {
                if fobj.get("truncated").and_then(Value::as_bool) == Some(true) {
                    return Err(format!("Gist file '{fname}' is truncated"));
                }
                if let Some(content) = fobj.get("content").and_then(Value::as_str) {
                    out.push(json!({ "name": fname, "content": content }));
                }
            }
        }
        if out.is_empty() {
            return Err("Gist contains no .md automation files".to_string());
        }
        out
    } else if body.starts_with(b"PK\x03\x04") || body.starts_with(b"PK\x05\x06") {
        extract_zip_markdown_files(body)?
            .into_iter()
            .map(|(n, c)| json!({ "name": n, "content": c }))
            .collect()
    } else {
        let text = std::str::from_utf8(body)
            .map_err(|_| "Downloaded file is not UTF-8 text".to_string())?;
        let lower = text.trim_start().to_ascii_lowercase();
        if lower.starts_with("<!doctype") || lower.starts_with("<html") {
            return Err(
                "Web pages cannot be imported; link to a raw .md, .zip, GitHub file, or gist"
                    .to_string(),
            );
        }
        if (lower.starts_with('{') || lower.starts_with('['))
            && let Ok(val) = serde_json::from_str::<Value>(text)
            && let Ok(json_items) = extract_import_items(&val)
        {
            json_items.iter().map(|it| json!({ "name": format!("{}.md", slugify(jstr(it, "name").unwrap_or("automation"))), "content": json_item_to_markdown(it) })).collect()
        } else {
            let last = Url::parse(url)
                .ok()
                .and_then(|u| {
                    u.path_segments()
                        .and_then(|mut s| s.rfind(|p| !p.is_empty()).map(ToString::to_string))
                })
                .unwrap_or_else(|| "shared.md".into());
            let name = if last.to_ascii_lowercase().ends_with(".md") {
                last
            } else {
                format!("{}.md", slugify(&last))
            };
            vec![json!({ "name": name, "content": text })]
        }
    };
    let source = json!({ "files": files });
    let items = preview_sharing_source(&source)?;
    Ok((source, items))
}

pub fn extract_import_items(payload: &Value) -> Result<Vec<Value>, String> {
    let items: Vec<Value> = if let Some(arr) = payload.as_array() {
        arr.clone()
    } else if let Some(arr) = payload.get("automations").and_then(Value::as_array) {
        arr.clone()
    } else if payload
        .as_object()
        .is_some_and(|o| o.get("name").and_then(Value::as_str).is_some())
    {
        vec![payload.clone()]
    } else {
        return Err("Expected a JSON array, an object with an automations array, or a single automation object".to_string());
    };
    if items.is_empty() || items.len() > MAX_IMPORT_ITEMS {
        return Err(format!(
            "Automation import must contain 1 to {MAX_IMPORT_ITEMS} items"
        ));
    }
    for (idx, item) in items.iter().enumerate() {
        if jstr(item, "name").is_none() {
            return Err(format!("Automation item #{idx} requires a non-empty name"));
        }
        if let Some(trig) = item.get("trigger") {
            validate_trigger_spec(trig).map_err(|e| format!("Automation item #{idx}: {e}"))?;
        }
        if let Some(guards) = item.get("guards") {
            validate_guards_spec(guards).map_err(|e| format!("Automation item #{idx}: {e}"))?;
        }
    }
    Ok(items)
}

pub fn validate_trigger_spec(trigger: &Value) -> Result<(), String> {
    if jstr(trigger, "type")
        .unwrap_or("manual")
        .eq_ignore_ascii_case("cron")
    {
        let expr = jstr(trigger, "cron")
            .or_else(|| jstr(trigger, "expression"))
            .ok_or_else(|| "cron trigger requires a cron expression".to_string())?;
        ParsedCron::parse(expr)?;
    }
    Ok(())
}

pub use crate::automation_scope::resolve_effective_project_id;

fn neutralize_template_delimiters(raw: &str) -> String {
    let mut out = raw.to_string();
    while out.contains("{{") || out.contains("}}") {
        out = out.replace("{{", "{ {").replace("}}", "} }");
    }
    out
}

fn is_invisible_or_bidi_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202F}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

fn strip_unsafe_event_chars(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars));
    let mut count = 0usize;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for esc in chars.by_ref() {
                    if ('@'..='~').contains(&esc) {
                        break;
                    }
                }
            }
            continue;
        }
        let is_ctrl = ch.is_control() && !matches!(ch, '\n' | '\t');
        if is_invisible_or_bidi_char(ch) || is_ctrl {
            continue;
        }
        out.push(ch);
        count += 1;
        if count >= max_chars {
            break;
        }
    }
    neutralize_template_delimiters(&out)
}

fn resolve_template_value(ctx: &Value, path: &str) -> Option<String> {
    let val = ctx
        .get(path)
        .or_else(|| path.split('.').try_fold(ctx, |c, s| c.get(s)))?;
    match val {
        Value::String(s) => Some(neutralize_template_delimiters(s)),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(arr) => Some(
            arr.iter()
                .filter_map(|i| i.as_str().or_else(|| i.get("name").and_then(Value::as_str)))
                .map(neutralize_template_delimiters)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Value::Object(_) => Some(neutralize_template_delimiters(&val.to_string())),
        Value::Null => None,
    }
}

fn render_template_placeholders(template: &str, ctx: &Value) -> String {
    let (mut out, mut rest) = (String::with_capacity(template.len()), template);
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = after[..end].trim();
        let ok_key = !key.is_empty()
            && !key
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '{' | '}'));
        match ok_key.then(|| resolve_template_value(ctx, key)).flatten() {
            Some(rep) => out.push_str(&rep),
            None => out.push_str(&rest[start..start + 4 + end]),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn build_default_template_context_with_rule(
    project_name: Option<&str>,
    tz_name: Option<&str>,
    now_ms: i64,
    is_local: bool,
) -> Value {
    let dt_utc = chrono::DateTime::from_timestamp_millis(now_ms).unwrap_or_else(chrono::Utc::now);
    let (date_str, time_str) = if is_local {
        let tz = crate::timezone::CronTimezone::resolve_local(tz_name).unwrap_or(
            crate::timezone::CronTimezone::Fixed(
                chrono::FixedOffset::east_opt(0).expect("UTC offset"),
            ),
        );
        (
            tz.format_local(dt_utc, "%Y-%m-%d"),
            tz.format_local(dt_utc, "%H:%M"),
        )
    } else {
        let offset = crate::schedule::resolve_timezone_offset(tz_name, 0);
        let dt = dt_utc.with_timezone(&offset);
        (
            dt.format("%Y-%m-%d").to_string(),
            dt.format("%H:%M").to_string(),
        )
    };
    let mut map = Map::new();
    map.insert("date".to_string(), json!(date_str));
    map.insert("time".to_string(), json!(time_str));
    if let Some(name) = project_name.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert("project".to_string(), json!({ "name": name }));
    }
    Value::Object(map)
}

fn merge_prompt_context(defaults: &Value, trigger_context: Option<&Value>) -> Value {
    let mut merged = defaults.as_object().cloned().unwrap_or_default();
    if let Some(src) = trigger_context.and_then(Value::as_object) {
        for (k, v) in src {
            if k == "project"
                && let (Some(Value::Object(dst_proj)), Some(src_proj)) =
                    (merged.get_mut("project"), v.as_object())
            {
                for (pk, pv) in src_proj {
                    dst_proj.insert(pk.clone(), pv.clone());
                }
                continue;
            }
            merged.insert(k.clone(), v.clone());
        }
    }
    Value::Object(merged)
}

fn resolved_triage_policy_json(action: &Value, project_autonomy_mode: Option<&str>) -> Value {
    let policy = action.get("policy").and_then(Value::as_object);
    let labels_obj = policy
        .and_then(|p| p.get("labels"))
        .and_then(Value::as_object);
    let label_list = |key: &str, default_val: &str| -> Vec<String> {
        let parsed: Vec<String> = labels_obj
            .and_then(|l| l.get(key))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| strip_unsafe_event_chars(s, 64))
            .collect();
        if parsed.is_empty() {
            vec![default_val.to_string()]
        } else {
            parsed
        }
    };
    let comment = policy
        .and_then(|p| p.get("comment"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let close_rejected = policy
        .and_then(|p| p.get("closeRejected"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let requested_auto_start = policy
        .and_then(|p| p.get("autoStart"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let project_blocks_auto_start = project_autonomy_mode.is_some_and(|m| {
        matches!(
            m.trim().to_ascii_lowercase().as_str(),
            "manual" | "read_only" | "readonly"
        )
    });
    let mut out = json!({
        "labels": {
            "ready": label_list("ready", "triage:ready"),
            "needs_info": label_list("needs_info", "needs-info"),
            "unsafe": label_list("unsafe", "triage:unsafe"),
            "out_of_scope": label_list("out_of_scope", "out-of-scope"),
            "duplicate": label_list("duplicate", "duplicate"),
        },
        "comment": comment,
        "closeRejected": close_rejected,
        "autoStart": requested_auto_start && !project_blocks_auto_start,
    });
    for k in ["provider", "model", "autonomy"] {
        if let Some(v) = policy
            .and_then(|p| p.get(k))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out[k] = json!(strip_unsafe_event_chars(v, 128));
        }
    }
    out
}

fn build_triage_prompt(
    auto: &AutomationRecord,
    trigger_context: Option<&Value>,
    merged_ctx: &Value,
    project_autonomy_mode: Option<&str>,
) -> String {
    let policy_json = resolved_triage_policy_json(&auto.action, project_autonomy_mode);
    let mut parts = vec![render_template_placeholders(
        "Triage the GitHub issue for {{project.name}} and report the decision via POST /api/automations/triage/report.",
        merged_ctx,
    )];
    parts.push(format!("Triage policy: {policy_json}"));
    if let Some(instructions) = jstr(&auto.action, "instructions") {
        let rendered_ins = render_template_placeholders(instructions, merged_ctx);
        parts.push(format!("Additional instructions: {rendered_ins}"));
    }
    if let Some(ctx) = trigger_context.filter(|c| !c.is_null()) {
        let s = serde_json::to_string(ctx).unwrap_or_default();
        if !s.is_empty() && s != "{}" {
            parts.push(format!("Trigger context: {s}"));
        }
    }
    parts.join("\n\n")
}

fn build_automation_prompt_with_defaults(
    auto: &AutomationRecord,
    trigger_context: Option<&Value>,
    defaults: &Value,
    project_autonomy_mode: Option<&str>,
) -> String {
    let merged = merge_prompt_context(defaults, trigger_context);
    if jstr(&auto.action, "type") == Some("triage") {
        return build_triage_prompt(auto, trigger_context, &merged, project_autonomy_mode);
    }
    let base = jstr(&auto.action, "prompt")
        .or_else(|| jstr(&auto.action, "text"))
        .or_else(|| jstr(&auto.action, "message"))
        .or_else(|| jstr(&auto.action, "command"))
        .or_else(|| {
            auto.description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(&auto.name);
    let rendered = render_template_placeholders(base, &merged);
    let Some(ctx) = trigger_context.filter(|c| !c.is_null()) else {
        return rendered;
    };
    let s = serde_json::to_string(ctx).unwrap_or_default();
    if s.is_empty() || s == "{}" {
        rendered
    } else {
        format!("{rendered}\n\nTrigger context: {s}")
    }
}

#[cfg(test)]
fn build_automation_prompt(auto: &AutomationRecord, trigger_context: Option<&Value>) -> String {
    let defaults = build_default_template_context_with_rule(None, None, now_millis(), false);
    build_automation_prompt_with_defaults(auto, trigger_context, &defaults, None)
}

fn resolve_automation_provider(
    auto: &AutomationRecord,
    settings: &Value,
) -> Result<String, DbError> {
    let policy_provider = (jstr(&auto.action, "type") == Some("triage"))
        .then(|| auto.action.get("policy").and_then(|p| jstr(p, "provider")))
        .flatten();
    let requested = jstr(&auto.action, "provider")
        .or(policy_provider)
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            crate::policy_shadow::resolve_default_provider_for_kind(
                crate::policy_shadow::DefaultProviderKind::Automation,
                settings,
            )
        });
    new_session_provider_id(&requested)
}

fn should_stop_untouched_waiting_session(
    db: &DeskDb,
    realtime: Option<&Batch4State>,
    session_id: &str,
) -> bool {
    if realtime.is_some_and(|rt| rt.pty_sessions.has_live_terminal(session_id)) {
        return false;
    }
    let untouched_queued = db
        .get_session(session_id)
        .is_ok_and(|sess| sess.status == "queued");
    let has_turns = db
        .with_conn(|sql_conn| {
            let count: i64 = sql_conn.query_row(
                "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                [session_id],
                |r| r.get(0),
            )?;
            Ok(count > 0)
        })
        .unwrap_or(true);
    if realtime.is_some_and(|rt| rt.pty_sessions.has_live_terminal(session_id)) {
        return false;
    }
    untouched_queued && !has_turns
}

fn cleanup_unused_new_session(db: &DeskDb, created_new_session: bool, session_id: &str) {
    if created_new_session {
        let _ = db.delete_session(session_id, |_| None);
    }
}

fn session_has_active_turn(db: &DeskDb, state: &SessionRuntimeState, session_id: &str) -> bool {
    let has_handle = state
        .active_turns
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(session_id);
    if has_handle {
        return true;
    }
    db.with_conn(|sql_conn| {
        let count: i64 = sql_conn.query_row(
            "SELECT COUNT(*) FROM turns WHERE session_id = ?1 AND status IN ('queued', 'starting', 'running', 'waiting')",
            [session_id],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    })
    .unwrap_or(true)
}

fn terminal_status_for_event(
    event_type: &str,
    payload: &Value,
) -> Option<(&'static str, Option<Value>)> {
    match event_type {
        "agent.turn.completed" | "turn.completed" => {
            if payload.get("interrupted").and_then(Value::as_bool) == Some(true) {
                let stop_reason = jstr(payload, "reason")
                    .or_else(|| jstr(payload, "stopReason"))
                    .or_else(|| payload.get("turn").and_then(|t| jstr(t, "stopReason")));
                let err_val = payload
                    .get("error")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .or_else(|| {
                        payload
                            .get("turn")
                            .and_then(|t| t.get("error"))
                            .filter(|v| !v.is_null())
                            .cloned()
                    })
                    .or_else(|| stop_reason.map(|code| json!({ "code": code })));
                Some(("cancelled", err_val))
            } else {
                Some(("completed", None))
            }
        }
        "agent.turn.failed" | "turn.failed" => Some((
            "failed",
            Some(
                payload
                    .get("error")
                    .cloned()
                    .unwrap_or_else(|| json!({ "message": "Automation turn failed" })),
            ),
        )),
        "agent.turn.cancelled" | "turn.cancelled" => {
            Some(("cancelled", payload.get("error").cloned()))
        }
        _ => None,
    }
}

fn terminal_status_for_turn(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<(&'static str, Option<Value>)>, DbError> {
    if turn_id.is_empty() {
        return Ok(None);
    }
    let Some(turn) = db
        .list_turns(session_id)?
        .into_iter()
        .find(|t| t.id == turn_id)
    else {
        return Ok(None);
    };
    let terminal = match turn.status.as_str() {
        "completed" => Some(("completed", None)),
        "failed" => Some((
            "failed",
            Some(
                turn.error
                    .unwrap_or_else(|| json!({ "message": "Automation turn failed" })),
            ),
        )),
        "cancelled" => Some(("cancelled", turn.error)),
        "interrupted" => {
            let err = turn.error.or_else(|| {
                turn.stop_reason
                    .as_deref()
                    .map(|code| json!({ "code": code }))
            });
            Some(("cancelled", err))
        }
        _ => None,
    };
    Ok(terminal)
}

async fn settle_watched_run(
    watch_db: &Arc<DeskDb>,
    watch_rt: &Arc<Batch4State>,
    watch_runtime: &AutomationRuntime,
    watch_rid: &str,
    watch_sid: &str,
    final_status: &str,
    err_val: Option<Value>,
) -> bool {
    let (rid, sid, st) = (
        watch_rid.to_string(),
        watch_sid.to_string(),
        final_status.to_string(),
    );
    let outcome = run_db_err(watch_db, move |db| {
        let (rec, changed) = db.update_automation_run_state_checked(
            &rid,
            AutomationRunStateUpdate {
                status: &st,
                session_id: Some(&sid),
                clear_session_id: false,
                error: err_val.as_ref(),
                finished: true,
                release_admission: true,
                expected_status: None,
                active_only: true,
            },
        )?;
        Ok(changed.then_some(rec.automation_id))
    })
    .await;
    match outcome {
        Ok(finished_auto_id) => {
            if let Some(auto_id) = finished_auto_id {
                sync_db_events_and_notify(watch_db, watch_rt).await;
                spawn_promote_next_waiting_run(watch_runtime, auto_id);
            }
            true
        }
        Err(DbError::NotFound {
            code: "automation_run_not_found",
            ..
        }) => true,
        Err(err) => {
            eprintln!("failed to settle automation run {watch_rid}: {err}");
            false
        }
    }
}

async fn try_settle_from_turn_db(
    watch_db: &Arc<DeskDb>,
    watch_rt: &Arc<Batch4State>,
    watch_runtime: &AutomationRuntime,
    watch_rid: &str,
    watch_sid: &str,
    watch_turn_id: &str,
) -> bool {
    let sid_c = watch_sid.to_string();
    let tid_c = watch_turn_id.to_string();
    match run_db_err(watch_db, move |db| {
        terminal_status_for_turn(db, &sid_c, &tid_c)
    })
    .await
    {
        Ok(Some((final_status, err_val))) => {
            settle_watched_run(
                watch_db,
                watch_rt,
                watch_runtime,
                watch_rid,
                watch_sid,
                final_status,
                err_val,
            )
            .await
        }
        Ok(None) => false,
        Err(err) => {
            eprintln!("failed to read turn state for automation run {watch_rid}: {err}");
            false
        }
    }
}

fn event_matches_turn(payload: &Value, expected_turn_id: &str) -> bool {
    if expected_turn_id.is_empty() {
        return false;
    }
    jstr(payload, "turnId").or_else(|| payload.get("turn").and_then(|t| jstr(t, "id")))
        == Some(expected_turn_id)
}

struct WatchRunParams {
    db: Arc<DeskDb>,
    rt: Arc<Batch4State>,
    runtime: AutomationRuntime,
    run_id: String,
    session_id: String,
    turn_id: String,
    rx: broadcast::Receiver<crate::event_hub::RealtimeEvent>,
    timeout: Duration,
    poll_every: Duration,
}

async fn settle_watched_run_with_retry(
    watch_db: &Arc<DeskDb>,
    watch_rt: &Arc<Batch4State>,
    watch_runtime: &AutomationRuntime,
    watch_rid: &str,
    watch_sid: &str,
    final_status: &str,
    err_val: Option<Value>,
) -> bool {
    for attempt in 0..RUN_WATCHER_FINAL_SETTLE_ATTEMPTS {
        if settle_watched_run(
            watch_db,
            watch_rt,
            watch_runtime,
            watch_rid,
            watch_sid,
            final_status,
            err_val.clone(),
        )
        .await
        {
            return true;
        }
        if attempt + 1 < RUN_WATCHER_FINAL_SETTLE_ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(RUN_WATCHER_FINAL_SETTLE_RETRY_MS)).await;
        }
    }
    eprintln!(
        "giving up settling automation run {watch_rid} after {RUN_WATCHER_FINAL_SETTLE_ATTEMPTS} attempts"
    );
    false
}

async fn settle_final_on_exit(
    watch_db: &Arc<DeskDb>,
    watch_rt: &Arc<Batch4State>,
    watch_runtime: &AutomationRuntime,
    watch_rid: &str,
    watch_sid: &str,
    watch_turn_id: &str,
    pending_event_settle: Option<(&'static str, Option<Value>)>,
) {
    if let Some((final_status, err_val)) = pending_event_settle {
        let _ = settle_watched_run_with_retry(
            watch_db,
            watch_rt,
            watch_runtime,
            watch_rid,
            watch_sid,
            final_status,
            err_val,
        )
        .await;
        return;
    }
    for attempt in 0..RUN_WATCHER_FINAL_SETTLE_ATTEMPTS {
        let sid_c = watch_sid.to_string();
        let tid_c = watch_turn_id.to_string();
        match run_db_err(watch_db, move |db| {
            terminal_status_for_turn(db, &sid_c, &tid_c)
        })
        .await
        {
            Ok(Some((final_status, err_val))) => {
                let _ = settle_watched_run_with_retry(
                    watch_db,
                    watch_rt,
                    watch_runtime,
                    watch_rid,
                    watch_sid,
                    final_status,
                    err_val,
                )
                .await;
                return;
            }
            Ok(None) => return,
            Err(err) => {
                eprintln!("failed to read turn state for automation run {watch_rid}: {err}");
                if attempt + 1 < RUN_WATCHER_FINAL_SETTLE_ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(RUN_WATCHER_FINAL_SETTLE_RETRY_MS))
                        .await;
                }
            }
        }
    }
    eprintln!(
        "giving up reading terminal turn state for automation run {watch_rid} after {RUN_WATCHER_FINAL_SETTLE_ATTEMPTS} attempts"
    );
}

async fn run_automation_run_watcher(params: WatchRunParams) {
    let WatchRunParams {
        db: watch_db,
        rt: watch_rt,
        runtime: watch_runtime,
        run_id: watch_rid,
        session_id: watch_sid,
        turn_id: watch_turn_id,
        mut rx,
        timeout,
        poll_every,
    } = params;
    let deadline = tokio::time::Instant::now() + timeout;
    let deadline_sleep = tokio::time::sleep_until(deadline);
    tokio::pin!(deadline_sleep);
    let mut poll_interval =
        tokio::time::interval_at(tokio::time::Instant::now() + poll_every, poll_every);
    poll_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending_event_settle: Option<(&'static str, Option<Value>)> = None;
    loop {
        tokio::select! {
            biased;
            _ = &mut deadline_sleep => {
                settle_final_on_exit(
                    &watch_db,
                    &watch_rt,
                    &watch_runtime,
                    &watch_rid,
                    &watch_sid,
                    &watch_turn_id,
                    pending_event_settle,
                )
                .await;
                break;
            }
            _ = poll_interval.tick() => {
                if let Some((final_status, err_val)) = pending_event_settle.clone() {
                    if settle_watched_run(
                        &watch_db,
                        &watch_rt,
                        &watch_runtime,
                        &watch_rid,
                        &watch_sid,
                        final_status,
                        err_val,
                    )
                    .await
                    {
                        break;
                    }
                } else if try_settle_from_turn_db(
                    &watch_db,
                    &watch_rt,
                    &watch_runtime,
                    &watch_rid,
                    &watch_sid,
                    &watch_turn_id,
                )
                .await
                {
                    break;
                }
            }
            recv = rx.recv() => {
                match recv {
                    Ok(ev)
                        if ev.session_id.as_deref() == Some(watch_sid.as_str())
                            && event_matches_turn(&ev.payload, &watch_turn_id) =>
                    {
                        if let Some((final_status, err_val)) =
                            terminal_status_for_event(&ev.event_type, &ev.payload)
                        {
                            if settle_watched_run(
                                &watch_db,
                                &watch_rt,
                                &watch_runtime,
                                &watch_rid,
                                &watch_sid,
                                final_status,
                                err_val.clone(),
                            )
                            .await
                            {
                                break;
                            }
                            pending_event_settle = Some((final_status, err_val));
                        }
                    }
                    Ok(ev)
                        if ev.session_id.as_deref() == Some(watch_sid.as_str())
                            && terminal_status_for_event(&ev.event_type, &ev.payload).is_some()
                            && pending_event_settle.is_none() =>
                    {
                        if try_settle_from_turn_db(
                            &watch_db,
                            &watch_rt,
                            &watch_runtime,
                            &watch_rid,
                            &watch_sid,
                            &watch_turn_id,
                        )
                        .await
                        {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if pending_event_settle.is_none()
                            && try_settle_from_turn_db(
                                &watch_db,
                                &watch_rt,
                                &watch_runtime,
                                &watch_rid,
                                &watch_sid,
                                &watch_turn_id,
                            )
                            .await
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        settle_final_on_exit(
                            &watch_db,
                            &watch_rt,
                            &watch_runtime,
                            &watch_rid,
                            &watch_sid,
                            &watch_turn_id,
                            pending_event_settle,
                        )
                        .await;
                        break;
                    }
                }
            }
        }
    }
}

async fn fail_admitted_run(
    runtime: &AutomationRuntime,
    run_id: &str,
    reason: &DbError,
) -> Result<AutomationRunRecord, DbError> {
    let error = json!({ "message": reason.to_string() });
    let mut locked_sid: Option<String> = None;
    let mut session_guard: Option<tokio::sync::OwnedMutexGuard<()>> = None;
    loop {
        let rid_r = run_id.to_string();
        let current = run_db_err(&runtime.db, move |conn| conn.get_automation_run(&rid_r)).await?;
        if !is_active_run_status(&current.status) {
            drop(session_guard);
            return Ok(current);
        }
        if current.session_id != locked_sid {
            drop(session_guard.take());
            locked_sid = current.session_id.clone();
            if let Some(sid) = locked_sid.as_deref() {
                session_guard = Some(runtime.state.session_lock(sid).lock_owned().await);
            }
            continue;
        }
        let rid = run_id.to_string();
        let expected_status = current.status.clone();
        let err_clone = error.clone();
        let rt_for_check = Arc::clone(&runtime.realtime);
        let (failed, changed) = run_db_err(&runtime.db, move |db| {
            let (failed, changed) = db.update_automation_run_state_checked(
                &rid,
                AutomationRunStateUpdate {
                    status: "failed",
                    session_id: None,
                    clear_session_id: false,
                    error: Some(&err_clone),
                    finished: true,
                    release_admission: true,
                    expected_status: Some(expected_status.as_str()),
                    active_only: true,
                },
            )?;
            if changed
                && let Some(waiting_session_id) = failed.session_id.as_deref()
                && should_stop_untouched_waiting_session(
                    db,
                    Some(&rt_for_check),
                    waiting_session_id,
                )
            {
                db.append_session_turn_with_model(
                    waiting_session_id,
                    "stop",
                    &json!({}),
                    None,
                    &TurnEffortPatch::default(),
                    TurnOrigin::Host,
                )?;
            }
            Ok((failed, changed))
        })
        .await?;
        if !changed && is_active_run_status(&failed.status) {
            continue;
        }
        drop(session_guard);
        return Ok(failed);
    }
}

pub async fn execute_manual_automation_run(
    runtime: &AutomationRuntime,
    automation_id: &str,
    project_id: Option<&str>,
    conflict: Option<&Value>,
    force_flag: bool,
    context: Option<&Value>,
    actor: &str,
) -> Result<ManualRunOutcome, AutomationExecuteError> {
    let actor_grant = crate::policy_shadow::elevation_grant_for_actor(actor);
    let resolution = conflict.and_then(|c| jstr(c, "resolution").or_else(|| jstr(c, "action")));
    match resolution {
        Some("force") => {
            if !force_flag && conflict.and_then(|c| jstr(c, "reason")).is_none() {
                return Err(bad_db(
                    "missing_force_reason",
                    "Force resolution requires a non-empty reason",
                )
                .into());
            }
        }
        Some("skip") => {
            let (aid, pid_opt) = (
                automation_id.to_string(),
                project_id.map(ToString::to_string),
            );
            let run = run_db_err(&runtime.db, move |db| {
                let auto = db.get_automation(&aid)?;
                let eff = resolve_effective_project_id(db, &auto, pid_opt.as_deref());
                db.create_automation_run_with_details(run_spec(
                    &auto.id,
                    eff.as_deref(),
                    "manual",
                    "skipped",
                    None,
                    Some("conflict_skip"),
                    None,
                ))
            })
            .await?;
            return Ok(ManualRunOutcome::Skipped(run));
        }
        Some("join") => {
            let sid = conflict
                .and_then(|c| jstr(c, "sessionId"))
                .ok_or_else(|| {
                    bad_db(
                        "invalid_conflict_action",
                        "Join resolution requires sessionId",
                    )
                })?
                .to_string();
            return Ok(ManualRunOutcome::Joined { session_id: sid });
        }
        Some("wait") => {
            let (aid, pid_opt) = (
                automation_id.to_string(),
                project_id.map(ToString::to_string),
            );
            let wait_data_dir = runtime.data_dir.clone();
            let wait_host_mode = runtime.state.current_host_mode();
            let wait_db = Arc::clone(&runtime.db);
            let wait_data_dir_for_db = wait_data_dir.clone();
            let wait_provider_update = Arc::clone(&runtime.state.env.provider_update);
            let wait_state = Arc::clone(&runtime.state);
            let wait_res = run_db_err(&runtime.db, move |db| {
                let auto = db.get_automation(&aid)?;
                let eff = resolve_effective_project_id(db, &auto, pid_opt.as_deref());
                let settings = af_desk_db::read_settings_json(&wait_data_dir_for_db);
                let global_paused =
                    crate::policy_shadow::read_automations_globally_paused(&settings);
                let project_paused = match eff.as_deref() {
                    Some(pid) => db.is_automation_project_paused(&auto.id, pid)?,
                    None => false,
                };
                let resolved_provider = resolve_automation_provider(&auto, &settings)?;
                let requested_model = jstr(&auto.action, "model").map(ToString::to_string);
                let requested_account = jstr(&auto.action, "accountId").map(ToString::to_string);
                let (auto_autonomy_input, auto_grant) =
                    crate::policy_shadow::build_automation_autonomy_input(
                        db,
                        &settings,
                        &auto,
                        actor_grant,
                        &resolved_provider,
                        requested_model.as_deref(),
                    );
                let auto_write_targets = crate::policy_shadow::resolve_write_targets_input_on_db(
                    db,
                    eff.as_deref(),
                    None,
                    None,
                    &auto_autonomy_input,
                );
                let policy_enforced = match crate::policy_shadow::enforce_provider_policy(
                    crate::policy_shadow::ProviderPolicyParams {
                        db,
                        data_dir: &wait_data_dir_for_db,
                        host_mode: wait_host_mode,
                        scope_paused: global_paused,
                        project_paused,
                        requested_provider: &resolved_provider,
                        requested_model: requested_model.as_deref(),
                        requested_account: requested_account.as_deref(),
                        account_ready: true,
                        backup_accounts: Vec::new(),
                        write_targets: auto_write_targets,
                        autonomy: auto_autonomy_input,
                    },
                ) {
                    Ok(enforced) => enforced,
                    Err(reason) => return Ok(Err(reason)),
                };
                let policy_resolved = policy_enforced.resolved_model;
                if wait_provider_update.is_provider_id_updating(&policy_resolved.provider) {
                    return Err(crate::provider_update::provider_update_in_progress_db_error());
                }
                let effective_model =
                    crate::policy_shadow::resolved_model_for_cli(&policy_resolved);
                let wk = normalize_work_key(auto.work_key.as_deref(), &auto.id);
                let _admission = lock_admission(db, &wait_state)?;
                let behind: Vec<String> = db
                    .find_active_automation_runs(&auto.id, &wk, eff.as_deref())?
                    .into_iter()
                    .map(|r| r.id)
                    .collect();
                let auto_id_for_shadow = auto.id.clone();
                let eff_for_shadow = eff.clone();
                let mut si = json!({
                    "title": format!("[자동화] {}", auto.name),
                    "provider": policy_resolved.provider,
                    "autonomy": policy_enforced.autonomy.as_str(),
                    "startedBy": { "kind": "user" },
                    "startMeta": {
                        "autonomyExplicit": true,
                        "elevationGrant": crate::policy_shadow::elevation_grant_as_str(auto_grant),
                    },
                    "status": "queued"
                });
                if let Some(ref model) = effective_model {
                    si["model"] = json!(model);
                }
                if let Some(ref pid) = eff {
                    si["projectId"] = json!(pid);
                }
                let guards_cfg = parse_and_validate_guards(&auto.guards)
                    .map_err(|msg| bad_db("invalid_guards", msg))?;
                let now_ms = now_millis();
                crate::session_runner::require_start_folder(db, "worker", &si)?;
                let (sess, _) =
                    db.create_session(&si, af_desk_db::UsageInitiatorKind::Automation)?;
                let wait_run_id =
                    match db.try_admit_automation_run(&AutomationAdmissionRequest {
                        automation_id: &auto.id,
                        project_id: eff.as_deref(),
                        triggered_by: "manual",
                        slot_key: None,
                        work_key_override: Some(&wk),
                        session_id: Some(&sess.id),
                        now_ms,
                        max_concurrent: guards_cfg.effective_max_concurrent(false),
                        max_per_day: guards_cfg.max_per_day,
                        quiet_hours_active: false,
                        overlap_policy_skip: guards_cfg.overlap_policy_skip,
                        force: false,
                        allow_when_disabled: true,
                        mode: AutomationAdmissionMode::EnqueueWait,
                        promote_run_id: None,
                        record_skip_run: false,
                    })? {
                        AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
                        AutomationAdmissionOutcome::Denied(audit) => {
                            return Err(bad_db(
                                audit.reason.as_str(),
                                format!("Cannot enqueue waiting run: {}", audit.reason.as_str()),
                            ));
                        }
                    };
                let run = db.get_automation_run(&wait_run_id)?;
                Ok(Ok((
                    run,
                    sess.id,
                    behind,
                    (
                        auto_id_for_shadow,
                        eff_for_shadow,
                        policy_resolved.provider,
                        requested_model,
                        effective_model,
                        auto_autonomy_input,
                        policy_enforced.autonomy,
                        policy_enforced.ask,
                    ),
                )))
            })
            .await?;
            let (run, session_id, behind, wait_shadow) =
                wait_res.map_err(AutomationExecuteError::PolicyDenied)?;
            let (
                shadow_auto_id,
                shadow_eff_pid,
                shadow_provider,
                shadow_req_model,
                shadow_eff_model,
                shadow_autonomy_input,
                shadow_enforced_autonomy,
                shadow_enforced_ask,
            ) = wait_shadow;
            crate::policy_shadow::spawn_shadow_task("automation_run_wait", move || {
                let settings = af_desk_db::read_settings_json(&wait_data_dir);
                let global_paused =
                    crate::policy_shadow::read_automations_globally_paused(&settings);
                let project_paused = shadow_eff_pid.as_deref().is_some_and(|pid| {
                    wait_db
                        .is_automation_project_paused(&shadow_auto_id, pid)
                        .unwrap_or(false)
                });
                let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                    crate::policy_shadow::ProviderShadowParams {
                        db: &wait_db,
                        data_dir: &wait_data_dir,
                        host_mode: wait_host_mode,
                        site: "automation_run_wait",
                        session_id: None,
                        ctx: crate::policy_shadow::ShadowContext {
                            bot_id: None,
                            project_id: shadow_eff_pid,
                            reference_id: Some(shadow_auto_id),
                        },
                        scope_paused: global_paused,
                        project_paused,
                        requested_provider: &shadow_provider,
                        requested_model: shadow_req_model.as_deref(),
                        requested_account: None,
                        account_ready: true,
                        backup_accounts: Vec::new(),
                        write_target: None,
                        requested_autonomy: shadow_autonomy_input.requested,
                        shape_cap: shadow_autonomy_input.shape_cap,
                        parent_cap: shadow_autonomy_input.parent_cap,
                        grant: shadow_autonomy_input.grant,
                        attended: shadow_autonomy_input.attended,
                        is_blackbox: shadow_autonomy_input.is_blackbox,
                        actual: crate::policy_shadow::ActualExecution {
                            will_start: true,
                            deny_reason: None,
                            provider: Some(shadow_provider.clone()),
                            model: shadow_eff_model,
                            account: None,
                            autonomy: Some(shadow_enforced_autonomy),
                            ask: Some(shadow_enforced_ask),
                        },
                    },
                );
            });
            return Ok(ManualRunOutcome::Queued {
                run,
                session_id,
                behind,
            });
        }
        Some(other) => {
            return Err(bad_db(
                "invalid_conflict_action",
                format!("Unsupported conflict resolution: {other}"),
            )
            .into());
        }
        None => {}
    }
    let is_force = force_flag || resolution == Some("force");
    let check_overlap = !is_force;
    let run = execute_automation_run_inner(
        runtime,
        automation_id,
        project_id,
        RunDispatchOpts {
            triggered_by: "manual",
            trigger_context: context,
            slot_work_key: None,
            check_overlap,
            force: is_force,
            allow_when_disabled: true,
            promote_run_id: None,
            now_ms: None,
            actor_grant,
        },
    )
    .await?;
    Ok(ManualRunOutcome::Started(run))
}

pub(crate) async fn promote_waiting_automation_run(
    runtime: &AutomationRuntime,
    run_id: &str,
    actor: &str,
) -> Result<AutomationRunRecord, AutomationExecuteError> {
    let rid = run_id.to_string();
    let actor_owned = actor.to_string();
    let (existing, actor_grant, check_overlap) = run_db_err(&runtime.db, move |db| {
        let run = db.get_automation_run(&rid)?;
        let auto = db.get_automation(&run.automation_id)?;
        let guards_cfg =
            parse_and_validate_guards(&auto.guards).map_err(|msg| bad_db("invalid_guards", msg))?;
        let grant = resolve_waiting_run_grant(db, &run, &actor_owned);
        Ok((run, grant, guards_cfg.overlap_policy_skip))
    })
    .await?;
    execute_automation_run_inner(
        runtime,
        &existing.automation_id,
        existing.project_id.as_deref(),
        RunDispatchOpts {
            triggered_by: &existing.triggered_by,
            trigger_context: None,
            slot_work_key: None,
            check_overlap,
            force: false,
            allow_when_disabled: existing.triggered_by == "manual",
            promote_run_id: Some(run_id),
            now_ms: None,
            actor_grant,
        },
    )
    .await
}

pub async fn execute_automation_run(
    runtime: &AutomationRuntime,
    automation_id: &str,
    project_id: Option<&str>,
    triggered_by: &str,
    trigger_context: Option<&Value>,
    slot_work_key: Option<&str>,
) -> Result<AutomationRunRecord, AutomationExecuteError> {
    execute_automation_run_inner(
        runtime,
        automation_id,
        project_id,
        RunDispatchOpts {
            triggered_by,
            trigger_context,
            slot_work_key,
            check_overlap: false,
            force: false,
            allow_when_disabled: false,
            promote_run_id: None,
            now_ms: None,
            actor_grant: af_protocol::policy::ElevationGrant::Owner,
        },
    )
    .await
}

pub(crate) async fn execute_automation_run_at(
    runtime: &AutomationRuntime,
    automation_id: &str,
    project_id: Option<&str>,
    triggered_by: &str,
    trigger_context: Option<&Value>,
    slot_work_key: Option<&str>,
    now_ms: i64,
) -> Result<AutomationRunRecord, AutomationExecuteError> {
    execute_automation_run_inner(
        runtime,
        automation_id,
        project_id,
        RunDispatchOpts {
            triggered_by,
            trigger_context,
            slot_work_key,
            check_overlap: triggered_by == "manual",
            force: false,
            allow_when_disabled: triggered_by == "manual",
            promote_run_id: None,
            now_ms: Some(now_ms),
            actor_grant: af_protocol::policy::ElevationGrant::Owner,
        },
    )
    .await
}

async fn execute_automation_run_inner(
    runtime: &AutomationRuntime,
    automation_id: &str,
    project_id: Option<&str>,
    opts: RunDispatchOpts<'_>,
) -> Result<AutomationRunRecord, AutomationExecuteError> {
    let db = Arc::clone(&runtime.db);
    let data_dir = runtime.data_dir.clone();
    let host_mode = runtime.state.current_host_mode();
    let (aid, pid_opt, trig, ctx_clone, wk_clone) = (
        automation_id.to_string(),
        project_id.map(ToString::to_string),
        opts.triggered_by.to_string(),
        opts.trigger_context.cloned(),
        opts.slot_work_key.map(ToString::to_string),
    );
    let check_overlap = opts.check_overlap;
    let is_force = opts.force;
    let allow_when_disabled = opts.allow_when_disabled;
    let promote_run_id = opts.promote_run_id.map(ToString::to_string);
    let override_now_ms = opts.now_ms;
    let actor_grant = opts.actor_grant;
    let provider_update_exec = Arc::clone(&runtime.state.env.provider_update);
    let state = Arc::clone(&runtime.state);
    let prepared = tokio::task::spawn_blocking(move || {
        let auto = db.get_automation(&aid)?;
        let eff_pid = resolve_effective_project_id(&db, &auto, pid_opt.as_deref());
        let project_rec = eff_pid.as_deref().and_then(|pid| db.get_project(pid).ok());
        let now_ms = override_now_ms.unwrap_or_else(now_millis);
        let quiet_default_tz = project_rec
            .as_ref()
            .and_then(|p| p.timezone.clone())
            .filter(|s| !s.trim().is_empty());
        let project_name = project_rec.as_ref().map(|p| p.name.clone());
        let project_autonomy_mode = project_rec.as_ref().map(|p| p.autonomy_mode.clone());
        let action_type = jstr(&auto.action, "type").unwrap_or("start_session");
        let is_message_pm = action_type == "message_pm";
        let is_triage = action_type == "triage";
        let target_pm_session = if is_message_pm || is_triage {
            db.active_role_session_id("pm", eff_pid.as_deref())
                .ok()
                .flatten()
                .and_then(|sid| db.get_session(&sid).ok())
                .filter(|s| s.archived_at.is_none() && s.status != "archived")
        } else {
            None
        };
        let settings = af_desk_db::read_settings_json(&data_dir);
        let global_paused = crate::policy_shadow::read_automations_globally_paused(&settings);
        let project_paused = match eff_pid.as_deref() {
            Some(pid) => db.is_automation_project_paused(&auto.id, pid)?,
            None => false,
        };
        let policy_model = is_triage
            .then(|| auto.action.get("policy").and_then(|p| jstr(p, "model")))
            .flatten();
        let requested_model = jstr(&auto.action, "model")
            .or(policy_model)
            .map(ToString::to_string);
        let requested_account = jstr(&auto.action, "accountId").map(ToString::to_string);
        let pm_provider = target_pm_session.as_ref().map(|s| s.provider.clone());
        let provider_res = match pm_provider.as_deref() {
            Some(p) => new_session_provider_id(p),
            None => resolve_automation_provider(&auto, &settings),
        };
        let judged = match provider_res {
            Ok(provider) => {
                let (autonomy_input, grant) = crate::policy_shadow::build_automation_autonomy_input(
                    &db,
                    &settings,
                    &auto,
                    actor_grant,
                    &provider,
                    requested_model.as_deref(),
                );
                let write_targets = crate::policy_shadow::resolve_write_targets_input_on_db(
                    &db,
                    eff_pid.as_deref(),
                    None,
                    None,
                    &autonomy_input,
                );
                let enforced = crate::policy_shadow::enforce_provider_policy(
                    crate::policy_shadow::ProviderPolicyParams {
                        db: &db,
                        data_dir: &data_dir,
                        host_mode,
                        scope_paused: global_paused,
                        project_paused,
                        requested_provider: &provider,
                        requested_model: requested_model.as_deref(),
                        requested_account: requested_account.as_deref(),
                        account_ready: true,
                        backup_accounts: Vec::new(),
                        write_targets,
                        autonomy: autonomy_input,
                    },
                )
                .map_err(AutomationExecuteError::PolicyDenied)?;
                Ok((autonomy_input, grant, enforced))
            }
            Err(err) if trig == "manual" && promote_run_id.is_none() && !is_message_pm => {
                return Err(err.into());
            }
            Err(unregistered) => {
                crate::policy_shadow::enforce_stop_policy(
                    &db,
                    host_mode,
                    global_paused,
                    project_paused,
                )
                .map_err(AutomationExecuteError::PolicyDenied)?;
                Err(unregistered)
            }
        };
        let update_in_progress = judged.as_ref().is_ok_and(|(_, _, enforced)| {
            provider_update_exec.is_provider_id_updating(&enforced.resolved_model.provider)
        });
        let retried_later = trig == "event" && wk_clone.is_some();
        if update_in_progress && (trig == "manual" || retried_later) {
            return Err(AutomationExecuteError::ProviderUpdateInProgress);
        }
        let rendered_wk = wk_clone.clone().or_else(|| {
            ctx_clone.as_ref().zip(auto.work_key.as_deref()).and_then(|(ctx, raw)| {
                raw.contains("{{").then(|| render_template_placeholders(raw, ctx))
            })
        });
        let wk = normalize_work_key(auto.work_key.as_deref(), &auto.id);
        let admission = lock_admission(&db, &state)?;
        let auto = db.get_automation(&aid)?;
        let guards_cfg = parse_and_validate_guards(&auto.guards)
            .map_err(|msg| bad_db("invalid_guards", msg))?;
        let quiet_hours_active = if trig == "manual" {
            false
        } else {
            match guards_cfg.quiet_hours.as_ref() {
                Some(qh) => {
                    crate::schedule::is_in_quiet_hours_tz(now_ms, qh, quiet_default_tz.as_deref())
                        .map_err(|msg| bad_db("invalid_quiet_hours", msg))?
                }
                None => false,
            }
        };
        let is_wait_promote = promote_run_id.is_some();
        let overlap_policy_skip = if is_wait_promote || trig != "manual" {
            guards_cfg.overlap_policy_skip
        } else {
            check_overlap
        };
        let effective_max_concurrent =
            guards_cfg.effective_max_concurrent(trig == "manual" && is_force);
        let slot_key_for_admission = matches!(trig.as_str(), "cron" | "event")
            .then_some(wk_clone.as_deref())
            .flatten();
        let record_skip_run = !is_wait_promote
            && trig != "manual"
            && !(trig == "cron"
                && guards_cfg.catch_up_missed
                && (quiet_hours_active
                    || (!guards_cfg.overlap_policy_skip
                        && db
                            .with_conn(|conn| {
                                count_active_concurrent_slots_on_conn(
                                    conn,
                                    &auto.id,
                                    eff_pid.as_deref(),
                                    promote_run_id.as_deref(),
                                )
                            })
                            .unwrap_or(0)
                            >= effective_max_concurrent)));
        let effective_allow_when_disabled = if allow_when_disabled {
            true
        } else {
            db.load_automation_schedule_snapshot()
                .map(|snap| {
                    resolve_project_schedule_state(&auto, eff_pid.as_deref(), &snap)
                        .effective_auto_enabled
                })
                .unwrap_or(auto.enabled)
        };
        let existing_active_for_conflict = if overlap_policy_skip && !is_force {
            db.find_active_automation_runs(&auto.id, &wk, eff_pid.as_deref())?
                .into_iter()
                .filter(|r| Some(r.id.as_str()) != promote_run_id.as_deref())
                .collect()
        } else {
            Vec::new()
        };
        let overlap_work_key = if trig == "cron" {
            wk.as_str()
        } else {
            rendered_wk.as_deref().unwrap_or(&wk)
        };
        let admitted_run_id = match db.try_admit_automation_run(&AutomationAdmissionRequest {
            automation_id: &auto.id,
            project_id: eff_pid.as_deref(),
            triggered_by: &trig,
            slot_key: slot_key_for_admission,
            work_key_override: Some(overlap_work_key),
            session_id: None,
            now_ms,
            max_concurrent: effective_max_concurrent,
            max_per_day: guards_cfg.max_per_day,
            quiet_hours_active,
            overlap_policy_skip,
            force: is_force,
            allow_when_disabled: effective_allow_when_disabled,
            mode: AutomationAdmissionMode::ReserveSlot,
            promote_run_id: promote_run_id.as_deref(),
            record_skip_run,
        })? {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            AutomationAdmissionOutcome::Denied(audit) => {
                let effective_reason = if audit.reason == AutomationGuardDenyReason::MaxConcurrent
                    && overlap_policy_skip
                    && !is_force
                    && !existing_active_for_conflict.is_empty()
                {
                    AutomationGuardDenyReason::Overlap
                } else {
                    audit.reason
                };
                if effective_reason == AutomationGuardDenyReason::Overlap
                    && audit.reason == AutomationGuardDenyReason::MaxConcurrent
                    && let Some(ref skipped_id) = audit.skipped_run_id
                {
                    let _ = db.with_conn(|conn| {
                        conn.execute(
                            "UPDATE automation_runs SET skip_reason = 'overlap' WHERE id = ?1 AND status = 'skipped'",
                            [skipped_id.as_str()],
                        )?;
                        Ok(())
                    });
                }
                let tz_label = guards_cfg
                    .quiet_hours
                    .as_ref()
                    .and_then(|qh| jstr(qh, "timezone"))
                    .or(quiet_default_tz.as_deref());
                let next_eligible = if effective_reason == AutomationGuardDenyReason::QuietHours {
                    guards_cfg.quiet_hours.as_ref().and_then(|qh| {
                        crate::schedule::next_quiet_hours_exit_rfc3339(
                            now_ms,
                            qh,
                            quiet_default_tz.as_deref(),
                        )
                    })
                } else {
                    None
                };
                let decision = if record_skip_run { "skipped" } else { "deferred" };
                emit_guard_audit_event(
                    &db,
                    GuardAuditEvent {
                        automation_id: &auto.id,
                        decision,
                        reason: effective_reason.as_str(),
                        timezone: tz_label,
                        limit: audit.limit,
                        observed: audit.observed,
                        next_eligible_at: next_eligible.as_deref(),
                    },
                );
                if effective_reason == AutomationGuardDenyReason::DuplicateSlot && trig != "manual" {
                    return Err(bad_db("automation_slot_taken", "Automation slot already recorded").into());
                }
                if effective_reason == AutomationGuardDenyReason::Overlap
                    && trig == "manual"
                    && check_overlap
                    && !existing_active_for_conflict.is_empty()
                {
                    return Err(AutomationExecuteError::Conflict(
                        existing_active_for_conflict
                            .iter()
                            .map(run_to_work_summary)
                            .collect(),
                    ));
                }
                if let Some(skipped_id) = audit.skipped_run_id {
                    return Ok(PreparedOutcome::Finished(Box::new(
                        db.get_automation_run(&skipped_id)?,
                    )));
                }
                let code = match effective_reason {
                    AutomationGuardDenyReason::MaxConcurrent => "max_concurrent",
                    AutomationGuardDenyReason::MaxPerDay => "max_per_day",
                    AutomationGuardDenyReason::QuietHours => "quiet_hours",
                    AutomationGuardDenyReason::Overlap => "overlap",
                    AutomationGuardDenyReason::DuplicateSlot => "duplicate_slot",
                    AutomationGuardDenyReason::Disabled => "disabled",
                };
                let err = match effective_reason {
                    AutomationGuardDenyReason::Disabled => {
                        bad_db(code, format!("Automation run blocked by guard: {code}"))
                    }
                    _ => conflict_db(code, format!("Automation run blocked by guard: {code}")),
                };
                return Err(err.into());
            }
        };
        let (auto_autonomy_input, auto_grant, policy_enforced) = match judged {
            Ok(judged) => judged,
            Err(unregistered) => {
                drop(admission);
                return Ok(PreparedOutcome::FailUnregistered(
                    admitted_run_id,
                    unregistered,
                ));
            }
        };
        let policy_resolved = policy_enforced.resolved_model;
        let effective_model = crate::policy_shadow::resolved_model_for_cli(&policy_resolved);
        let resolved_account = crate::policy_shadow::resolved_account_for_cli(&policy_resolved);
        let resolved_provider = policy_resolved.provider;
        let shadow_db = Arc::clone(&db);
        let shadow_data_dir = data_dir.clone();
        let shadow_auto_id = auto.id.clone();
        let shadow_eff_pid = eff_pid.clone();
        let shadow_provider = resolved_provider.clone();
        let shadow_req_model = requested_model.clone();
        let shadow_eff_model = effective_model.clone();
        let shadow_enforced_autonomy = policy_enforced.autonomy;
        let shadow_enforced_ask = policy_enforced.ask;
        crate::policy_shadow::spawn_shadow_task("automation_run", move || {
            let settings = af_desk_db::read_settings_json(&shadow_data_dir);
            let global_paused = crate::policy_shadow::read_automations_globally_paused(&settings);
            let project_paused = shadow_eff_pid.as_deref().is_some_and(|pid| {
                shadow_db
                    .is_automation_project_paused(&shadow_auto_id, pid)
                    .unwrap_or(false)
            });
            let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                crate::policy_shadow::ProviderShadowParams {
                    db: &shadow_db,
                    data_dir: &shadow_data_dir,
                    host_mode,
                    site: "automation_run",
                    session_id: None,
                    ctx: crate::policy_shadow::ShadowContext {
                        bot_id: None,
                        project_id: shadow_eff_pid,
                        reference_id: Some(shadow_auto_id),
                    },
                    scope_paused: global_paused,
                    project_paused,
                    requested_provider: &shadow_provider,
                    requested_model: shadow_req_model.as_deref(),
                    requested_account: None,
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_target: None,
                    requested_autonomy: auto_autonomy_input.requested,
                    shape_cap: auto_autonomy_input.shape_cap,
                    parent_cap: auto_autonomy_input.parent_cap,
                    grant: auto_autonomy_input.grant,
                    attended: auto_autonomy_input.attended,
                    is_blackbox: auto_autonomy_input.is_blackbox,
                    actual: crate::policy_shadow::ActualExecution {
                        will_start: true,
                        deny_reason: None,
                        provider: Some(shadow_provider.clone()),
                        model: shadow_eff_model,
                        account: None,
                        autonomy: Some(shadow_enforced_autonomy),
                        ask: Some(shadow_enforced_ask),
                    },
                },
            );
        });
        let mut session_input = json!({
            "title": format!("[자동화] {}", auto.name),
            "provider": resolved_provider,
            "autonomy": policy_enforced.autonomy.as_str(),
            "role": "worker",
            "startedBy": { "kind": "user" },
            "startMeta": {
                "autonomyExplicit": true,
                "automationRunOwned": true,
                "elevationGrant": crate::policy_shadow::elevation_grant_as_str(auto_grant),
            }
        });
        if let Some(ref model) = effective_model {
            session_input["model"] = json!(model);
        }
        if let Some(ref acc) = resolved_account {
            session_input["accountId"] = json!(acc);
        }
        if let Some(ref pid) = eff_pid {
            session_input["projectId"] = json!(pid);
        }
        let existing_session = if is_wait_promote {
            match db.get_automation_run(&admitted_run_id) {
                Ok(run_rec) => run_rec
                    .session_id
                    .and_then(|sid| db.get_session(&sid).ok()),
                Err(err) => {
                    release_failed_run_no_read(
                        &db,
                        &admitted_run_id,
                        None,
                        false,
                        None,
                        &err.to_string(),
                    );
                    return Err(err.into());
                }
            }
        } else {
            None
        };
        if update_in_progress {
            let update_err = json!({
                "code": crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_CODE,
                "message": crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_MESSAGE,
            });
            let run = match bind_admitted_run_session(
                &db,
                &admitted_run_id,
                None,
                "failed",
                true,
                Some(&update_err),
            ) {
                Ok(run) => run,
                Err(err) => {
                    release_failed_run_no_read(
                        &db,
                        &admitted_run_id,
                        None,
                        false,
                        None,
                        &err.to_string(),
                    );
                    return Err(err.into());
                }
            };
            drop(admission);
            return Ok(PreparedOutcome::Finished(Box::new(run)));
        }
        let run = match db.get_automation_run(&admitted_run_id) {
            Ok(run_rec) => run_rec,
            Err(err) => {
                release_failed_run_no_read(
                    &db,
                    &admitted_run_id,
                    None,
                    false,
                    None,
                    &err.to_string(),
                );
                return Err(err.into());
            }
        };
        if !is_active_run_status(&run.status) {
            drop(admission);
            return Ok(PreparedOutcome::Finished(Box::new(run)));
        }
        let (session, created_new_session) = if let Some(sess) = existing_session {
            (sess, false)
        } else if let Some(pm_sess) = target_pm_session {
            (pm_sess, false)
        } else if is_message_pm {
            let pm_err = json!({
                "code": "pm_session_not_found",
                "message": "No active PM session found for project",
            });
            let failed = match bind_admitted_run_session(
                &db,
                &admitted_run_id,
                None,
                "failed",
                true,
                Some(&pm_err),
            ) {
                Ok(r) => r,
                Err(err) => {
                    release_failed_run_no_read(
                        &db,
                        &admitted_run_id,
                        None,
                        false,
                        None,
                        &err.to_string(),
                    );
                    return Err(err.into());
                }
            };
            drop(admission);
            return Ok(PreparedOutcome::Finished(Box::new(failed)));
        } else {
            let (session, _) = match crate::session_runner::require_start_folder(
                &db,
                "worker",
                &session_input,
            )
            .and_then(|()| {
                db.create_session(&session_input, af_desk_db::UsageInitiatorKind::Automation)
            }) {
                Ok(pair) => pair,
                Err(err) => {
                    release_failed_run_no_read(
                        &db,
                        &admitted_run_id,
                        None,
                        false,
                        None,
                        &err.to_string(),
                    );
                    return Err(err.into());
                }
            };
            (session, true)
        };
        if let Some(issue_num) = ctx_clone
            .as_ref()
            .and_then(|c| {
                c.pointer("/issue/number")
                    .or_else(|| c.get("issueNumber"))
                    .and_then(Value::as_i64)
            })
            .filter(|&n| n > 0)
            && let Err(err) = db.with_conn(|conn| {
                conn.execute(
                    "UPDATE automation_runs SET issue_number = ?2 WHERE id = ?1",
                    af_desk_db::rusqlite::params![run.id, issue_num],
                )?;
                Ok(())
            })
        {
            let bound_sid = (!created_new_session).then_some(session.id.as_str());
            release_failed_run_no_read(
                &db,
                &run.id,
                bound_sid,
                created_new_session,
                None,
                &err.to_string(),
            );
            cleanup_unused_new_session(&db, created_new_session, &session.id);
            return Err(err.into());
        }
        drop(admission);
        let default_tz = jstr(&auto.trigger, "timezone").or(quiet_default_tz.as_deref());
        let default_ctx = build_default_template_context_with_rule(
            project_name.as_deref(),
            default_tz,
            now_ms,
            is_local_automation_timezone_rule(&auto.trigger),
        );
        let prompt = build_automation_prompt_with_defaults(
            &auto,
            ctx_clone.as_ref(),
            &default_ctx,
            project_autonomy_mode.as_deref(),
        );
        let turn_model = if !created_new_session && (is_message_pm || is_triage) {
            None
        } else {
            effective_model
                .as_ref()
                .map(|model| af_desk_db::write_sessions::ChatTurnModel {
                    provider: resolved_provider.clone(),
                    model: model.clone(),
                    account_id: resolved_account.clone(),
                    effort: None,
                    clear_effort: false,
                    service_tier: None,
                    clear_service_tier: false,
                    subscription_only: true,
                    preserve_account_if_same_provider: true,
                })
        };
        Ok(PreparedOutcome::Ready(Box::new(PreparedRun {
            run,
            session,
            created_new_session,
            prompt,
            turn_model,
            background_trigger: trig != "manual",
            elevation_grant: auto_grant,
        })))
    })
    .await
    .map_err(|e| bad_db("internal_error", format!("automation dispatch join failed: {e}")))??;

    let prepared_run = match prepared {
        PreparedOutcome::Finished(skipped) => {
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Ok(*skipped);
        }
        PreparedOutcome::FailUnregistered(run_id, unregistered) => {
            let failed = fail_admitted_run(runtime, &run_id, &unregistered).await?;
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Ok(failed);
        }
        PreparedOutcome::Ready(prepared_run) => *prepared_run,
    };
    let session_guard = runtime
        .state
        .session_lock(&prepared_run.session.id)
        .lock_owned()
        .await;
    let db_for_turn = Arc::clone(&runtime.db);
    let state_for_turn = Arc::clone(&runtime.state);
    let started = tokio::task::spawn_blocking(
        move || -> Result<Result<ReadyTurn, AutomationRunRecord>, AutomationExecuteError> {
            let current_run = match db_for_turn.get_automation_run(&prepared_run.run.id) {
                Ok(run) => run,
                Err(err) => {
                    release_failed_run_no_read(
                        &db_for_turn,
                        &prepared_run.run.id,
                        None,
                        false,
                        Some("queued"),
                        &err.to_string(),
                    );
                    cleanup_unused_new_session(
                        &db_for_turn,
                        prepared_run.created_new_session,
                        &prepared_run.session.id,
                    );
                    return Err(err.into());
                }
            };
            if current_run.status != "queued" {
                cleanup_unused_new_session(
                    &db_for_turn,
                    prepared_run.created_new_session,
                    &prepared_run.session.id,
                );
                return Ok(Err(current_run));
            }
            if !prepared_run.created_new_session
                && session_has_active_turn(&db_for_turn, &state_for_turn, &prepared_run.session.id)
            {
                let busy_err = json!({
                    "code": "session_busy",
                    "message": "Target session already has an active turn",
                });
                let (failed, _) = db_for_turn.update_automation_run_state_checked(
                    &current_run.id,
                    AutomationRunStateUpdate {
                        status: "failed",
                        session_id: None,
                        clear_session_id: false,
                        error: Some(&busy_err),
                        finished: true,
                        release_admission: true,
                        expected_status: Some("queued"),
                        active_only: true,
                    },
                )?;
                return Ok(Err(failed));
            }
            let (bound_run, changed) = match db_for_turn.update_automation_run_state_checked(
                &current_run.id,
                AutomationRunStateUpdate {
                    status: "running",
                    session_id: Some(&prepared_run.session.id),
                    clear_session_id: false,
                    error: None,
                    finished: false,
                    release_admission: false,
                    expected_status: Some("queued"),
                    active_only: true,
                },
            ) {
                Ok(res) => res,
                Err(err) => {
                    let bound_sid = (!prepared_run.created_new_session)
                        .then_some(prepared_run.session.id.as_str());
                    release_failed_run_no_read(
                        &db_for_turn,
                        &current_run.id,
                        bound_sid,
                        prepared_run.created_new_session,
                        None,
                        &err.to_string(),
                    );
                    cleanup_unused_new_session(
                        &db_for_turn,
                        prepared_run.created_new_session,
                        &prepared_run.session.id,
                    );
                    return Err(err.into());
                }
            };
            if !changed || bound_run.status != "running" {
                cleanup_unused_new_session(
                    &db_for_turn,
                    prepared_run.created_new_session,
                    &prepared_run.session.id,
                );
                return Ok(Err(bound_run));
            }
            let last_key = crate::policy_shadow::last_turn_provenance_key(&prepared_run.session.id);
            let last_val =
                crate::policy_shadow::TurnProvenance::unattended(prepared_run.elevation_grant)
                    .encode();
            let last_prov = af_desk_db::write_sessions::LastTurnProvenanceWrite {
                key: &last_key,
                value: &last_val,
            };
            let turn_val = match db_for_turn.append_session_turn_with_model_and_provenance(
                &prepared_run.session.id,
                "message",
                &json!({
                    "text": prepared_run.prompt,
                    "clientMessageId": format!("auto-run-{}", bound_run.id),
                    "backgroundTrigger": prepared_run.background_trigger,
                }),
                (
                    prepared_run.turn_model.as_ref(),
                    &TurnEffortPatch::default(),
                ),
                TurnOrigin::Host,
                &last_prov,
            ) {
                Ok(val) => val,
                Err(err) => {
                    release_failed_run_no_read(
                        &db_for_turn,
                        &bound_run.id,
                        (!prepared_run.created_new_session)
                            .then_some(prepared_run.session.id.as_str()),
                        prepared_run.created_new_session,
                        None,
                        &err.to_string(),
                    );
                    cleanup_unused_new_session(
                        &db_for_turn,
                        prepared_run.created_new_session,
                        &prepared_run.session.id,
                    );
                    return Err(err.into());
                }
            };
            let fresh_session = match db_for_turn.get_session(&prepared_run.session.id) {
                Ok(s) => s,
                Err(err) => {
                    release_failed_run_no_read(
                        &db_for_turn,
                        &bound_run.id,
                        Some(&prepared_run.session.id),
                        false,
                        None,
                        &err.to_string(),
                    );
                    return Err(err.into());
                }
            };
            Ok(Ok(ReadyTurn {
                run: bound_run,
                session: fresh_session,
                thread_id: jstr(&turn_val, "threadId")
                    .unwrap_or(&prepared_run.session.id)
                    .to_string(),
                turn_id: jstr(&turn_val, "turnId").unwrap_or_default().to_string(),
                prompt: prepared_run.prompt,
                elevation_grant: prepared_run.elevation_grant,
            }))
        },
    )
    .await
    .map_err(|e| {
        bad_db(
            "internal_error",
            format!("automation turn join failed: {e}"),
        )
    })??;

    let ready = match started {
        Err(cancelled) => {
            drop(session_guard);
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Ok(cancelled);
        }
        Ok(ready) => ready,
    };
    let (run, session_id, watch_turn_id) =
        (ready.run, ready.session.id.clone(), ready.turn_id.clone());
    let rx = runtime.realtime.subscribe();
    let (watch_db, watch_rt, watch_rid, watch_sid, watch_runtime) = (
        Arc::clone(&runtime.db),
        Arc::clone(&runtime.realtime),
        run.id.clone(),
        session_id,
        runtime.clone(),
    );

    crate::session_runner::spawn_session_turn_with_provenance(
        SpawnTurnParams {
            db: Arc::clone(&runtime.db),
            state: Arc::clone(&runtime.state),
            realtime: Arc::clone(&runtime.realtime),
            data_dir: runtime.data_dir.clone(),
            session: ready.session,
            thread_id: ready.thread_id,
            turn_id: ready.turn_id,
            prompt: ready.prompt,
            attachments: Vec::new(),
            is_queued_recovery: false,
            turn_wake: None,
        },
        crate::policy_shadow::TurnProvenance::unattended(ready.elevation_grant),
    );
    drop(session_guard);
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;

    tokio::spawn(run_automation_run_watcher(WatchRunParams {
        db: watch_db,
        rt: watch_rt,
        runtime: watch_runtime,
        run_id: watch_rid,
        session_id: watch_sid,
        turn_id: watch_turn_id,
        rx,
        timeout: Duration::from_secs(RUN_WATCHER_TIMEOUT_SECS),
        poll_every: Duration::from_millis(RUN_WATCHER_POLL_INTERVAL_MS),
    }));
    Ok(run)
}

pub async fn cancel_automation_run_with_turn(
    runtime: Option<&AutomationRuntime>,
    db: &Arc<DeskDb>,
    run_id: &str,
) -> Result<AutomationRunRecord, DbError> {
    let mut locked_sid: Option<String> = None;
    let mut session_guard: Option<tokio::sync::OwnedMutexGuard<()>> = None;
    loop {
        let rid_r = run_id.to_string();
        let current = run_db_err(db, move |conn| conn.get_automation_run(&rid_r)).await?;
        if !is_active_run_status(&current.status) {
            drop(session_guard);
            return Ok(current);
        }
        if runtime.is_some() && current.session_id != locked_sid {
            drop(session_guard.take());
            locked_sid = current.session_id.clone();
            if let (Some(rt), Some(sid)) = (runtime, locked_sid.as_deref()) {
                session_guard = Some(rt.state.session_lock(sid).lock_owned().await);
            }
            continue;
        }
        let was_running = current.status == "running";
        let rt_for_check = runtime.map(|rt| Arc::clone(&rt.realtime));
        let rid = run_id.to_string();
        let expected_status = current.status.clone();
        let (cancelled, did_cancel) = run_db_err(db, move |conn| {
            let (run, changed) = conn.update_automation_run_state_checked(
                &rid,
                AutomationRunStateUpdate {
                    status: "cancelled",
                    session_id: None,
                    clear_session_id: false,
                    error: None,
                    finished: true,
                    release_admission: true,
                    expected_status: Some(expected_status.as_str()),
                    active_only: true,
                },
            )?;
            if changed && let Some(sid) = run.session_id.as_deref() {
                let should_stop_session = was_running
                    || should_stop_untouched_waiting_session(conn, rt_for_check.as_deref(), sid);
                if should_stop_session {
                    let _ = conn.append_session_turn_with_model(
                        sid,
                        "stop",
                        &json!({}),
                        None,
                        &TurnEffortPatch::default(),
                        TurnOrigin::Host,
                    );
                }
            }
            Ok((run, changed))
        })
        .await?;
        if !did_cancel {
            if is_active_run_status(&cancelled.status) {
                continue;
            }
            drop(session_guard);
            return Ok(cancelled);
        }
        if was_running && let (Some(rt), Some(sid)) = (runtime, cancelled.session_id.as_deref()) {
            cancel_active_turn(&rt.state, sid);
            rt.realtime.pty_sessions.kill_for_session(sid).await;
        }
        drop(session_guard);
        if let Some(rt) = runtime {
            sync_db_events_and_notify(&rt.db, &rt.realtime).await;
            spawn_promote_next_waiting_run(rt, cancelled.automation_id.clone());
        }
        return Ok(cancelled);
    }
}

fn spawn_promote_waiting_run(rt: &AutomationRuntime, wait_run_id: String) {
    let rt_clone = rt.clone();
    tokio::spawn(async move {
        let _ = promote_waiting_automation_run(&rt_clone, &wait_run_id, PROMOTE_OWNER_ACTOR).await;
    });
}

fn spawn_promote_next_waiting_run(rt: &AutomationRuntime, auto_id: String) {
    let rt_clone = rt.clone();
    tokio::spawn(async move {
        let next_wait_id = run_db_err(&rt_clone.db, move |conn| {
            conn.with_conn(|sql_conn| {
                let mut stmt = sql_conn.prepare(
                    "SELECT id FROM automation_runs
                     WHERE automation_id = ?1
                       AND status = 'queued'
                       AND admission_state = 'waiting'
                     ORDER BY started_at ASC
                     LIMIT 1",
                )?;
                let mut rows = stmt.query([auto_id.as_str()])?;
                if let Some(row) = rows.next()? {
                    Ok(Some(row.get::<_, String>(0)?))
                } else {
                    Ok(None)
                }
            })
        })
        .await
        .ok()
        .flatten();
        if let Some(wait_id) = next_wait_id {
            let _ = promote_waiting_automation_run(&rt_clone, &wait_id, PROMOTE_OWNER_ACTOR).await;
        }
    });
}

enum WaitPromotionCheck {
    Promotable,
    Blocked {
        reason: &'static str,
        timezone: Option<String>,
        limit: Option<i64>,
        observed: Option<i64>,
        next_eligible_at: Option<String>,
    },
}

fn check_waiting_run_promotable(
    db: &DeskDb,
    auto: &AutomationRecord,
    project_id: Option<&str>,
    wait_run_id: &str,
    triggered_by: &str,
    now_ms: i64,
) -> WaitPromotionCheck {
    let Ok(guards_cfg) = parse_and_validate_guards(&auto.guards) else {
        return WaitPromotionCheck::Blocked {
            reason: "invalid_guards",
            timezone: None,
            limit: None,
            observed: None,
            next_eligible_at: None,
        };
    };
    let quiet_default_tz = resolve_project_tz(db, project_id);
    if triggered_by != "manual"
        && let Some(ref qh) = guards_cfg.quiet_hours
    {
        match crate::schedule::is_in_quiet_hours_tz(now_ms, qh, quiet_default_tz.as_deref()) {
            Ok(true) => {
                let next_eligible = crate::schedule::next_quiet_hours_exit_rfc3339(
                    now_ms,
                    qh,
                    quiet_default_tz.as_deref(),
                );
                return WaitPromotionCheck::Blocked {
                    reason: "quiet_hours",
                    timezone: jstr(qh, "timezone")
                        .map(ToString::to_string)
                        .or(quiet_default_tz),
                    limit: None,
                    observed: None,
                    next_eligible_at: next_eligible,
                };
            }
            Err(_) => {
                return WaitPromotionCheck::Blocked {
                    reason: "invalid_quiet_hours",
                    timezone: jstr(qh, "timezone")
                        .map(ToString::to_string)
                        .or(quiet_default_tz),
                    limit: None,
                    observed: None,
                    next_eligible_at: None,
                };
            }
            Ok(false) => {}
        }
    }
    let effective_max_concurrent = guards_cfg.effective_max_concurrent(false);
    let active_reserved = db
        .with_conn(|conn| {
            count_active_concurrent_slots_on_conn(conn, &auto.id, project_id, Some(wait_run_id))
        })
        .unwrap_or(0);
    if active_reserved >= effective_max_concurrent {
        return WaitPromotionCheck::Blocked {
            reason: "max_concurrent",
            timezone: quiet_default_tz,
            limit: Some(effective_max_concurrent),
            observed: Some(active_reserved),
            next_eligible_at: None,
        };
    }
    if guards_cfg.overlap_policy_skip {
        let base_work_key = normalize_work_key(auto.work_key.as_deref(), &auto.id);
        let overlap_count = db
            .with_conn(|conn| {
                count_active_overlapping_slots_on_conn(
                    conn,
                    &auto.id,
                    &base_work_key,
                    project_id,
                    Some(wait_run_id),
                )
            })
            .unwrap_or(0);
        if overlap_count > 0 {
            return WaitPromotionCheck::Blocked {
                reason: "overlap",
                timezone: quiet_default_tz,
                limit: Some(0),
                observed: Some(overlap_count),
                next_eligible_at: None,
            };
        }
    }
    if let Some(max_per_day) = guards_cfg.max_per_day {
        let day_ms = 86_400_000_i64;
        let next_day_start = now_ms
            .div_euclid(day_ms)
            .saturating_mul(day_ms)
            .saturating_add(day_ms);
        let used_today = db
            .with_conn(|conn| count_utc_day_runs_on_conn(conn, &auto.id, now_ms, Some(wait_run_id)))
            .unwrap_or(0);
        if used_today >= max_per_day {
            let next_eligible =
                chrono::DateTime::from_timestamp_millis(next_day_start).map(|dt| dt.to_rfc3339());
            return WaitPromotionCheck::Blocked {
                reason: "max_per_day",
                timezone: Some("UTC".to_string()),
                limit: Some(max_per_day),
                observed: Some(used_today),
                next_eligible_at: next_eligible,
            };
        }
    }
    WaitPromotionCheck::Promotable
}

pub async fn run_automation_scheduler_tick(
    runtime: &AutomationRuntime,
    power_gate: &PowerGate,
    sched_state: &mut AutomationSchedulerState,
    now_ms: i64,
) -> Vec<AutomationRunRecord> {
    if now_ms <= sched_state.last_checked_ms {
        return Vec::new();
    }
    power_gate.refresh().await;
    let power_snap = power_gate.power().snapshot();
    if !power_snap.settled || !power_snap.full_wake {
        return Vec::new();
    }
    let window_start = sched_state.last_checked_ms;
    sched_state.last_checked_ms = now_ms;
    let db_list = Arc::clone(&runtime.db);
    let stale_before_ms = now_ms.saturating_sub(RUN_WATCHER_TIMEOUT_SECS as i64 * 1000);
    let Ok(Ok((automations, active_projects, snap, waiting_auto_ids))) =
        tokio::task::spawn_blocking(move || {
            let _ = db_list.release_stale_automation_reservations(None, stale_before_ms, now_ms);
            let autos = db_list.list_automations()?;
            let projects = db_list.list_projects(false)?;
            let snap = db_list.load_automation_schedule_snapshot()?;
            let waiting = db_list.with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT automation_id, project_id, id, triggered_by FROM automation_runs
                     WHERE status = 'queued' AND admission_state = 'waiting'
                     ORDER BY started_at ASC",
                )?;
                let mut rows = stmt.query([])?;
                let mut seen_scopes: HashSet<(String, Option<String>)> = HashSet::new();
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let aid: String = row.get(0)?;
                    let pid: Option<String> = row.get(1)?;
                    if seen_scopes.insert((aid.clone(), pid.clone())) {
                        let rid: String = row.get(2)?;
                        let trig: String = row.get(3)?;
                        out.push((aid, pid, rid, trig));
                    }
                }
                Ok(out)
            })?;
            Ok::<_, DbError>((autos, projects, snap, waiting))
        })
        .await
    else {
        return Vec::new();
    };
    let auto_map: HashMap<&str, &AutomationRecord> =
        automations.iter().map(|a| (a.id.as_str(), a)).collect();
    for (auto_id, wait_pid, wait_run_id, wait_triggered_by) in waiting_auto_ids {
        let Some(auto_ref) = auto_map.get(auto_id.as_str()) else {
            continue;
        };
        let scope_key = wait_pid.as_deref().unwrap_or("__global__");
        match check_waiting_run_promotable(
            &runtime.db,
            auto_ref,
            wait_pid.as_deref(),
            &wait_run_id,
            &wait_triggered_by,
            now_ms,
        ) {
            WaitPromotionCheck::Promotable => {
                spawn_promote_waiting_run(runtime, wait_run_id);
            }
            WaitPromotionCheck::Blocked {
                reason,
                timezone,
                limit,
                observed,
                next_eligible_at,
            } => {
                emit_guard_audit_event_for_slot(
                    sched_state,
                    &runtime.db,
                    scope_key,
                    &format!("wait:{wait_run_id}"),
                    GuardAuditEvent {
                        automation_id: &auto_id,
                        decision: "deferred",
                        reason,
                        timezone: timezone.as_deref(),
                        limit,
                        observed,
                        next_eligible_at: next_eligible_at.as_deref(),
                    },
                );
            }
        }
    }
    let sched_settings = af_desk_db::read_settings_json(&runtime.data_dir);
    let sched_global_paused =
        crate::policy_shadow::read_automations_globally_paused(&sched_settings);
    let sched_host_mode = runtime.state.current_host_mode();
    let mut project_tz: HashMap<String, Option<String>> = HashMap::new();
    let mut active_project_ids: Vec<String> = Vec::new();
    for proj in active_projects {
        project_tz.insert(proj.id.clone(), proj.timezone);
        active_project_ids.push(proj.id);
    }
    let mut dispatched = Vec::new();
    for auto in automations {
        if !jstr(&auto.trigger, "type")
            .unwrap_or("manual")
            .eq_ignore_ascii_case("cron")
        {
            continue;
        }
        let expr = jstr(&auto.trigger, "cron")
            .or_else(|| jstr(&auto.trigger, "expression"))
            .unwrap_or("");
        let Ok(parsed) = ParsedCron::parse(expr) else {
            continue;
        };
        let target_pid = target_project_id(&auto.target);
        let is_bot_target = is_bot_targeted_automation(&auto.target);
        let is_all_projects = target_pid.is_none() && !is_bot_target;
        let scopes: Vec<Option<String>> = if let Some(pid) = target_pid {
            vec![Some(pid.to_string())]
        } else if is_bot_target {
            vec![None]
        } else if !active_project_ids.is_empty() {
            active_project_ids.iter().cloned().map(Some).collect()
        } else {
            vec![None]
        };
        if is_all_projects {
            let active_scope_keys: HashSet<&str> = scopes
                .iter()
                .map(|s| s.as_deref().unwrap_or("__global__"))
                .collect();
            let stale_cursors: Vec<(String, String)> = runtime
                .db
                .with_conn(|conn| {
                    let mut stmt = conn.prepare(
                        "SELECT project_scope_key, schedule_version
                         FROM automation_schedule_cursors
                         WHERE automation_id = ?1",
                    )?;
                    let mut rows = stmt.query([auto.id.as_str()])?;
                    let mut out = Vec::new();
                    while let Some(row) = rows.next()? {
                        out.push((row.get::<_, String>(0)?, row.get::<_, String>(1)?));
                    }
                    Ok(out)
                })
                .unwrap_or_default();
            for (stale_scope, stale_ver) in stale_cursors {
                if !active_scope_keys.contains(stale_scope.as_str()) {
                    let _ = runtime.db.load_or_advance_automation_cursor(
                        &AdvanceAutomationCursorRequest {
                            automation_id: &auto.id,
                            project_scope_key: &stale_scope,
                            schedule_version: &stale_ver,
                            now_ms,
                            missed_slots_ms: &[],
                            catch_up_missed: false,
                            claim_slot_ms: None,
                            clear_pending: true,
                        },
                    );
                }
            }
        }
        for scope_pid in scopes {
            let eff_precheck = resolve_project_schedule_state(&auto, scope_pid.as_deref(), &snap);
            let quiet_tz_name = scope_pid
                .as_deref()
                .and_then(|pid| project_tz.get(pid).and_then(|t| t.as_deref()));
            let tz_name = jstr(&auto.trigger, "timezone").or(quiet_tz_name);
            let scope_key = scope_pid.as_deref().unwrap_or("__global__");
            let sched_ver = schedule_version_for_automation(&auto, tz_name);
            let project_paused =
                !eff_precheck.project_enabled || eff_precheck.project_schedule_paused;
            let stopped = crate::policy_shadow::enforce_stop_policy(
                &runtime.db,
                sched_host_mode,
                sched_global_paused || eff_precheck.global_paused,
                project_paused,
            )
            .is_err();
            if !eff_precheck.effective_auto_enabled
                || !eff_precheck.project_enabled
                || eff_precheck.paused
                || stopped
            {
                let _ =
                    runtime
                        .db
                        .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                            automation_id: &auto.id,
                            project_scope_key: scope_key,
                            schedule_version: &sched_ver,
                            now_ms,
                            missed_slots_ms: &[],
                            catch_up_missed: false,
                            claim_slot_ms: None,
                            clear_pending: true,
                        });
                continue;
            }
            let Ok(guards_cfg) = parse_and_validate_guards(&auto.guards) else {
                emit_guard_audit_event_for_slot(
                    sched_state,
                    &runtime.db,
                    scope_key,
                    "invalid_guards",
                    GuardAuditEvent {
                        automation_id: &auto.id,
                        decision: "skipped",
                        reason: "invalid_guards",
                        timezone: tz_name,
                        limit: None,
                        observed: None,
                        next_eligible_at: None,
                    },
                );
                continue;
            };
            let existing_cursor = read_cursor_snapshot(&runtime.db, &auto.id, scope_key);
            if existing_cursor.is_none() {
                let _ =
                    runtime
                        .db
                        .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                            automation_id: &auto.id,
                            project_scope_key: scope_key,
                            schedule_version: &sched_ver,
                            now_ms: window_start,
                            missed_slots_ms: &[],
                            catch_up_missed: guards_cfg.catch_up_missed,
                            claim_slot_ms: None,
                            clear_pending: false,
                        });
            }
            let rule_changed_at = auto
                .trigger
                .get("timezoneRuleChangedAtMs")
                .and_then(Value::as_i64);
            let lookback_start = match existing_cursor.as_ref() {
                Some((ver, eval_ms, _, _)) if ver == &sched_ver => {
                    (*eval_ms).max(rule_changed_at.unwrap_or(i64::MIN))
                }
                _ => rule_changed_at.unwrap_or(window_start),
            };
            let is_local_tz = is_local_automation_timezone_rule(&auto.trigger);
            let is_live_window = now_ms.saturating_sub(window_start) <= LIVE_TICK_MAX_WINDOW_MS;
            let live_start = rule_changed_at
                .map(|c| window_start.max(c))
                .unwrap_or(window_start);
            let (live_due_opt, _) = if is_live_window && live_start < now_ms {
                if is_local_tz {
                    parsed.latest_due_in_range_tz_local(live_start, now_ms, tz_name)
                } else {
                    parsed.latest_due_in_range_tz(live_start, now_ms, tz_name)
                }
            } else {
                (None, 0)
            };
            let downtime_end = if is_live_window { window_start } else { now_ms };
            let (downtime_due_opt, downtime_count) = if lookback_start < downtime_end {
                if is_local_tz {
                    parsed.latest_due_in_range_tz_local(lookback_start, downtime_end, tz_name)
                } else {
                    parsed.latest_due_in_range_tz(lookback_start, downtime_end, tz_name)
                }
            } else {
                (None, 0)
            };
            let (missed_slots, effective_catch_up) = if let Some(live_due) = live_due_opt {
                if !guards_cfg.catch_up_missed && downtime_due_opt.is_some() {
                    emit_guard_audit_event_for_slot(
                        sched_state,
                        &runtime.db,
                        scope_key,
                        &live_due.to_string(),
                        GuardAuditEvent {
                            automation_id: &auto.id,
                            decision: "skipped",
                            reason: "missed_policy_skip",
                            timezone: tz_name,
                            limit: None,
                            observed: Some(downtime_count as i64),
                            next_eligible_at: None,
                        },
                    );
                }
                (vec![live_due], true)
            } else {
                let mut slots = Vec::new();
                if let Some(missed_due) = downtime_due_opt {
                    if downtime_count > 1 {
                        slots.push(
                            lookback_start
                                .saturating_add(1)
                                .min(missed_due.saturating_sub(60_000)),
                        );
                    }
                    slots.push(missed_due);
                }
                (slots, guards_cfg.catch_up_missed)
            };
            let cursor_res = match runtime.db.load_or_advance_automation_cursor(
                &AdvanceAutomationCursorRequest {
                    automation_id: &auto.id,
                    project_scope_key: scope_key,
                    schedule_version: &sched_ver,
                    now_ms,
                    missed_slots_ms: &missed_slots,
                    catch_up_missed: effective_catch_up,
                    claim_slot_ms: None,
                    clear_pending: !guards_cfg.catch_up_missed,
                },
            ) {
                Ok(res) => res,
                Err(_) => continue,
            };
            if cursor_res.skipped_missed_count > 0 {
                let observed = if guards_cfg.catch_up_missed {
                    downtime_count
                        .saturating_sub(usize::from(downtime_due_opt.is_some()))
                        .max(cursor_res.skipped_missed_count) as i64
                } else {
                    downtime_count.max(cursor_res.skipped_missed_count) as i64
                };
                emit_guard_audit_event_for_slot(
                    sched_state,
                    &runtime.db,
                    scope_key,
                    &now_ms.div_euclid(60_000).to_string(),
                    GuardAuditEvent {
                        automation_id: &auto.id,
                        decision: "skipped",
                        reason: "missed_policy_skip",
                        timezone: tz_name,
                        limit: None,
                        observed: Some(observed),
                        next_eligible_at: None,
                    },
                );
            }
            let Some(latest_due) = cursor_res.candidate_slot_ms else {
                continue;
            };
            let minute_bucket = latest_due / 60_000;
            let legacy_slot_key = format!("cron:{}:{}", auto.id, minute_bucket);
            let slot_key = match (is_all_projects, scope_pid.as_deref()) {
                (true, Some(pid)) => format!("cron:{}:{}:{}", auto.id, pid, minute_bucket),
                _ => legacy_slot_key.clone(),
            };
            let effective_max_concurrent = guards_cfg.effective_max_concurrent(false);
            let mut in_quiet_hours = false;
            if let Some(ref qh) = guards_cfg.quiet_hours {
                match crate::schedule::is_in_quiet_hours_tz(now_ms, qh, quiet_tz_name) {
                    Ok(true) => {
                        in_quiet_hours = true;
                        if guards_cfg.catch_up_missed {
                            let next_eligible = crate::schedule::next_quiet_hours_exit_rfc3339(
                                now_ms,
                                qh,
                                quiet_tz_name,
                            );
                            emit_guard_audit_event_for_slot(
                                sched_state,
                                &runtime.db,
                                scope_key,
                                &slot_key,
                                GuardAuditEvent {
                                    automation_id: &auto.id,
                                    decision: "deferred",
                                    reason: "quiet_hours",
                                    timezone: jstr(qh, "timezone").or(quiet_tz_name),
                                    limit: None,
                                    observed: None,
                                    next_eligible_at: next_eligible.as_deref(),
                                },
                            );
                            continue;
                        }
                    }
                    Err(_) => {
                        emit_guard_audit_event_for_slot(
                            sched_state,
                            &runtime.db,
                            scope_key,
                            &slot_key,
                            GuardAuditEvent {
                                automation_id: &auto.id,
                                decision: "skipped",
                                reason: "invalid_quiet_hours",
                                timezone: jstr(qh, "timezone").or(quiet_tz_name),
                                limit: None,
                                observed: None,
                                next_eligible_at: None,
                            },
                        );
                        continue;
                    }
                    Ok(false) => {}
                }
            }
            if !in_quiet_hours && guards_cfg.catch_up_missed && !guards_cfg.overlap_policy_skip {
                let active_reserved = runtime
                    .db
                    .with_conn(|conn| {
                        count_active_concurrent_slots_on_conn(
                            conn,
                            &auto.id,
                            scope_pid.as_deref(),
                            None,
                        )
                    })
                    .unwrap_or(0);
                if active_reserved >= effective_max_concurrent {
                    emit_guard_audit_event_for_slot(
                        sched_state,
                        &runtime.db,
                        scope_key,
                        &slot_key,
                        GuardAuditEvent {
                            automation_id: &auto.id,
                            decision: "deferred",
                            reason: "max_concurrent",
                            timezone: tz_name,
                            limit: Some(effective_max_concurrent),
                            observed: Some(active_reserved),
                            next_eligible_at: None,
                        },
                    );
                    continue;
                }
            }
            let (auto_c, sk_c, legacy_sk_c, scope_c) = (
                auto.clone(),
                slot_key.clone(),
                legacy_slot_key.clone(),
                scope_pid.clone(),
            );
            enum SkipNextCheck {
                Stopped,
                AlreadyHandled,
                Proceed(Option<String>, Option<Box<AutomationRunRecord>>),
            }
            let state = Arc::clone(&runtime.state);
            let data_dir_c = runtime.data_dir.clone();
            let check = run_db_err(&runtime.db, move |db| {
                let _admission = lock_admission(db, &state)?;
                let snap = db.load_automation_schedule_snapshot()?;
                let eff = resolve_project_schedule_state(&auto_c, scope_c.as_deref(), &snap);
                let fresh_settings = af_desk_db::read_settings_json(&data_dir_c);
                let fresh_global_paused =
                    crate::policy_shadow::read_automations_globally_paused(&fresh_settings);
                let project_paused = !eff.project_enabled || eff.project_schedule_paused;
                let stopped = crate::policy_shadow::enforce_stop_policy(
                    db,
                    state.current_host_mode(),
                    fresh_global_paused || eff.global_paused,
                    project_paused,
                )
                .is_err();
                if stopped {
                    return Ok(SkipNextCheck::Stopped);
                }
                if !eff.enabled {
                    return Ok(SkipNextCheck::AlreadyHandled);
                }
                if db.has_automation_run_for_work_key(&auto_c.id, &sk_c)? {
                    return Ok(SkipNextCheck::AlreadyHandled);
                }
                if sk_c != legacy_sk_c
                    && db.has_automation_run_for_work_key_and_project(
                        &auto_c.id,
                        &legacy_sk_c,
                        scope_c.as_deref(),
                    )?
                {
                    return Ok(SkipNextCheck::AlreadyHandled);
                }
                let skipped =
                    db.consume_automation_skip_next(&auto_c, scope_c.as_deref(), &sk_c)?;
                Ok(SkipNextCheck::Proceed(scope_c, skipped.map(Box::new)))
            })
            .await;
            let (eff_pid, skipped) = match check {
                Ok(SkipNextCheck::Stopped) => continue,
                Ok(SkipNextCheck::Proceed(eff_pid, skipped)) => (eff_pid, skipped.map(|r| *r)),
                Ok(SkipNextCheck::AlreadyHandled) | Err(_) => {
                    let _ = runtime.db.load_or_advance_automation_cursor(
                        &AdvanceAutomationCursorRequest {
                            automation_id: &auto.id,
                            project_scope_key: scope_key,
                            schedule_version: &sched_ver,
                            now_ms,
                            missed_slots_ms: &[],
                            catch_up_missed: guards_cfg.catch_up_missed,
                            claim_slot_ms: Some(latest_due),
                            clear_pending: true,
                        },
                    );
                    continue;
                }
            };
            if let Some(skipped) = skipped {
                let _ =
                    runtime
                        .db
                        .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                            automation_id: &auto.id,
                            project_scope_key: scope_key,
                            schedule_version: &sched_ver,
                            now_ms,
                            missed_slots_ms: &[],
                            catch_up_missed: guards_cfg.catch_up_missed,
                            claim_slot_ms: Some(latest_due),
                            clear_pending: true,
                        });
                dispatched.push(skipped);
                continue;
            }
            if in_quiet_hours {
                if let Some(ref qh) = guards_cfg.quiet_hours {
                    let next_eligible =
                        crate::schedule::next_quiet_hours_exit_rfc3339(now_ms, qh, quiet_tz_name);
                    emit_guard_audit_event_for_slot(
                        sched_state,
                        &runtime.db,
                        scope_key,
                        &slot_key,
                        GuardAuditEvent {
                            automation_id: &auto.id,
                            decision: "skipped",
                            reason: "quiet_hours",
                            timezone: jstr(qh, "timezone").or(quiet_tz_name),
                            limit: None,
                            observed: None,
                            next_eligible_at: next_eligible.as_deref(),
                        },
                    );
                }
                let base_wk = normalize_work_key(auto.work_key.as_deref(), &auto.id);
                if let Ok(AutomationAdmissionOutcome::Denied(audit)) = runtime
                    .db
                    .try_admit_automation_run(&AutomationAdmissionRequest {
                        automation_id: &auto.id,
                        project_id: eff_pid.as_deref(),
                        triggered_by: "cron",
                        slot_key: Some(&slot_key),
                        work_key_override: Some(&base_wk),
                        session_id: None,
                        now_ms,
                        max_concurrent: effective_max_concurrent,
                        max_per_day: guards_cfg.max_per_day,
                        quiet_hours_active: true,
                        overlap_policy_skip: guards_cfg.overlap_policy_skip,
                        force: false,
                        allow_when_disabled: true,
                        mode: AutomationAdmissionMode::ReserveSlot,
                        promote_run_id: None,
                        record_skip_run: true,
                    })
                    && let Some(skipped_id) = audit.skipped_run_id
                    && let Ok(skipped_run) = runtime.db.get_automation_run(&skipped_id)
                {
                    dispatched.push(skipped_run);
                }
                let _ =
                    runtime
                        .db
                        .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                            automation_id: &auto.id,
                            project_scope_key: scope_key,
                            schedule_version: &sched_ver,
                            now_ms,
                            missed_slots_ms: &[],
                            catch_up_missed: false,
                            claim_slot_ms: Some(latest_due),
                            clear_pending: true,
                        });
                continue;
            }
            match execute_automation_run_at(
                runtime,
                &auto.id,
                eff_pid.as_deref(),
                "cron",
                None,
                Some(&slot_key),
                now_ms,
            )
            .await
            {
                Ok(run) => {
                    let defer_pending = guards_cfg.catch_up_missed
                        && run.status == "skipped"
                        && matches!(
                            run.skip_reason.as_deref(),
                            Some("concurrency" | "quiet_hours")
                        );
                    if !defer_pending {
                        let _ = runtime.db.load_or_advance_automation_cursor(
                            &AdvanceAutomationCursorRequest {
                                automation_id: &auto.id,
                                project_scope_key: scope_key,
                                schedule_version: &sched_ver,
                                now_ms,
                                missed_slots_ms: &[],
                                catch_up_missed: guards_cfg.catch_up_missed,
                                claim_slot_ms: Some(latest_due),
                                clear_pending: true,
                            },
                        );
                    }
                    dispatched.push(run);
                }
                Err(AutomationExecuteError::Db(DbError::Conflict {
                    code: "max_concurrent" | "quiet_hours",
                    ..
                })) if guards_cfg.catch_up_missed => {}
                Err(_) => {
                    let _ = runtime.db.load_or_advance_automation_cursor(
                        &AdvanceAutomationCursorRequest {
                            automation_id: &auto.id,
                            project_scope_key: scope_key,
                            schedule_version: &sched_ver,
                            now_ms,
                            missed_slots_ms: &[],
                            catch_up_missed: guards_cfg.catch_up_missed,
                            claim_slot_ms: Some(latest_due),
                            clear_pending: true,
                        },
                    );
                }
            }
        }
    }
    dispatched
}

fn is_internal_lifecycle_event(event_type: &str) -> bool {
    event_type.starts_with("automation.")
        || event_type.starts_with("turn.")
        || event_type.starts_with("agent.")
        || event_type.starts_with("session.queue.")
        || matches!(
            event_type,
            "session.created" | "session.updated" | "session.archived"
        )
}

fn push_payload_vals(v: &Value, out: &mut Vec<String>) {
    if let Some(arr) = v.as_array() {
        arr.iter().for_each(|i| push_payload_vals(i, out));
    } else if let Some(s) = v
        .as_str()
        .or_else(|| v.get("name").and_then(Value::as_str))
        .or_else(|| v.get("login").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push(s.to_string());
    }
}

fn matches_event_filter(trigger: &Value, payload: &Value) -> bool {
    let Some(filter) = trigger.get("filter").and_then(Value::as_object) else {
        return true;
    };
    let specs = [
        (
            "labels",
            "/label|/labels|/issue/labels|/pull_request/labels|/pr/labels",
            false,
        ),
        (
            "branches",
            "/branch|/ref|/baseRefName|/headRefName|/pull_request/base/ref|/pull_request/head/ref|/pr/baseRefName|/pr/headRefName|/pr/headBranch|/pr/baseBranch|/pr/branch|/branches",
            true,
        ),
        (
            "authors",
            "/author|/user|/sender|/issue/author|/issue/user|/pr/author|/pr/user|/pull_request/user|/authors",
            false,
        ),
    ];
    specs.iter().all(|&(key, ptrs, strip_refs)| {
        let want: Vec<&str> = filter
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if want.is_empty() {
            return true;
        }
        let mut actual = Vec::new();
        for p in ptrs.split('|') {
            if let Some(v) = payload.pointer(p) {
                push_payload_vals(v, &mut actual);
            }
        }
        want.iter().any(|w| {
            actual.iter().any(|a| {
                let n = if strip_refs {
                    a.strip_prefix("refs/heads/")
                        .or_else(|| a.strip_prefix("refs/tags/"))
                        .unwrap_or(a)
                } else {
                    a.as_str()
                };
                n.eq_ignore_ascii_case(w)
            })
        })
    })
}

fn safe_http_event_url(raw: Option<&str>) -> &str {
    raw.filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        .unwrap_or("")
}

fn string_id_array(val: Option<&Value>) -> Vec<Value> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| Value::String(s.to_string()))
        .collect()
}

fn is_trusted_external_author(payload: &Value, nested: Option<&Value>) -> bool {
    if payload.get("untrustedExternal").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    let assoc = nested
        .and_then(|n| {
            n.get("authorAssociation")
                .or_else(|| n.get("author_association"))
        })
        .or_else(|| {
            payload
                .get("authorAssociation")
                .or_else(|| payload.get("author_association"))
        })
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    matches!(assoc.as_deref(), Some("owner" | "member" | "collaborator"))
}

fn sanitize_string_list(val: Option<&Value>, max_items: usize, max_len: usize) -> Vec<Value> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(max_items)
        .filter_map(|i| i.as_str().or_else(|| i.get("name").and_then(Value::as_str)))
        .map(|s| Value::String(strip_unsafe_event_chars(s.trim(), max_len)))
        .collect()
}

fn sanitize_issue_event_payload(event_type: &str, payload: &Value) -> Value {
    let issue_obj = payload.get("issue");
    let trusted = is_trusted_external_author(payload, issue_obj);
    let mut safe_issue = Map::new();
    if let Some(iss) = issue_obj.and_then(Value::as_object) {
        for k in ["projectId", "number", "state", "comments"] {
            if let Some(v) = iss.get(k) {
                safe_issue.insert(k.to_string(), v.clone());
            }
        }
        if let Some(author) = iss.get("author").and_then(Value::as_str) {
            safe_issue.insert(
                "author".to_string(),
                json!(strip_unsafe_event_chars(author, 128)),
            );
        }
        if let Some(url) = iss.get("url").and_then(Value::as_str) {
            safe_issue.insert("url".to_string(), json!(safe_http_event_url(Some(url))));
        }
        if iss.get("labels").is_some() {
            safe_issue.insert(
                "labels".to_string(),
                Value::Array(sanitize_string_list(iss.get("labels"), 32, 64)),
            );
        }
        if trusted {
            if let Some(title) = iss.get("title").and_then(Value::as_str) {
                safe_issue.insert(
                    "title".to_string(),
                    json!(strip_unsafe_event_chars(title, 512)),
                );
            }
            if let Some(body) = iss.get("body").and_then(Value::as_str) {
                safe_issue.insert(
                    "body".to_string(),
                    json!(strip_unsafe_event_chars(body, 2_000)),
                );
            }
        }
    }
    let mut out = json!({
        "projectId": payload.get("projectId").cloned().unwrap_or(Value::Null),
        "issue": Value::Object(safe_issue),
        "untrustedExternal": !trusted,
    });
    if let Some(dk) = payload.get("dedupKey").and_then(Value::as_str) {
        out["dedupKey"] = json!(strip_unsafe_event_chars(dk, 256));
    }
    if let Some(labels) = payload.get("labels") {
        out["labels"] = Value::Array(sanitize_string_list(Some(labels), 32, 64));
    }
    if event_type == "issue.labeled" {
        out["added"] = Value::Array(sanitize_string_list(payload.get("added"), 32, 64));
    }
    if event_type == "issue.commented" {
        let comments: Vec<Value> = payload
            .get("comments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(10)
            .filter(|c| c.get("fromSelf").and_then(Value::as_bool) != Some(true))
            .map(|c| {
                let c_trusted = is_trusted_external_author(c, None);
                let mut cm = Map::new();
                for k in ["id", "createdAt", "fromSelf"] {
                    if let Some(v) = c.get(k) {
                        cm.insert(k.to_string(), v.clone());
                    }
                }
                if let Some(author) = c.get("author").and_then(Value::as_str) {
                    cm.insert(
                        "author".to_string(),
                        json!(strip_unsafe_event_chars(author, 128)),
                    );
                }
                if let Some(url) = c.get("url").and_then(Value::as_str) {
                    cm.insert("url".to_string(), json!(safe_http_event_url(Some(url))));
                }
                if c_trusted && let Some(body) = c.get("body").and_then(Value::as_str) {
                    cm.insert(
                        "body".to_string(),
                        json!(strip_unsafe_event_chars(body, 2_000)),
                    );
                }
                cm.insert("untrustedExternal".to_string(), json!(!c_trusted));
                Value::Object(cm)
            })
            .collect();
        out["comments"] = Value::Array(comments);
    }
    out
}

fn sanitize_pr_checks_summary(raw: &Value) -> Value {
    let mut out = Map::new();
    if let Some(state) = raw.get("state").and_then(Value::as_str) {
        out.insert(
            "state".to_string(),
            json!(strip_unsafe_event_chars(state, 32)),
        );
    }
    for k in ["total", "passed", "failed", "pending"] {
        if let Some(n) = raw.get(k).and_then(Value::as_i64) {
            out.insert(k.to_string(), json!(n));
        }
    }
    Value::Object(out)
}

fn sanitize_pr_event_payload(event_type: &str, payload: &Value) -> Value {
    let pr_obj = payload.get("pr");
    let trusted = is_trusted_external_author(payload, pr_obj);
    let mut safe_pr = Map::new();
    if let Some(pr) = pr_obj.and_then(Value::as_object) {
        for k in ["projectId", "number", "state", "headSha"] {
            if let Some(v) = pr.get(k) {
                safe_pr.insert(k.to_string(), v.clone());
            }
        }
        if let Some(checks) = pr.get("checks").filter(|v| v.is_object()) {
            safe_pr.insert("checks".to_string(), sanitize_pr_checks_summary(checks));
        }
        for k in ["author", "baseBranch"] {
            if let Some(s) = pr.get(k).and_then(Value::as_str) {
                safe_pr.insert(k.to_string(), json!(strip_unsafe_event_chars(s, 256)));
            }
        }
        if trusted && let Some(s) = pr.get("headBranch").and_then(Value::as_str) {
            safe_pr.insert(
                "headBranch".to_string(),
                json!(strip_unsafe_event_chars(s, 256)),
            );
        }
        if let Some(url) = pr.get("url").and_then(Value::as_str) {
            safe_pr.insert("url".to_string(), json!(safe_http_event_url(Some(url))));
        }
        if trusted && let Some(title) = pr.get("title").and_then(Value::as_str) {
            safe_pr.insert(
                "title".to_string(),
                json!(strip_unsafe_event_chars(title, 512)),
            );
        }
    }
    let mut out = json!({
        "projectId": payload.get("projectId").cloned().unwrap_or(Value::Null),
        "pr": Value::Object(safe_pr),
        "untrustedExternal": !trusted,
    });
    if let Some(dk) = payload.get("dedupKey").and_then(Value::as_str) {
        out["dedupKey"] = json!(strip_unsafe_event_chars(dk, 256));
    }
    if event_type == "pr.review_requested" {
        out["reviewers"] = Value::Array(sanitize_string_list(payload.get("reviewers"), 32, 128));
    }
    out
}

pub fn sanitize_automation_event_payload(event_type: &str, payload: &Value) -> Value {
    let canonical = canonical_automation_event_name(event_type);
    if canonical == "session.pr_feedback" {
        return json!({
            "sessionId": payload.get("sessionId").cloned().unwrap_or(Value::Null),
            "projectId": payload.get("projectId").cloned().unwrap_or(Value::Null),
            "repository": payload.get("repository").cloned().unwrap_or(Value::Null),
            "prNumber": payload.get("prNumber").cloned().unwrap_or(Value::Null),
            "headSha": payload.get("headSha").cloned().unwrap_or(Value::Null),
            "category": payload.get("category").cloned().unwrap_or(Value::Null),
            "url": safe_http_event_url(payload.get("url").and_then(Value::as_str)),
            "inboxItemId": payload.get("inboxItemId").cloned().unwrap_or(Value::Null),
            "reviewIds": string_id_array(payload.get("reviewIds")),
            "commentIds": string_id_array(payload.get("commentIds")),
            "untrustedExternal": true,
        });
    }
    if payload
        .pointer("/item/kind")
        .and_then(Value::as_str)
        .is_some_and(|k| k == "pr_review")
    {
        let item = &payload["item"];
        let pr = item.get("pr");
        let safe_pr = pr.map(|p| {
            json!({
                "repository": p.get("repository").cloned().unwrap_or(Value::Null),
                "number": p.get("number").cloned().unwrap_or(Value::Null),
                "url": safe_http_event_url(p.get("url").and_then(Value::as_str)),
                "headSha": p.get("headSha").cloned().unwrap_or(Value::Null),
            })
        });
        return json!({
            "item": {
                "id": item.get("id").cloned().unwrap_or(Value::Null),
                "kind": "pr_review",
                "status": item.get("status").cloned().unwrap_or(Value::Null),
                "projectId": item.get("projectId").cloned().unwrap_or(Value::Null),
                "sessionId": item.get("sessionId").cloned().unwrap_or(Value::Null),
                "pr": safe_pr.unwrap_or(Value::Null),
            },
            "inboxItemId": item.get("id").cloned().unwrap_or(Value::Null),
            "projectId": item.get("projectId").cloned().unwrap_or(Value::Null),
            "category": payload.get("category").cloned().unwrap_or(Value::Null),
            "headSha": payload.get("headSha").cloned().unwrap_or(Value::Null),
            "untrustedExternal": true,
        });
    }
    if canonical.starts_with("issue.") {
        return sanitize_issue_event_payload(canonical, payload);
    }
    if canonical.starts_with("pr.") {
        return sanitize_pr_event_payload(canonical, payload);
    }
    payload.clone()
}

pub(crate) fn pr_feedback_slot_work_key(event_type: &str, payload: &Value) -> Option<String> {
    if event_type == "session.pr_feedback" {
        let repo = payload
            .get("repository")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let pr = payload.get("prNumber").and_then(Value::as_i64)?;
        let head = payload
            .get("headSha")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let sid = payload
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        return Some(format!(
            "pr_feedback:{}:{pr}:{head}:{sid}",
            repo.to_ascii_lowercase()
        ));
    }
    payload
        .get("dedupKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|k| format!("event:{k}"))
}

#[cfg(any(test, feature = "test-support"))]
pub async fn dispatch_automation_event(
    runtime: &AutomationRuntime,
    event_type: &str,
    project_id: Option<&str>,
    payload: &Value,
) -> Vec<AutomationRunRecord> {
    let scope = RecallProjectScope::Unrestricted;
    dispatch_automation_event_with_outcome(runtime, event_type, project_id, payload, &scope)
        .await
        .0
}

pub use crate::automation_scope::runs_in_every_project;

pub fn automation_run_project(
    db: &DeskDb,
    scope: &RecallProjectScope,
    automation_id: &str,
    requested: Option<String>,
) -> Result<Option<String>, DbError> {
    if !scope.is_restricted() || requested.as_deref().is_some_and(|id| !id.is_empty()) {
        return Ok(requested);
    }
    if !runs_in_every_project(&db.get_automation(automation_id)?.target) {
        return Ok(None);
    }
    default_project_in_scope(db, &Registry::aliases(db)?, scope).map(Some)
}

fn event_automations(
    db: &DeskDb,
    scope: &RecallProjectScope,
) -> Result<(Vec<AutomationRecord>, Option<String>), DbError> {
    let mut automations = db.list_automations()?;
    if !scope.is_restricted() {
        return Ok((automations, None));
    }
    let aliases = Registry::aliases(db)?;
    retain_automations(db, &aliases, scope, &mut automations)?;
    let default_project = default_project_in_scope(db, &aliases, scope).ok();
    if default_project.is_none() {
        automations.retain(|automation| !runs_in_every_project(&automation.target));
    }
    Ok((automations, default_project))
}

pub async fn dispatch_automation_event_with_outcome(
    runtime: &AutomationRuntime,
    event_type: &str,
    project_id: Option<&str>,
    payload: &Value,
    scope: &RecallProjectScope,
) -> (Vec<AutomationRunRecord>, bool) {
    let mut completed = HashSet::new();
    dispatch_automation_event_skipping_completed(
        runtime,
        event_type,
        project_id,
        payload,
        scope,
        &mut completed,
    )
    .await
}

async fn dispatch_automation_event_skipping_completed(
    runtime: &AutomationRuntime,
    event_type: &str,
    project_id: Option<&str>,
    payload: &Value,
    scope: &RecallProjectScope,
    completed: &mut HashSet<String>,
) -> (Vec<AutomationRunRecord>, bool) {
    let canonical_event = canonical_automation_event_name(event_type);
    if is_internal_lifecycle_event(canonical_event) {
        return (Vec::new(), false);
    }
    if canonical_event == "issue.commented"
        && let Some(arr) = payload.get("comments").and_then(Value::as_array)
        && !arr.is_empty()
        && arr
            .iter()
            .all(|c| c.get("fromSelf").and_then(Value::as_bool) == Some(true))
    {
        return (Vec::new(), false);
    }
    let event_scope = scope.clone();
    let listed = run_db_err(&runtime.db, move |db| event_automations(db, &event_scope)).await;
    let Ok((automations, default_project)) = listed else {
        return (Vec::new(), true);
    };
    let safe_payload = sanitize_automation_event_payload(canonical_event, payload);
    let slot_work_key = pr_feedback_slot_work_key(canonical_event, &safe_payload);
    let mut dispatched = Vec::new();
    let mut deferred = false;
    for auto in automations {
        if completed.contains(&auto.id) {
            continue;
        }
        if !jstr(&auto.trigger, "type")
            .unwrap_or("manual")
            .eq_ignore_ascii_case("event")
            || jstr(&auto.trigger, "event").map(canonical_automation_event_name)
                != Some(canonical_event)
            || !matches_event_filter(&auto.trigger, payload)
        {
            continue;
        }
        let target_pid = target_project_id(&auto.target);
        if let (Some(want), Some(actual)) = (target_pid, project_id)
            && want != actual
        {
            continue;
        }
        let default_pid = default_project
            .as_deref()
            .filter(|_| runs_in_every_project(&auto.target));
        let explicit_or_target = project_id
            .or(target_pid)
            .or(default_pid)
            .map(ToString::to_string);
        let auto_c = auto.clone();
        let ev_data_dir = runtime.data_dir.clone();
        let ev_host_mode = runtime.state.current_host_mode();
        let ev_check = run_db_err(&runtime.db, move |db| {
            let snap = db.load_automation_schedule_snapshot()?;
            let settings = af_desk_db::read_settings_json(&ev_data_dir);
            let global_paused = crate::policy_shadow::read_automations_globally_paused(&settings);
            let check_pid = if explicit_or_target.is_some() {
                explicit_or_target.clone()
            } else if is_bot_targeted_automation(&auto_c.target) {
                None
            } else {
                let global_eff = resolve_project_schedule_state(&auto_c, None, &snap);
                if !global_eff.effective_auto_enabled {
                    return Ok(Ok(None));
                }
                resolve_effective_project_id(db, &auto_c, None)
            };
            let eff = resolve_project_schedule_state(&auto_c, check_pid.as_deref(), &snap);
            if !eff.effective_auto_enabled {
                return Ok(Ok(None));
            }
            let project_paused = !eff.project_enabled || eff.project_schedule_paused;
            if crate::policy_shadow::enforce_stop_policy(
                db,
                ev_host_mode,
                global_paused || eff.global_paused,
                project_paused,
            )
            .is_err()
            {
                return Ok(Err(()));
            }
            Ok(Ok(Some(check_pid)))
        })
        .await;
        let resolved_pid = match ev_check {
            Ok(Ok(Some(pid))) => pid,
            Ok(Ok(None)) => {
                completed.insert(auto.id.clone());
                continue;
            }
            Ok(Err(())) | Err(_) => {
                deferred = true;
                continue;
            }
        };
        match execute_automation_run(
            runtime,
            &auto.id,
            resolved_pid.as_deref(),
            "event",
            Some(&safe_payload),
            slot_work_key.as_deref(),
        )
        .await
        {
            Ok(run) => {
                completed.insert(auto.id.clone());
                dispatched.push(run);
            }
            Err(AutomationExecuteError::PolicyDenied(
                af_protocol::policy::PolicyDenyReason::HostBootHold
                | af_protocol::policy::PolicyDenyReason::EstopActive
                | af_protocol::policy::PolicyDenyReason::ScopePaused
                | af_protocol::policy::PolicyDenyReason::ProjectPaused,
            ))
            | Err(AutomationExecuteError::ProviderUpdateInProgress)
            | Err(AutomationExecuteError::Conflict(_)) => {
                deferred = true;
            }
            Err(AutomationExecuteError::Db(DbError::InvalidInput {
                code: "automation_slot_taken",
                ..
            })) => {
                completed.insert(auto.id.clone());
            }
            Err(AutomationExecuteError::Db(_)) => {
                deferred = true;
            }
            Err(AutomationExecuteError::PolicyDenied(_)) => {
                completed.insert(auto.id.clone());
            }
        }
    }
    (dispatched, deferred)
}

async fn handle_automation_event(
    runtime: &AutomationRuntime,
    session_id: Option<String>,
    event_type: &str,
    payload: &Value,
    completed: &mut HashSet<String>,
) -> (Vec<AutomationRunRecord>, bool) {
    if event_type == "session.pr_feedback" {
        return (Vec::new(), false);
    }
    if let Some(sid) = session_id {
        let turn_id = payload
            .get("turnId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let is_auto = run_db_err(&runtime.db, move |db| match turn_id.as_deref() {
            Some(tid) => db.is_automation_run_turn(&sid, tid),
            None => db.is_automation_run_session(&sid),
        })
        .await;
        match is_auto {
            Ok(true) => return (Vec::new(), false),
            Ok(false) => {}
            Err(_) => return (Vec::new(), true),
        }
    }
    let scope = RecallProjectScope::Unrestricted;
    dispatch_automation_event_skipping_completed(
        runtime,
        event_type,
        payload.get("projectId").and_then(Value::as_str),
        payload,
        &scope,
        completed,
    )
    .await
}

async fn replay_automation_events_from_cursor_with_batch(
    runtime: &AutomationRuntime,
    last_event_seq: &mut i64,
    completed_by_seq: &mut HashMap<i64, HashSet<String>>,
    batch_limit: usize,
) -> Result<(usize, bool), DbError> {
    let batch_limit = batch_limit.max(1);
    let target_seq = run_db_err(&runtime.db, |db| db.head_seq()).await?;
    let mut dispatched = 0usize;
    let mut deferred = false;
    while *last_event_seq < target_seq {
        let after_seq = *last_event_seq;
        let events = run_db_err(&runtime.db, move |db| {
            db.list_events_in_range(after_seq, target_seq, batch_limit)
        })
        .await?;
        if events.is_empty() {
            break;
        }
        let mut progressed = false;
        for ev in events {
            let entry = completed_by_seq.entry(ev.seq).or_default();
            let (runs, ev_deferred) =
                handle_automation_event(runtime, ev.session_id, &ev.event_type, &ev.payload, entry)
                    .await;
            dispatched += runs.len();
            if ev_deferred {
                deferred = true;
                break;
            }
            completed_by_seq.remove(&ev.seq);
            if ev.seq > *last_event_seq {
                *last_event_seq = ev.seq;
                completed_by_seq.retain(|&s, _| s > *last_event_seq);
                progressed = true;
            }
        }
        if deferred || !progressed {
            break;
        }
    }
    Ok((dispatched, deferred))
}

pub async fn replay_automation_events_from_cursor(
    runtime: &AutomationRuntime,
    last_event_seq: &mut i64,
    completed_by_seq: &mut HashMap<i64, HashSet<String>>,
) -> Result<(usize, bool), DbError> {
    const BATCH_LIMIT: usize = 200;
    replay_automation_events_from_cursor_with_batch(
        runtime,
        last_event_seq,
        completed_by_seq,
        BATCH_LIMIT,
    )
    .await
}

fn capture_automation_cursor_and_subscribe(
    db: &DeskDb,
    realtime: &Batch4State,
) -> (
    Option<i64>,
    String,
    broadcast::Receiver<crate::event_hub::RealtimeEvent>,
) {
    let subscribed_at_ts = chrono::Utc::now().to_rfc3339();
    let initial_seq = db.head_seq().ok();
    let event_rx = realtime.subscribe();
    (initial_seq, subscribed_at_ts, event_rx)
}

fn load_event_seq_floor_before_ts(db: &DeskDb, ts: &str) -> Result<i64, DbError> {
    db.with_conn(|conn| {
        let floor_seq: i64 = conn.query_row(
            "SELECT COALESCE(MIN(seq) - 1, (SELECT COALESCE(MAX(seq), 0) FROM events)) FROM events WHERE ts >= ?1",
            [ts],
            |row| row.get(0),
        )?;
        Ok(floor_seq)
    })
}

fn record_uninitialized_live_event_seq(
    last_event_seq: &Option<i64>,
    earliest_live_seq_seen: &mut Option<i64>,
    ev_seq: i64,
) {
    if last_event_seq.is_none() && ev_seq > 0 {
        *earliest_live_seq_seen =
            Some(earliest_live_seq_seen.map_or(ev_seq, |existing| existing.min(ev_seq)));
    }
}

const MAX_PENDING_NON_PERSISTED: usize = 256;

fn enqueue_pending_non_persisted(
    queue: &mut VecDeque<(crate::event_hub::RealtimeEvent, HashSet<String>)>,
    ev: crate::event_hub::RealtimeEvent,
    completed: HashSet<String>,
) {
    while queue.len() >= MAX_PENDING_NON_PERSISTED {
        queue.pop_front();
    }
    queue.push_back((ev, completed));
}

fn drain_pending_uninitialized_events(
    event_rx: &mut broadcast::Receiver<crate::event_hub::RealtimeEvent>,
    events_open: &mut bool,
    last_event_seq: &Option<i64>,
    earliest_live_seq_seen: &mut Option<i64>,
    saw_uninitialized_lag: &mut bool,
    pending_non_persisted: &mut VecDeque<(crate::event_hub::RealtimeEvent, HashSet<String>)>,
) {
    if last_event_seq.is_some() || !*events_open {
        return;
    }
    loop {
        match event_rx.try_recv() {
            Ok(ev) => {
                if ev.seq > 0 {
                    record_uninitialized_live_event_seq(
                        last_event_seq,
                        earliest_live_seq_seen,
                        ev.seq,
                    );
                } else {
                    enqueue_pending_non_persisted(pending_non_persisted, ev, HashSet::new());
                }
            }
            Err(broadcast::error::TryRecvError::Lagged(_)) => {
                if earliest_live_seq_seen.is_none() {
                    *saw_uninitialized_lag = true;
                }
                continue;
            }
            Err(broadcast::error::TryRecvError::Empty) => break,
            Err(broadcast::error::TryRecvError::Closed) => {
                *events_open = false;
                break;
            }
        }
    }
}

async fn dispatch_live_automation_event_with_completed(
    runtime: &AutomationRuntime,
    ev: crate::event_hub::RealtimeEvent,
    last_event_seq: &mut i64,
    completed_by_seq: &mut HashMap<i64, HashSet<String>>,
    non_persisted_completed: &mut HashSet<String>,
) -> bool {
    if ev.seq > 0 && ev.seq <= *last_event_seq {
        return false;
    }
    if ev.seq <= 0 {
        let (_, ev_deferred) = handle_automation_event(
            runtime,
            ev.session_id,
            &ev.event_type,
            &ev.payload,
            non_persisted_completed,
        )
        .await;
        return ev_deferred;
    }
    let entry = completed_by_seq.entry(ev.seq).or_default();
    let (_, ev_deferred) =
        handle_automation_event(runtime, ev.session_id, &ev.event_type, &ev.payload, entry).await;
    if ev_deferred {
        true
    } else {
        completed_by_seq.remove(&ev.seq);
        if ev.seq > *last_event_seq {
            *last_event_seq = ev.seq;
            completed_by_seq.retain(|&s, _| s > *last_event_seq);
        }
        false
    }
}

#[cfg(test)]
async fn dispatch_live_automation_event(
    runtime: &AutomationRuntime,
    ev: crate::event_hub::RealtimeEvent,
    last_event_seq: &mut i64,
    completed_by_seq: &mut HashMap<i64, HashSet<String>>,
) -> bool {
    let mut ephemeral = HashSet::new();
    dispatch_live_automation_event_with_completed(
        runtime,
        ev,
        last_event_seq,
        completed_by_seq,
        &mut ephemeral,
    )
    .await
}

struct AutomationRecoveryState {
    last_event_seq: Option<i64>,
    earliest_live_seq_seen: Option<i64>,
    saw_uninitialized_lag: bool,
    subscribed_at_ts: String,
    pending_non_persisted: VecDeque<(crate::event_hub::RealtimeEvent, HashSet<String>)>,
    completed_by_seq: HashMap<i64, HashSet<String>>,
    needs_replay: bool,
}

impl AutomationRecoveryState {
    #[cfg(test)]
    fn new(last_event_seq: Option<i64>) -> Self {
        Self::new_with_subscribed_at(last_event_seq, chrono::Utc::now().to_rfc3339())
    }

    fn new_with_subscribed_at(last_event_seq: Option<i64>, subscribed_at_ts: String) -> Self {
        Self {
            last_event_seq,
            earliest_live_seq_seen: None,
            saw_uninitialized_lag: false,
            subscribed_at_ts,
            pending_non_persisted: VecDeque::new(),
            completed_by_seq: HashMap::new(),
            needs_replay: true,
        }
    }
}

async fn recover_automation_cursor_after_drain(
    runtime: &AutomationRuntime,
    event_rx: &mut broadcast::Receiver<crate::event_hub::RealtimeEvent>,
    events_open: &mut bool,
    recovery: &mut AutomationRecoveryState,
) -> bool {
    if recovery.last_event_seq.is_none() {
        let head_seq = match run_db_err(&runtime.db, |db| db.head_seq()).await {
            Ok(seq) => seq,
            Err(_) => return false,
        };
        let subscribed_at_ts = recovery.subscribed_at_ts.clone();
        let floor_seq = match run_db_err(&runtime.db, move |db| {
            load_event_seq_floor_before_ts(db, &subscribed_at_ts)
        })
        .await
        {
            Ok(seq) => seq,
            Err(_) => return false,
        };
        drain_pending_uninitialized_events(
            event_rx,
            events_open,
            &recovery.last_event_seq,
            &mut recovery.earliest_live_seq_seen,
            &mut recovery.saw_uninitialized_lag,
            &mut recovery.pending_non_persisted,
        );
        let init_seq = if recovery.saw_uninitialized_lag {
            recovery.earliest_live_seq_seen = None;
            recovery.saw_uninitialized_lag = false;
            floor_seq
        } else {
            match recovery.earliest_live_seq_seen.take() {
                Some(earliest) if earliest > 0 => head_seq.min(earliest.saturating_sub(1)),
                _ => head_seq.max(floor_seq),
            }
        };
        recovery.last_event_seq = Some(init_seq);
    }
    if recovery.needs_replay
        && let Some(seq) = recovery.last_event_seq.as_mut()
    {
        match replay_automation_events_from_cursor(runtime, seq, &mut recovery.completed_by_seq)
            .await
        {
            Ok((_, deferred)) => recovery.needs_replay = deferred,
            Err(_) => return false,
        }
        if recovery.needs_replay {
            return false;
        }
    }
    if let Some(seq) = recovery.last_event_seq.as_mut() {
        let pending_count = recovery.pending_non_persisted.len();
        for _ in 0..pending_count {
            let Some((ev, mut completed)) = recovery.pending_non_persisted.pop_front() else {
                break;
            };
            let deferred = dispatch_live_automation_event_with_completed(
                runtime,
                ev.clone(),
                seq,
                &mut recovery.completed_by_seq,
                &mut completed,
            )
            .await;
            if deferred {
                recovery.pending_non_persisted.push_front((ev, completed));
                recovery.needs_replay = true;
                return false;
            }
        }
    }
    true
}

async fn process_live_automation_event(
    runtime: &AutomationRuntime,
    event_rx: &mut broadcast::Receiver<crate::event_hub::RealtimeEvent>,
    events_open: &mut bool,
    recovery: &mut AutomationRecoveryState,
    ev: crate::event_hub::RealtimeEvent,
) {
    if recovery.last_event_seq.is_none() && ev.seq <= 0 {
        enqueue_pending_non_persisted(&mut recovery.pending_non_persisted, ev, HashSet::new());
        let _ =
            recover_automation_cursor_after_drain(runtime, event_rx, events_open, recovery).await;
        return;
    }
    record_uninitialized_live_event_seq(
        &recovery.last_event_seq,
        &mut recovery.earliest_live_seq_seen,
        ev.seq,
    );
    if !recover_automation_cursor_after_drain(runtime, event_rx, events_open, recovery).await {
        if ev.seq <= 0 {
            enqueue_pending_non_persisted(&mut recovery.pending_non_persisted, ev, HashSet::new());
        }
        return;
    }
    let Some(seq) = recovery.last_event_seq.as_mut() else {
        if ev.seq <= 0 {
            enqueue_pending_non_persisted(&mut recovery.pending_non_persisted, ev, HashSet::new());
        }
        return;
    };
    let mut completed = HashSet::new();
    let deferred = dispatch_live_automation_event_with_completed(
        runtime,
        ev.clone(),
        seq,
        &mut recovery.completed_by_seq,
        &mut completed,
    )
    .await;
    if deferred {
        if ev.seq <= 0 {
            enqueue_pending_non_persisted(&mut recovery.pending_non_persisted, ev, completed);
        }
        recovery.needs_replay = true;
    }
}

async fn handle_automation_event_lag(
    runtime: &AutomationRuntime,
    event_rx: &mut broadcast::Receiver<crate::event_hub::RealtimeEvent>,
    events_open: &mut bool,
    recovery: &mut AutomationRecoveryState,
) -> bool {
    if recovery.last_event_seq.is_none() && recovery.earliest_live_seq_seen.is_none() {
        recovery.saw_uninitialized_lag = true;
    }
    recovery.needs_replay = true;
    recover_automation_cursor_after_drain(runtime, event_rx, events_open, recovery).await
}

async fn run_automation_timer_tick(
    runtime: &AutomationRuntime,
    power_gate: &Arc<PowerGate>,
    sched_state: &mut AutomationSchedulerState,
    event_rx: &mut broadcast::Receiver<crate::event_hub::RealtimeEvent>,
    events_open: &mut bool,
    recovery: &mut AutomationRecoveryState,
    now_ms: i64,
) {
    let _ = recover_automation_cursor_after_drain(runtime, event_rx, events_open, recovery).await;
    let _ = run_automation_scheduler_tick(runtime, power_gate, sched_state, now_ms).await;
}

#[cfg(test)]
async fn ensure_automation_cursor_initialized(
    runtime: &AutomationRuntime,
    last_event_seq: &mut Option<i64>,
    earliest_live_seq_seen: &mut Option<i64>,
) -> bool {
    if last_event_seq.is_some() {
        return true;
    }
    match run_db_err(&runtime.db, |db| db.head_seq()).await {
        Ok(head_seq) => {
            let init_seq = match earliest_live_seq_seen.take() {
                Some(earliest) if earliest > 0 => head_seq.min(earliest.saturating_sub(1)),
                _ => head_seq,
            };
            *last_event_seq = Some(init_seq);
            true
        }
        Err(_) => false,
    }
}

pub fn spawn_automation_scheduler(
    db: Arc<DeskDb>,
    state: Arc<SessionRuntimeState>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    power_gate: Arc<PowerGate>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let (last_event_seq, subscribed_at_ts, mut event_rx) =
        capture_automation_cursor_and_subscribe(&db, &realtime);
    let runtime = AutomationRuntime {
        db,
        state,
        realtime,
        data_dir,
    };
    let boot_ms = now_millis();
    tokio::spawn(async move {
        let db_release = Arc::clone(&runtime.db);
        let _ = tokio::task::spawn_blocking(move || {
            let _ = db_release.release_stale_automation_reservations(
                None,
                boot_ms.saturating_sub(1),
                boot_ms,
            );
        })
        .await;
        let mut recovery =
            AutomationRecoveryState::new_with_subscribed_at(last_event_seq, subscribed_at_ts);
        if let Some(ref mut seq) = recovery.last_event_seq
            && let Ok((_, deferred)) =
                replay_automation_events_from_cursor(&runtime, seq, &mut recovery.completed_by_seq)
                    .await
        {
            recovery.needs_replay = deferred;
        }
        let mut sched_state = AutomationSchedulerState::new(boot_ms);
        let mut ticker = tokio::time::interval(Duration::from_secs(AUTOMATION_SCHEDULER_TICK_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        let mut events_open = true;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() { break; }
                    run_automation_timer_tick(
                        &runtime,
                        &power_gate,
                        &mut sched_state,
                        &mut event_rx,
                        &mut events_open,
                        &mut recovery,
                        now_millis(),
                    )
                    .await;
                }
                ev_res = event_rx.recv(), if events_open => {
                    if *shutdown_rx.borrow() { break; }
                    match ev_res {
                        Ok(ev) => {
                            process_live_automation_event(
                                &runtime,
                                &mut event_rx,
                                &mut events_open,
                                &mut recovery,
                                ev,
                            )
                            .await;
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            let _ = handle_automation_event_lag(
                                &runtime,
                                &mut event_rx,
                                &mut events_open,
                                &mut recovery,
                            )
                            .await;
                        }
                        Err(broadcast::error::RecvError::Closed) => events_open = false,
                    }
                }
                changed = shutdown_rx.changed() => if changed.is_err() || *shutdown_rx.borrow() { break; }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use chrono::{DateTime, TimeZone, Utc};

    use super::*;
    use crate::power_gate::FakePowerStateProvider;

    fn test_db_runtime(label: &str) -> (PathBuf, AutomationRuntime, String) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-auto-unit-{label}-{}-{nanos}",
            std::process::id()
        ));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        std::fs::create_dir_all(&data_dir).expect("mkdir data");
        std::fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
        let db = Arc::new(DeskDb::open(&data_dir.join("desk.db"), None).expect("open db"));
        let (proj, _) = db
            .create_project(&json!({
                "name": "GuardProj",
                "path": repo_dir.display().to_string()
            }))
            .expect("create project");
        let runtime = AutomationRuntime {
            db,
            state: Arc::new(crate::session_state::SessionRuntimeState::new(Arc::new(
                crate::runtime_state::BotRuntimeState::new(Arc::new(
                    crate::runtime_state::ExecEnvState::default(),
                )),
            ))),
            realtime: Arc::new(Batch4State::default()),
            data_dir,
        };
        (root, runtime, proj.id)
    }

    fn stored_run_statuses(runtime: &AutomationRuntime, automation_id: &str) -> Vec<String> {
        runtime
            .db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT status FROM automation_runs WHERE automation_id = ?1 ORDER BY rowid",
                )?;
                let rows = stmt.query_map([automation_id], |row| row.get(0))?;
                Ok(rows.collect::<Result<Vec<String>, _>>()?)
            })
            .expect("read runs")
    }

    fn enqueue_waiting_run(
        runtime: &AutomationRuntime,
        automation_id: &str,
        pid: &str,
        provider_id: &str,
    ) -> (String, String) {
        let (session, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "waiting",
                    "provider": provider_id,
                    "projectId": pid,
                    "startedBy": { "kind": "user" },
                    "startMeta": { "autonomyExplicit": true, "elevationGrant": "owner" },
                    "status": "queued"
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("waiting session");
        let outcome = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id,
                project_id: Some(pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: None,
                session_id: Some(&session.id),
                now_ms: now_millis(),
                max_concurrent: 1,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::EnqueueWait,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("enqueue");
        match outcome {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => (run_id, session.id),
            other => panic!("expected waiting row, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_unregistered_provider_is_refused_only_after_stop_and_guard_checks() {
        let (root, runtime, pid) = test_db_runtime("unregistered-guards");
        let settings_path = runtime.data_dir.join("settings.json");
        let create = |enabled: bool, guards: Value| {
            runtime
                .db
                .create_automation(&json!({
                    "name": "guarded",
                    "enabled": enabled,
                    "trigger": { "type": "manual" },
                    "action": { "type": "start_session", "prompt": "hi", "provider": "cursor" },
                    "guards": guards,
                    "target": { "type": "project", "projectId": pid }
                }))
                .expect("create automation")
        };
        let run = async |automation_id: &str| {
            execute_automation_run(
                &runtime,
                automation_id,
                Some(&pid),
                "event",
                None,
                Some("s"),
            )
            .await
        };

        let off = create(false, json!({}));
        assert!(matches!(
            run(&off.id).await,
            Err(AutomationExecuteError::Db(DbError::InvalidInput {
                code: "disabled",
                ..
            }))
        ));
        assert!(stored_run_statuses(&runtime, &off.id).is_empty());

        let quiet = create(
            true,
            json!({ "quietHours": { "start": "00:00", "end": "23:59", "timezone": "UTC" } }),
        );
        let at_noon = Utc
            .with_ymd_and_hms(2026, 6, 10, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let skipped = execute_automation_run_at(
            &runtime,
            &quiet.id,
            Some(&pid),
            "event",
            None,
            Some("s"),
            at_noon,
        )
        .await
        .unwrap_or_else(|_| panic!("quiet hours must leave a skipped record"));
        assert_eq!(skipped.status, "skipped");

        let stopped = create(true, json!({}));
        let paused = json!({ "automations": { "enabled": false } });
        std::fs::write(&settings_path, paused.to_string()).expect("pause");
        assert!(matches!(
            run(&stopped.id).await,
            Err(AutomationExecuteError::PolicyDenied(
                af_protocol::policy::PolicyDenyReason::ScopePaused
            ))
        ));
        assert!(stored_run_statuses(&runtime, &stopped.id).is_empty());
        std::fs::write(&settings_path, "{}").expect("resume");
        let failed = run(&stopped.id)
            .await
            .unwrap_or_else(|_| panic!("the refusal must leave a run record after the pause"));
        assert_eq!(failed.status, "failed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_waiting_run_of_an_unregistered_provider_ends_with_its_session_unless_cancelled() {
        let (root, runtime, pid) = test_db_runtime("unregistered-waiting");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "waiting",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi", "provider": "claude" },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create automation");
        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let (cancelled_id, _) = enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        let (waiting_id, session_id) =
            enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        runtime
            .db
            .update_automation(
                &auto.id,
                &json!({ "action": { "type": "start_session", "prompt": "hi", "provider": "cursor" } }),
            )
            .expect("switch to a retired provider");
        cancel_automation_run_with_turn(None, &runtime.db, &cancelled_id)
            .await
            .expect("cancel");

        assert!(matches!(
            promote_waiting_automation_run(&runtime, &cancelled_id, PROMOTE_OWNER_ACTOR).await,
            Err(AutomationExecuteError::Db(DbError::Conflict {
                code: "invalid_admission_state",
                ..
            }))
        ));
        let failed = promote_waiting_automation_run(&runtime, &waiting_id, PROMOTE_OWNER_ACTOR)
            .await
            .unwrap_or_else(|_| panic!("the refusal must end the waiting run"));
        assert_eq!(failed.id, waiting_id);
        assert_eq!(failed.session_id.as_deref(), Some(session_id.as_str()));
        assert!(failed.error.expect("error").to_string().contains("cursor"));
        assert_eq!(
            stored_run_statuses(&runtime, &auto.id),
            ["cancelled", "failed"]
        );
        let session = runtime.db.get_session(&session_id).expect("session");
        assert_eq!(session.status, "stopped");

        let (raced_queued_id, raced_queued_sid) =
            enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        let (raced_active_id, raced_active_sid) =
            enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        runtime
            .db
            .append_session_turn_with_model(
                &raced_active_sid,
                "message",
                &json!({ "text": "waiting-session-user-work" }),
                None,
                &TurnEffortPatch::default(),
                TurnOrigin::Owner,
            )
            .expect("append active turn");
        let cancel_on_reserve_sql = format!(
            "CREATE TEMP TRIGGER cancel_waiting_on_reserve
             AFTER UPDATE OF admission_state ON automation_runs
             WHEN NEW.id IN ('{raced_queued_id}', '{raced_active_id}')
               AND NEW.admission_state = 'reserved'
             BEGIN
               UPDATE automation_runs
               SET status = 'cancelled',
                   admission_state = 'released',
                   finished_at = COALESCE(finished_at, NEW.started_at)
               WHERE id = NEW.id;
             END;"
        );
        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch(&cancel_on_reserve_sql)?;
                Ok(())
            })
            .expect("install cancel on reserve trigger");

        let raced_queued =
            promote_waiting_automation_run(&runtime, &raced_queued_id, PROMOTE_OWNER_ACTOR)
                .await
                .unwrap_or_else(|_| panic!("raced cancelled run must return record"));
        assert_eq!(raced_queued.status, "cancelled");
        assert_eq!(
            runtime
                .db
                .get_session(&raced_queued_sid)
                .expect("raced queued session")
                .status,
            "queued"
        );

        let raced_active =
            promote_waiting_automation_run(&runtime, &raced_active_id, PROMOTE_OWNER_ACTOR)
                .await
                .unwrap_or_else(|_| panic!("raced active run must return record"));
        assert_eq!(raced_active.status, "cancelled");
        assert_eq!(
            runtime
                .db
                .get_session(&raced_active_sid)
                .expect("raced active session")
                .status,
            "running"
        );
        assert_eq!(
            runtime
                .db
                .list_turns(&raced_active_sid)
                .expect("raced active turns")[0]
                .status,
            "running"
        );

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch("DROP TRIGGER cancel_waiting_on_reserve;")?;
                Ok(())
            })
            .expect("drop cancel on reserve trigger");

        let (busy_waiting_id, busy_waiting_sid) =
            enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        runtime
            .db
            .append_session_turn_with_model(
                &busy_waiting_sid,
                "message",
                &json!({ "text": "busy-waiting-session-user-work" }),
                None,
                &TurnEffortPatch::default(),
                TurnOrigin::Owner,
            )
            .expect("append busy waiting turn");
        let busy_failed =
            promote_waiting_automation_run(&runtime, &busy_waiting_id, PROMOTE_OWNER_ACTOR)
                .await
                .unwrap_or_else(|_| panic!("busy waiting run must record failure"));
        assert_eq!(busy_failed.status, "failed");
        assert_eq!(
            runtime
                .db
                .get_session(&busy_waiting_sid)
                .expect("busy waiting session")
                .status,
            "running"
        );
        assert_eq!(
            runtime
                .db
                .list_turns(&busy_waiting_sid)
                .expect("busy waiting turns")[0]
                .status,
            "running"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn an_automation_of_an_unregistered_provider_fails_by_name_without_a_session() {
        let (root, runtime, pid) = test_db_runtime("unregistered-provider");
        let settings = json!({ "providers": { "disabled": ["gemini"], "allowlist": [
                { "provider": "cursor", "model": "default", "account": "default" }
            ] } });
        std::fs::write(runtime.data_dir.join("settings.json"), settings.to_string())
            .expect("write settings");

        for name in ["cursor", "gemini", "never-registered"] {
            let auto = runtime
                .db
                .create_automation(&json!({
                    "name": name,
                    "enabled": true,
                    "trigger": { "type": "manual" },
                    "action": { "type": "start_session", "prompt": "hi", "provider": name },
                    "target": { "type": "project", "projectId": pid }
                }))
                .expect("create automation");

            let by_hand = execute_manual_automation_run(
                &runtime,
                &auto.id,
                Some(&pid),
                None,
                false,
                None,
                "owner",
            )
            .await;
            assert!(
                matches!(
                    by_hand,
                    Err(AutomationExecuteError::Db(DbError::InvalidInput {
                        code: "unknown_provider",
                        ..
                    }))
                ),
                "{name}"
            );

            let run =
                execute_automation_run(&runtime, &auto.id, Some(&pid), "event", None, Some(name))
                    .await
                    .unwrap_or_else(|_| panic!("{name}: the refusal must leave a run record"));
            assert_eq!((run.status.as_str(), run.session_id), ("failed", None));
            let error = run.error.expect("error").to_string();
            assert!(error.contains(name), "{error}");

            let redelivered =
                execute_automation_run(&runtime, &auto.id, Some(&pid), "event", None, Some(name))
                    .await;
            assert!(
                matches!(
                    redelivered,
                    Err(AutomationExecuteError::Db(DbError::InvalidInput {
                        code: "automation_slot_taken",
                        ..
                    }))
                ),
                "{name}"
            );
            assert_eq!(stored_run_statuses(&runtime, &auto.id), ["failed"]);
        }
        let sessions: i64 = runtime
            .db
            .with_conn(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))?)
            })
            .expect("count sessions");
        assert_eq!(sessions, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn an_automation_without_its_project_folder_starts_no_session() {
        let (root, runtime, pid) = test_db_runtime("absent-folder");
        std::fs::remove_dir_all(root.join("repo")).expect("folder goes away");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "absent",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi", "provider": "claude" },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create automation");
        let refused = |result: Result<(), AutomationExecuteError>| {
            matches!(
                result,
                Err(AutomationExecuteError::Db(DbError::Conflict {
                    code: "invalid_session_cwd",
                    ..
                }))
            )
        };

        let scheduled =
            execute_automation_run(&runtime, &auto.id, Some(&pid), "event", None, Some("slot"))
                .await;
        assert!(refused(scheduled.map(drop)));
        let queued = execute_manual_automation_run(
            &runtime,
            &auto.id,
            Some(&pid),
            Some(&json!({ "action": "wait" })),
            false,
            None,
            "owner",
        )
        .await;
        assert!(refused(queued.map(drop)));

        assert_eq!(stored_run_statuses(&runtime, &auto.id), ["failed"]);
        let sessions: i64 = runtime
            .db
            .with_conn(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))?)
            })
            .expect("count sessions");
        assert_eq!(sessions, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn automation_engine_max_concurrent_is_atomic() {
        let (root, runtime, pid) = test_db_runtime("max-conc");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Concurrent Guard",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi" },
                "guards": { "overlapPolicy": "run-anyway", "maxConcurrent": 2 },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create automation");

        let admitted = Arc::new(AtomicUsize::new(0));
        let denied = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for i in 0..32 {
            let db = Arc::clone(&runtime.db);
            let aid = auto.id.clone();
            let pid_c = pid.clone();
            let adm = Arc::clone(&admitted);
            let den = Arc::clone(&denied);
            handles.push(tokio::task::spawn_blocking(move || {
                let res = db
                    .try_admit_automation_run(&AutomationAdmissionRequest {
                        automation_id: &aid,
                        project_id: Some(&pid_c),
                        triggered_by: "manual",
                        slot_key: None,
                        work_key_override: Some(&format!("work:req-{i}")),
                        session_id: None,
                        now_ms: 1_760_000_000_000,
                        max_concurrent: 2,
                        max_per_day: None,
                        quiet_hours_active: false,
                        overlap_policy_skip: false,
                        force: true,
                        allow_when_disabled: true,
                        mode: AutomationAdmissionMode::ReserveSlot,
                        promote_run_id: None,
                        record_skip_run: false,
                    })
                    .expect("admit call");
                match res {
                    AutomationAdmissionOutcome::Admitted { .. } => {
                        adm.fetch_add(1, Ordering::SeqCst);
                    }
                    AutomationAdmissionOutcome::Denied(audit) => {
                        assert_eq!(audit.reason, AutomationGuardDenyReason::MaxConcurrent);
                        den.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }));
        }
        for h in handles {
            h.await.expect("join");
        }
        assert_eq!(admitted.load(Ordering::SeqCst), 2);
        assert_eq!(denied.load(Ordering::SeqCst), 30);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn automation_engine_daily_limit_utc_boundary() {
        let (root, runtime, pid) = test_db_runtime("daily-utc");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Daily Guard",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi" },
                "guards": { "overlapPolicy": "run-anyway", "maxConcurrent": 4, "maxPerDay": 2 },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create automation");
        let before_midnight = Utc
            .with_ymd_and_hms(2026, 6, 10, 23, 59, 0)
            .unwrap()
            .timestamp_millis();
        let after_midnight = Utc
            .with_ymd_and_hms(2026, 6, 11, 0, 0, 1)
            .unwrap()
            .timestamp_millis();

        let r1 = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "cron",
                slot_key: Some("cron:d:1"),
                work_key_override: None,
                session_id: None,
                now_ms: before_midnight,
                max_concurrent: 4,
                max_per_day: Some(2),
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: false,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: true,
            })
            .expect("r1");
        let r1_id = match r1 {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };
        let (s1, _) = runtime
            .db
            .create_session(
                &json!({ "title": "s1", "provider": "claude", "projectId": pid, "startedBy": { "kind": "automation" } }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("s1");
        bind_admitted_run_session(&runtime.db, &r1_id, Some(&s1.id), "failed", true, None)
            .expect("fail r1");

        let r2 = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "cron",
                slot_key: Some("cron:d:2"),
                work_key_override: None,
                session_id: None,
                now_ms: before_midnight + 10_000,
                max_concurrent: 4,
                max_per_day: Some(2),
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: false,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: true,
            })
            .expect("r2");
        assert!(matches!(r2, AutomationAdmissionOutcome::Admitted { .. }));

        let r3 = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "cron",
                slot_key: Some("cron:d:3"),
                work_key_override: None,
                session_id: None,
                now_ms: before_midnight + 20_000,
                max_concurrent: 4,
                max_per_day: Some(2),
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: true,
                allow_when_disabled: false,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: true,
            })
            .expect("r3");
        match r3 {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::MaxPerDay);
                let skipped = runtime
                    .db
                    .get_automation_run(audit.skipped_run_id.as_deref().expect("skipped id"))
                    .expect("get skipped");
                assert_eq!(skipped.skip_reason.as_deref(), Some("daily_cap"));
            }
            other => panic!("expected denied max_per_day, got {other:?}"),
        }

        let next_day = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "cron",
                slot_key: Some("cron:d:4"),
                work_key_override: None,
                session_id: None,
                now_ms: after_midnight,
                max_concurrent: 4,
                max_per_day: Some(2),
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: false,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: true,
            })
            .expect("next_day");
        assert!(matches!(
            next_day,
            AutomationAdmissionOutcome::Admitted { .. }
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn automation_engine_quiet_hours_overnight_and_dst() {
        let qh = json!({ "start": "22:00", "end": "07:00", "timezone": "America/New_York" });
        let at_utc = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis();

        assert!(
            !crate::schedule::is_in_quiet_hours_tz(at_utc("2026-01-15T21:59:00-05:00"), &qh, None)
                .unwrap()
        );
        assert!(
            crate::schedule::is_in_quiet_hours_tz(at_utc("2026-01-15T22:00:00-05:00"), &qh, None)
                .unwrap()
        );
        assert!(
            crate::schedule::is_in_quiet_hours_tz(at_utc("2026-01-15T06:59:00-05:00"), &qh, None)
                .unwrap()
        );
        assert!(
            !crate::schedule::is_in_quiet_hours_tz(at_utc("2026-01-15T07:00:00-05:00"), &qh, None)
                .unwrap()
        );

        assert!(
            crate::schedule::is_in_quiet_hours_tz(at_utc("2026-07-15T02:00:00Z"), &qh, None)
                .unwrap()
        );
        assert!(
            !crate::schedule::is_in_quiet_hours_tz(at_utc("2026-01-15T02:00:00Z"), &qh, None)
                .unwrap()
        );

        let dst_spring = at_utc("2026-03-08T10:59:00Z");
        let dst_after = at_utc("2026-03-08T11:00:00Z");
        assert!(crate::schedule::is_in_quiet_hours_tz(dst_spring, &qh, None).unwrap());
        assert!(!crate::schedule::is_in_quiet_hours_tz(dst_after, &qh, None).unwrap());
        assert!(
            crate::schedule::next_quiet_hours_exit_rfc3339(dst_spring, &qh, None)
                .is_some_and(|s| s.starts_with("2026-03-08T07:00:00-04:00"))
        );

        let dst_fall = at_utc("2026-11-01T11:59:00Z");
        let dst_fall_after = at_utc("2026-11-01T12:00:00Z");
        assert!(crate::schedule::is_in_quiet_hours_tz(dst_fall, &qh, None).unwrap());
        assert!(!crate::schedule::is_in_quiet_hours_tz(dst_fall_after, &qh, None).unwrap());
        assert!(
            crate::schedule::next_quiet_hours_exit_rfc3339(dst_fall, &qh, None)
                .is_some_and(|s| s.starts_with("2026-11-01T07:00:00-05:00"))
        );

        let same_bounds = json!({ "start": "09:00", "end": "09:00", "timezone": "UTC" });
        assert!(validate_guards_spec(&json!({ "quietHours": same_bounds })).is_ok());
        assert!(
            !crate::schedule::is_in_quiet_hours_tz(
                at_utc("2026-03-08T09:00:00Z"),
                &same_bounds,
                None
            )
            .unwrap()
        );

        let bad_tz = json!({ "start": "22:00", "end": "07:00", "timezone": "Mars/Olympus" });
        assert!(validate_guards_spec(&json!({ "quietHours": bad_tz })).is_err());
        assert!(
            extract_import_items(&json!({
                "automations": [{
                    "name": "Bad Import",
                    "guards": { "quietHours": bad_tz }
                }]
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn automation_engine_catch_up_coalesces_after_restart() {
        let (root, runtime, pid) = test_db_runtime("catch-up");
        std::fs::write(
            runtime.data_dir.join("settings.json"),
            serde_json::to_string(
                &json!({ "providers": { "disabled": ["claude", "codex", "gemini", "opencode"] } }),
            )
            .unwrap(),
        )
        .expect("write settings");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "CatchUp Hourly",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": {
                    "overlapPolicy": "skip-if-running",
                    "maxConcurrent": 1,
                    "catchUpMissed": true,
                    "quietHours": { "start": "02:00", "end": "05:00", "timezone": "UTC" }
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let no_catchup = runtime
            .db
            .create_automation(&json!({
                "name": "NoCatchUp Hourly",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": {
                    "overlapPolicy": "skip-if-running",
                    "maxConcurrent": 1,
                    "catchUpMissed": false
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create no_catchup");

        let t0 = Utc
            .with_ymd_and_hms(2026, 6, 10, 0, 15, 0)
            .unwrap()
            .timestamp_millis();
        let t_quiet = Utc
            .with_ymd_and_hms(2026, 6, 10, 4, 30, 0)
            .unwrap()
            .timestamp_millis();
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));

        let sched_ver = schedule_version_for_automation(&auto, Some("UTC"));
        runtime
            .db
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: &auto.id,
                project_scope_key: &pid,
                schedule_version: &sched_ver,
                now_ms: t0,
                missed_slots_ms: &[],
                catch_up_missed: true,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("seed cursor");
        let no_sched_ver = schedule_version_for_automation(&no_catchup, Some("UTC"));
        runtime
            .db
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: &no_catchup.id,
                project_scope_key: &pid,
                schedule_version: &no_sched_ver,
                now_ms: t0,
                missed_slots_ms: &[],
                catch_up_missed: false,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("seed no_catchup");

        let mut restarted = AutomationSchedulerState::new(t_quiet - 1_000);
        let deferred_runs =
            run_automation_scheduler_tick(&runtime, &gate, &mut restarted, t_quiet).await;
        assert!(deferred_runs.is_empty());

        let snap = read_cursor_snapshot(&runtime.db, &auto.id, &pid).expect("cursor exists");
        let expected_latest = Utc
            .with_ymd_and_hms(2026, 6, 10, 4, 0, 0)
            .unwrap()
            .timestamp_millis();
        assert_eq!(snap.3, Some(expected_latest));

        let no_snap =
            read_cursor_snapshot(&runtime.db, &no_catchup.id, &pid).expect("no_catchup cursor");
        assert_eq!(no_snap.3, None);

        let t_after_quiet = Utc
            .with_ymd_and_hms(2026, 6, 10, 5, 1, 0)
            .unwrap()
            .timestamp_millis();
        let next_runs =
            run_automation_scheduler_tick(&runtime, &gate, &mut restarted, t_after_quiet).await;
        assert_eq!(
            next_runs
                .iter()
                .filter(|r| r.automation_id == auto.id)
                .count(),
            0
        );
        let events = runtime.db.list_events_after(0, 50).expect("events");
        assert!(events.iter().any(|e| {
            e.event_type == "automation.guard.decision"
                && e.payload.get("reason").and_then(Value::as_str) == Some("quiet_hours")
                && e.payload
                    .get("nextEligibleAt")
                    .and_then(Value::as_str)
                    .is_some()
        }));
        assert!(events.iter().any(|e| {
            e.event_type == "automation.guard.decision"
                && e.payload.get("reason").and_then(Value::as_str) == Some("missed_policy_skip")
        }));
        let mut dedup_state = AutomationSchedulerState::new(t0);
        emit_guard_audit_event_for_slot(
            &mut dedup_state,
            &runtime.db,
            &pid,
            "slot-1",
            GuardAuditEvent {
                automation_id: &auto.id,
                decision: "deferred",
                reason: "quiet_hours",
                timezone: Some("UTC"),
                limit: None,
                observed: None,
                next_eligible_at: Some("2026-06-10T05:00:00Z"),
            },
        );
        let c1 = runtime.db.list_events_after(0, 200).unwrap().len();
        emit_guard_audit_event_for_slot(
            &mut dedup_state,
            &runtime.db,
            &pid,
            "slot-1",
            GuardAuditEvent {
                automation_id: &auto.id,
                decision: "deferred",
                reason: "quiet_hours",
                timezone: Some("UTC"),
                limit: None,
                observed: None,
                next_eligible_at: Some("2026-06-10T05:00:00Z"),
            },
        );
        let c2 = runtime.db.list_events_after(0, 200).unwrap().len();
        assert_eq!(c1, c2);
        emit_guard_audit_event_for_slot(
            &mut dedup_state,
            &runtime.db,
            &pid,
            "slot-2",
            GuardAuditEvent {
                automation_id: &auto.id,
                decision: "deferred",
                reason: "quiet_hours",
                timezone: Some("UTC"),
                limit: None,
                observed: None,
                next_eligible_at: Some("2026-06-11T05:00:00Z"),
            },
        );
        let c3 = runtime.db.list_events_after(0, 200).unwrap().len();
        assert_eq!(c3, c2 + 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn automation_engine_tick_wait_promotion_dedups_blocked_audit_and_promotes_when_clear() {
        let (root, runtime, pid) = test_db_runtime("wait-tick-dedup");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Wait Promote Guarded",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi" },
                "guards": {
                    "overlapPolicy": "run-anyway",
                    "maxConcurrent": 1,
                    "maxPerDay": 2,
                    "quietHours": { "start": "02:00", "end": "05:00", "timezone": "UTC" }
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let t_quiet = Utc
            .with_ymd_and_hms(2026, 6, 10, 3, 0, 0)
            .unwrap()
            .timestamp_millis();
        let t_clear = Utc
            .with_ymd_and_hms(2026, 6, 10, 5, 1, 0)
            .unwrap()
            .timestamp_millis();
        let wait_res = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "cron",
                slot_key: None,
                work_key_override: Some("work:wait-tick"),
                session_id: None,
                now_ms: t_quiet,
                max_concurrent: 1,
                max_per_day: Some(2),
                quiet_hours_active: true,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::EnqueueWait,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("enqueue wait");
        let wait_id = match wait_res {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected waiting row, got {other:?}"),
        };
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
        let mut sched = AutomationSchedulerState::new(t_quiet - 1_000);
        for step in 0..5 {
            let _ =
                run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_quiet + step * 15_000)
                    .await;
        }
        let events = runtime.db.list_events_after(0, 500).expect("events");
        let denied_count = events
            .iter()
            .filter(|e| e.event_type == "automation.guard.denied")
            .count();
        let decision_count = events
            .iter()
            .filter(|e| {
                e.event_type == "automation.guard.decision"
                    && e.payload.get("reason").and_then(Value::as_str) == Some("quiet_hours")
            })
            .count();
        assert_eq!(denied_count, 0);
        assert_eq!(decision_count, 1);
        assert!(matches!(
            check_waiting_run_promotable(&runtime.db, &auto, Some(&pid), &wait_id, "cron", t_clear),
            WaitPromotionCheck::Promotable
        ));

        let promoted = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: None,
                session_id: None,
                now_ms: t_clear,
                max_concurrent: 1,
                max_per_day: Some(2),
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: Some(&wait_id),
                record_skip_run: false,
            })
            .expect("promote");
        let admitted_id = match promoted {
            AutomationAdmissionOutcome::Admitted {
                run_id, promoted, ..
            } => {
                assert!(promoted);
                run_id
            }
            other => panic!("expected promoted row, got {other:?}"),
        };
        bind_admitted_run_session(
            &runtime.db,
            &admitted_id,
            None,
            "failed",
            true,
            Some(&json!({ "message": "prep failure" })),
        )
        .expect("release on prep failure");
        let state: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [admitted_id.as_str()],
                    |row| row.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission_state");
        assert_eq!(state, af_desk_db::AUTOMATION_ADMISSION_RELEASED);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn automation_engine_force_wait_cannot_bypass_guards() {
        let (root, runtime, pid) = test_db_runtime("force-wait");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Guarded Auto",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi" },
                "guards": {
                    "overlapPolicy": "run-anyway",
                    "maxConcurrent": 2,
                    "maxPerDay": 1,
                    "quietHours": { "start": "22:00", "end": "07:00", "timezone": "UTC" }
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let daytime = Utc
            .with_ymd_and_hms(2026, 6, 10, 12, 0, 0)
            .unwrap()
            .timestamp_millis();

        let active = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("work:active"),
                session_id: None,
                now_ms: daytime,
                max_concurrent: 1,
                max_per_day: Some(1),
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("admit active");
        let active_id = match active {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };

        let forced = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("work:forced"),
                session_id: None,
                now_ms: daytime,
                max_concurrent: 1,
                max_per_day: Some(1),
                quiet_hours_active: false,
                overlap_policy_skip: true,
                force: true,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("forced");
        match forced {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::MaxConcurrent);
            }
            other => panic!("force bypassed maxConcurrent: {other:?}"),
        }

        let wait_row = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("work:wait"),
                session_id: None,
                now_ms: daytime,
                max_concurrent: 1,
                max_per_day: Some(1),
                quiet_hours_active: false,
                overlap_policy_skip: true,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::EnqueueWait,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("wait");
        let wait_id = match wait_row {
            AutomationAdmissionOutcome::Admitted {
                run_id,
                admission_state,
                ..
            } => {
                assert_eq!(admission_state, af_desk_db::AUTOMATION_ADMISSION_WAITING);
                run_id
            }
            other => panic!("expected waiting row, got {other:?}"),
        };

        let active2 = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("work:active-2"),
                session_id: None,
                now_ms: daytime,
                max_concurrent: 2,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("admit active2");
        let active2_id = match active2 {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };

        let promoted_while_full = promote_waiting_automation_run(&runtime, &wait_id, "owner").await;
        assert!(matches!(
            promoted_while_full,
            Err(AutomationExecuteError::Db(DbError::Conflict {
                code: "max_concurrent",
                ..
            }))
        ));
        bind_admitted_run_session(&runtime.db, &active2_id, None, "completed", true, None)
            .expect("complete active2");

        let (sess, _) = runtime
            .db
            .create_session(
                &json!({ "title": "done", "provider": "claude", "projectId": pid, "startedBy": { "kind": "user" } }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("sess");
        bind_admitted_run_session(
            &runtime.db,
            &active_id,
            Some(&sess.id),
            "completed",
            true,
            None,
        )
        .expect("complete active");

        let promoted_after_cap = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: None,
                session_id: None,
                now_ms: daytime + 1_000,
                max_concurrent: 1,
                max_per_day: Some(1),
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: true,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: Some(&wait_id),
                record_skip_run: false,
            })
            .expect("promote after cap");
        match promoted_after_cap {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::MaxPerDay);
            }
            other => panic!("wait promotion bypassed maxPerDay: {other:?}"),
        }

        assert!(crate::http_primitives::is_owner_approval_actor(
            PROMOTE_OWNER_ACTOR
        ));
        let quiet_forced = runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("work:quiet-forced"),
                session_id: None,
                now_ms: daytime,
                max_concurrent: 4,
                max_per_day: Some(4),
                quiet_hours_active: true,
                overlap_policy_skip: false,
                force: true,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("quiet forced");
        assert!(matches!(
            quiet_forced,
            AutomationAdmissionOutcome::Denied(audit) if audit.reason == AutomationGuardDenyReason::QuietHours
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn max_concurrent_all_projects_counts_per_project_and_preserves_run_anyway() {
        let web_run_anyway_one = parse_and_validate_guards(&json!({
            "overlapPolicy": "run-anyway",
            "maxConcurrent": 1,
            "maxPerDay": null,
            "quietHours": null,
            "catchUpMissed": false
        }))
        .unwrap();
        assert_eq!(web_run_anyway_one.effective_max_concurrent(false), i64::MAX);
        assert_eq!(web_run_anyway_one.effective_max_concurrent(true), i64::MAX);
        let web_skip_one = parse_and_validate_guards(&json!({
            "overlapPolicy": "skip-if-running",
            "maxConcurrent": 1,
            "maxPerDay": null,
            "quietHours": null,
            "catchUpMissed": false
        }))
        .unwrap();
        assert_eq!(web_skip_one.effective_max_concurrent(false), 1);
        assert_eq!(web_skip_one.effective_max_concurrent(true), i64::MAX);
        let web_queue_one = parse_and_validate_guards(&json!({
            "overlapPolicy": "queue",
            "maxConcurrent": 1,
            "maxPerDay": null,
            "quietHours": null,
            "catchUpMissed": false
        }))
        .unwrap();
        assert!(web_queue_one.overlap_policy_skip);
        assert_eq!(web_queue_one.effective_max_concurrent(false), 1);
        assert_eq!(web_queue_one.effective_max_concurrent(true), i64::MAX);
        let explicit_two = parse_and_validate_guards(&json!({
            "overlapPolicy": "run-anyway",
            "maxConcurrent": 2,
            "maxPerDay": null,
            "quietHours": null,
            "catchUpMissed": false
        }))
        .unwrap();
        assert_eq!(explicit_two.effective_max_concurrent(false), 2);
        assert_eq!(explicit_two.effective_max_concurrent(true), 2);

        let (root, runtime, p1) = test_db_runtime("all-proj-conc");
        let repo2 = root.join("repo2");
        std::fs::create_dir_all(repo2.join(".git")).expect("mkdir git2");
        let (proj2, _) = runtime
            .db
            .create_project(&json!({ "name": "GuardProj2", "path": repo2.display().to_string() }))
            .expect("create project 2");
        let p2 = proj2.id;
        std::fs::write(
            runtime.data_dir.join("settings.json"),
            serde_json::to_string(
                &json!({ "providers": { "disabled": ["claude", "codex", "gemini", "opencode"] } }),
            )
            .unwrap(),
        )
        .expect("write settings");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "All Projects Cron",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": {
                    "overlapPolicy": "run-anyway",
                    "maxConcurrent": 2,
                    "catchUpMissed": true
                },
                "target": { "type": "all_projects" }
            }))
            .expect("create auto");
        let t0 = Utc
            .with_ymd_and_hms(2026, 6, 10, 11, 59, 0)
            .unwrap()
            .timestamp_millis();
        let t_due = Utc
            .with_ymd_and_hms(2026, 6, 10, 12, 0, 30)
            .unwrap()
            .timestamp_millis();
        for slot in ["cron:seed:p1:1", "cron:seed:p1:2"] {
            assert!(matches!(
                runtime
                    .db
                    .try_admit_automation_run(&AutomationAdmissionRequest {
                        automation_id: &auto.id,
                        project_id: Some(&p1),
                        triggered_by: "cron",
                        slot_key: Some(slot),
                        work_key_override: None,
                        session_id: None,
                        now_ms: t0,
                        max_concurrent: 2,
                        max_per_day: None,
                        quiet_hours_active: false,
                        overlap_policy_skip: false,
                        force: false,
                        allow_when_disabled: false,
                        mode: AutomationAdmissionMode::ReserveSlot,
                        promote_run_id: None,
                        record_skip_run: false,
                    })
                    .expect("admit p1"),
                AutomationAdmissionOutcome::Admitted { .. }
            ));
        }
        assert!(matches!(
            check_waiting_run_promotable(&runtime.db, &auto, Some(&p1), "w-p1", "manual", t_due),
            WaitPromotionCheck::Blocked {
                reason: "max_concurrent",
                ..
            }
        ));
        assert!(matches!(
            check_waiting_run_promotable(&runtime.db, &auto, Some(&p2), "w-p2", "manual", t_due),
            WaitPromotionCheck::Promotable
        ));
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
        let mut sched = AutomationSchedulerState::new(t0);
        let _ = run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_due).await;
        let events = runtime.db.list_events_after(0, 200).expect("events");
        let max_conc_decisions = events
            .iter()
            .filter(|e| {
                e.event_type == "automation.guard.decision"
                    && e.payload.get("reason").and_then(Value::as_str) == Some("max_concurrent")
            })
            .count();
        assert_eq!(max_conc_decisions, 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn wait_promotion_respects_overlap_policy_and_excludes_self() {
        let (root, runtime, pid) = test_db_runtime("wait-overlap");
        let auto_a = runtime
            .db
            .create_automation(&json!({
                "name": "Auto A",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "a" },
                "guards": { "overlapPolicy": "skip-if-running", "maxConcurrent": 2 },
                "workKey": "wk:shared-wait",
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create A");
        let auto_b = runtime
            .db
            .create_automation(&json!({
                "name": "Auto B",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "b" },
                "guards": { "overlapPolicy": "skip-if-running", "maxConcurrent": 2 },
                "workKey": "wk:shared-wait",
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create B");
        let now_ms = Utc
            .with_ymd_and_hms(2026, 6, 10, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let b_run_id = match runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto_b.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("wk:shared-wait"),
                session_id: None,
                now_ms,
                max_concurrent: 2,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: true,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("admit B")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected B admitted, got {other:?}"),
        };
        let (wait_sess, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "wait-a",
                    "provider": "claude",
                    "projectId": pid,
                    "startedBy": { "kind": "user" },
                    "startMeta": { "autonomyExplicit": true, "elevationGrant": "owner" },
                    "status": "queued"
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("wait session");
        let wait_id = match runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto_a.id,
                project_id: Some(&pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("wk:shared-wait"),
                session_id: Some(&wait_sess.id),
                now_ms: now_ms + 1_000,
                max_concurrent: 2,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: true,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::EnqueueWait,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("wait A")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected waiting row, got {other:?}"),
        };
        assert!(matches!(
            check_waiting_run_promotable(
                &runtime.db,
                &auto_a,
                Some(&pid),
                &wait_id,
                "manual",
                now_ms + 2_000
            ),
            WaitPromotionCheck::Blocked {
                reason: "overlap",
                ..
            }
        ));
        let promoted =
            promote_waiting_automation_run(&runtime, &wait_id, PROMOTE_OWNER_ACTOR).await;
        assert!(matches!(promoted, Err(AutomationExecuteError::Conflict(_))));
        let state_after: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [wait_id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read wait state");
        assert_eq!(state_after, af_desk_db::AUTOMATION_ADMISSION_WAITING);

        let auto_a_run_anyway = runtime
            .db
            .update_automation(
                &auto_a.id,
                &json!({ "guards": { "overlapPolicy": "run-anyway", "maxConcurrent": 2 } }),
            )
            .expect("update A run-anyway");
        assert!(matches!(
            check_waiting_run_promotable(
                &runtime.db,
                &auto_a_run_anyway,
                Some(&pid),
                &wait_id,
                "manual",
                now_ms + 2_500
            ),
            WaitPromotionCheck::Promotable
        ));

        let auto_a_skip = runtime
            .db
            .update_automation(
                &auto_a.id,
                &json!({ "guards": { "overlapPolicy": "skip-if-running", "maxConcurrent": 2 } }),
            )
            .expect("restore A skip");
        bind_admitted_run_session(&runtime.db, &b_run_id, None, "completed", true, None)
            .expect("complete B");
        assert!(matches!(
            check_waiting_run_promotable(
                &runtime.db,
                &auto_a_skip,
                Some(&pid),
                &wait_id,
                "manual",
                now_ms + 3_000
            ),
            WaitPromotionCheck::Promotable
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn quiet_hours_skip_manual_and_default_to_project_timezone() {
        let (root, runtime, pid) = test_db_runtime("quiet-manual-tz");
        runtime
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE projects SET timezone = 'Asia/Seoul' WHERE id = ?1",
                    [pid.as_str()],
                )?;
                Ok(())
            })
            .expect("set project tz");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "TZ Quiet Auto",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "hi" },
                "guards": {
                    "overlapPolicy": "skip-if-running",
                    "maxConcurrent": 1,
                    "quietHours": { "start": "22:00", "end": "07:00" }
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let seoul_midnight = Utc
            .with_ymd_and_hms(2026, 6, 10, 15, 0, 0)
            .unwrap()
            .timestamp_millis();
        let seoul_morning = Utc
            .with_ymd_and_hms(2026, 6, 10, 23, 0, 0)
            .unwrap()
            .timestamp_millis();

        assert!(matches!(
            check_waiting_run_promotable(
                &runtime.db,
                &auto,
                Some(&pid),
                "w-manual",
                "manual",
                seoul_midnight
            ),
            WaitPromotionCheck::Promotable
        ));
        assert!(matches!(
            check_waiting_run_promotable(
                &runtime.db,
                &auto,
                Some(&pid),
                "w-cron",
                "cron",
                seoul_midnight
            ),
            WaitPromotionCheck::Blocked {
                reason: "quiet_hours",
                timezone: Some(ref tz),
                ..
            } if tz == "Asia/Seoul"
        ));
        assert!(matches!(
            check_waiting_run_promotable(
                &runtime.db,
                &auto,
                Some(&pid),
                "w-event",
                "event",
                seoul_midnight
            ),
            WaitPromotionCheck::Blocked {
                reason: "quiet_hours",
                ..
            }
        ));
        assert!(matches!(
            check_waiting_run_promotable(
                &runtime.db,
                &auto,
                Some(&pid),
                "w-cron-morning",
                "cron",
                seoul_morning
            ),
            WaitPromotionCheck::Promotable
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn catch_up_advances_cursor_while_disabled_and_does_not_fire_on_reenable() {
        let (root, runtime, pid) = test_db_runtime("catchup-disabled");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Disabled CatchUp",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": { "overlapPolicy": "skip-if-running", "maxConcurrent": 1, "catchUpMissed": true },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
        let t_seed = Utc
            .with_ymd_and_hms(2026, 6, 10, 10, 5, 0)
            .unwrap()
            .timestamp_millis();
        let t_mid = Utc
            .with_ymd_and_hms(2026, 6, 10, 12, 30, 0)
            .unwrap()
            .timestamp_millis();
        let t_before_enable = Utc
            .with_ymd_and_hms(2026, 6, 11, 14, 15, 0)
            .unwrap()
            .timestamp_millis();
        let t_after_enable = Utc
            .with_ymd_and_hms(2026, 6, 11, 14, 20, 0)
            .unwrap()
            .timestamp_millis();
        let mut sched = AutomationSchedulerState::new(t_seed - 1_000);
        let _ = run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_seed).await;

        runtime
            .db
            .update_automation(&auto.id, &json!({ "enabled": false }))
            .expect("disable auto");
        assert!(
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_mid)
                .await
                .is_empty()
        );
        assert!(
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_before_enable)
                .await
                .is_empty()
        );
        let snap = read_cursor_snapshot(&runtime.db, &auto.id, &pid).expect("cursor exists");
        assert_eq!(snap.1, t_before_enable);
        assert_eq!(snap.3, None);

        runtime
            .db
            .update_automation(&auto.id, &json!({ "enabled": true }))
            .expect("reenable auto");
        let after =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_after_enable).await;
        assert!(after.iter().all(|r| r.automation_id != auto.id));
        let snap_after = read_cursor_snapshot(&runtime.db, &auto.id, &pid).expect("cursor after");
        assert_eq!(snap_after.3, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn quiet_hours_records_skipped_cron_slot_when_catch_up_disabled() {
        let (root, runtime, pid) = test_db_runtime("quiet-record-skip");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Quiet Skip History",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": {
                    "overlapPolicy": "skip-if-running",
                    "maxConcurrent": 1,
                    "catchUpMissed": false,
                    "quietHours": { "start": "02:00", "end": "05:00", "timezone": "UTC" }
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
        let t_before = Utc
            .with_ymd_and_hms(2026, 6, 10, 2, 59, 0)
            .unwrap()
            .timestamp_millis();
        let t_quiet_slot = Utc
            .with_ymd_and_hms(2026, 6, 10, 3, 0, 30)
            .unwrap()
            .timestamp_millis();
        let mut sched = AutomationSchedulerState::new(t_before);
        let dispatched =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_quiet_slot).await;
        let auto_runs: Vec<_> = dispatched
            .iter()
            .filter(|r| r.automation_id == auto.id)
            .collect();
        assert_eq!(auto_runs.len(), 1);
        assert_eq!(auto_runs[0].status, "skipped");
        assert_eq!(auto_runs[0].skip_reason.as_deref(), Some("quiet_hours"));
        assert_eq!(auto_runs[0].triggered_by, "cron");

        let replay =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_quiet_slot + 15_000).await;
        assert!(replay.iter().all(|r| r.automation_id != auto.id));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_promotion_preserves_queuing_actor_grant_without_widening() {
        let (root, runtime, pid) = test_db_runtime("wait-grant");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Grant Auto",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi" },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let (mobile_sess, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "m-wait",
                    "provider": "claude",
                    "projectId": pid,
                    "startedBy": { "kind": "user" },
                    "startMeta": { "autonomyExplicit": true, "elevationGrant": "mobile_standard" },
                    "status": "queued"
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("mobile session");
        let mobile_run = runtime
            .db
            .create_automation_run_with_details(run_spec(
                &auto.id,
                Some(&pid),
                "manual",
                "queued",
                Some(&mobile_sess.id),
                None,
                None,
            ))
            .expect("mobile run");
        assert_eq!(
            resolve_waiting_run_grant(&runtime.db, &mobile_run, PROMOTE_OWNER_ACTOR),
            af_protocol::policy::ElevationGrant::MobileStandard
        );

        let (owner_sess, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "o-wait",
                    "provider": "claude",
                    "projectId": pid,
                    "startedBy": { "kind": "user" },
                    "startMeta": { "autonomyExplicit": true, "elevationGrant": "owner" },
                    "status": "queued"
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("owner session");
        let owner_run = runtime
            .db
            .create_automation_run_with_details(run_spec(
                &auto.id,
                Some(&pid),
                "manual",
                "queued",
                Some(&owner_sess.id),
                None,
                None,
            ))
            .expect("owner run");
        assert_eq!(
            resolve_waiting_run_grant(&runtime.db, &owner_run, "mobile:standard"),
            af_protocol::policy::ElevationGrant::MobileStandard
        );

        let (bare_sess, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "bare-wait",
                    "provider": "claude",
                    "projectId": pid,
                    "startedBy": { "kind": "user" },
                    "status": "queued"
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("bare session");
        let bare_run = runtime
            .db
            .create_automation_run_with_details(run_spec(
                &auto.id,
                Some(&pid),
                "manual",
                "queued",
                Some(&bare_sess.id),
                None,
                None,
            ))
            .expect("bare run");
        assert_eq!(
            resolve_waiting_run_grant(&runtime.db, &bare_run, PROMOTE_OWNER_ACTOR),
            af_protocol::policy::ElevationGrant::Absent
        );

        let no_sess_run = runtime
            .db
            .create_automation_run_with_details(run_spec(
                &auto.id,
                Some(&pid),
                "manual",
                "queued",
                None,
                None,
                None,
            ))
            .expect("no session run");
        assert_eq!(
            resolve_waiting_run_grant(&runtime.db, &no_sess_run, PROMOTE_OWNER_ACTOR),
            af_protocol::policy::ElevationGrant::Absent
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn june_10_ms(hour: u32, minute: u32, second: u32) -> i64 {
        Utc.with_ymd_and_hms(2026, 6, 10, hour, minute, second)
            .unwrap()
            .timestamp_millis()
    }

    async fn assert_stop_keeps_due_slot_and_skip_next(
        label: &str,
        set_stopped: fn(&AutomationRuntime, bool),
    ) {
        let (root, runtime, pid) = test_db_runtime(label);
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
        let create = |name: &str, catch_up_missed: bool| {
            runtime
                .db
                .create_automation(&json!({
                    "name": name,
                    "enabled": true,
                    "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                    "action": { "type": "start_session", "prompt": "run" },
                    "guards": {
                        "overlapPolicy": "skip-if-running",
                        "maxConcurrent": 1,
                        "catchUpMissed": catch_up_missed,
                        "quietHours": { "start": "02:00", "end": "06:00", "timezone": "UTC" }
                    },
                    "target": { "type": "project", "projectId": pid }
                }))
                .expect("create automation")
        };
        let auto_skip = create("Quiet Skip Stop", false);
        let auto_catch = create("Quiet CatchUp Stop", true);
        runtime
            .db
            .set_automation_schedule_flag(&auto_skip.id, &pid, None, Some(true), false)
            .expect("set skip_next");
        let has_skip = || {
            let snap = runtime.db.load_automation_schedule_snapshot().unwrap();
            resolve_project_schedule_state(&auto_skip, Some(&pid), &snap).has_skip
        };
        let catch_up_pending =
            || read_cursor_snapshot(&runtime.db, &auto_catch.id, &pid).and_then(|c| c.3);
        let count_runs = |filter: &str| -> i64 {
            runtime
                .db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        &format!("SELECT COUNT(*) FROM automation_runs WHERE {filter}"),
                        [],
                        |row| row.get(0),
                    )?)
                })
                .expect("count runs")
        };

        set_stopped(&runtime, true);
        let mut sched = AutomationSchedulerState::new(june_10_ms(2, 59, 0));
        let stopped_runs =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, june_10_ms(3, 0, 30)).await;
        assert!(stopped_runs.is_empty(), "{label}");
        assert_eq!(count_runs("1 = 1"), 0, "{label}");
        assert_eq!(catch_up_pending(), None, "{label}");
        assert!(has_skip(), "{label}");

        set_stopped(&runtime, false);
        let mut sched = AutomationSchedulerState::new(june_10_ms(3, 59, 0));
        let active_runs =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, june_10_ms(4, 0, 30)).await;
        let skip_row = active_runs
            .iter()
            .find(|r| r.automation_id == auto_skip.id)
            .expect("skip_next consumed after release");
        assert_eq!(skip_row.status, "skipped", "{label}");
        assert_eq!(
            skip_row.skip_reason.as_deref(),
            Some("skip_next"),
            "{label}"
        );
        assert!(!has_skip(), "{label}");
        assert!(catch_up_pending().is_some(), "{label}");

        let mut sched = AutomationSchedulerState::new(june_10_ms(4, 59, 0));
        let later_runs =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, june_10_ms(5, 0, 30)).await;
        let later_row = later_runs
            .iter()
            .find(|r| r.automation_id == auto_skip.id)
            .expect("next slot recorded");
        assert_eq!(
            later_row.skip_reason.as_deref(),
            Some("quiet_hours"),
            "{label}"
        );
        assert_eq!(count_runs("skip_reason = 'skip_next'"), 1, "{label}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn estop_keeps_due_slot_and_skip_next_until_released() {
        assert_stop_keeps_due_slot_and_skip_next("stop-estop", |runtime, stopped| {
            runtime.db.set_estop(stopped).expect("set estop");
        })
        .await;
    }

    #[tokio::test]
    async fn boot_hold_keeps_due_slot_and_skip_next_until_released() {
        assert_stop_keeps_due_slot_and_skip_next("stop-boot-hold", |runtime, stopped| {
            let mode = if stopped {
                af_protocol::host_mode::HostMode::BootHold
            } else {
                af_protocol::host_mode::HostMode::Normal
            };
            runtime.state.env.set_host_mode(Some(
                crate::routes_wave0::HostRuntimeState::new(mode).mode_handle(),
            ));
        })
        .await;
    }

    #[tokio::test]
    async fn global_pause_keeps_due_slot_and_skip_next_until_released() {
        assert_stop_keeps_due_slot_and_skip_next("stop-global-pause", |runtime, stopped| {
            std::fs::write(
                runtime.data_dir.join("settings.json"),
                json!({ "automations": { "enabled": !stopped } }).to_string(),
            )
            .expect("write automations setting");
        })
        .await;
    }

    #[tokio::test]
    async fn mid_tick_global_pause_keeps_due_slot_and_skip_next_until_released() {
        let (root, runtime, pid) = test_db_runtime("stop-mid-tick");
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
        let auto_skip = runtime
            .db
            .create_automation(&json!({
                "name": "Mid-Tick Skip Stop",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": {
                    "overlapPolicy": "skip-if-running",
                    "maxConcurrent": 1,
                    "catchUpMissed": false,
                    "quietHours": { "start": "02:00", "end": "06:00", "timezone": "UTC" }
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create automation");
        runtime
            .db
            .set_automation_schedule_flag(&auto_skip.id, &pid, None, Some(true), false)
            .expect("set skip_next");
        let settings_path = runtime.data_dir.join("settings.json");
        std::fs::write(
            &settings_path,
            json!({ "automations": { "enabled": true } }).to_string(),
        )
        .expect("write enabled setting");
        let tripped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tripped_hook = Arc::clone(&tripped);
        let settings_hook = settings_path.clone();
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    let touches_cursor = matches!(
                        ctx.action,
                        AuthAction::Read {
                            table_name: "automation_schedule_cursors",
                            ..
                        } | AuthAction::Insert {
                            table_name: "automation_schedule_cursors"
                        } | AuthAction::Update {
                            table_name: "automation_schedule_cursors",
                            ..
                        }
                    );
                    if touches_cursor
                        && !tripped_hook.swap(true, std::sync::atomic::Ordering::SeqCst)
                    {
                        let _ = std::fs::write(
                            &settings_hook,
                            json!({ "automations": { "enabled": false } }).to_string(),
                        );
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install authorizer");

        let has_skip = || {
            let snap = runtime.db.load_automation_schedule_snapshot().unwrap();
            resolve_project_schedule_state(&auto_skip, Some(&pid), &snap).has_skip
        };
        let count_runs = |filter: &str| -> i64 {
            runtime
                .db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        &format!("SELECT COUNT(*) FROM automation_runs WHERE {filter}"),
                        [],
                        |row| row.get(0),
                    )?)
                })
                .expect("count runs")
        };

        let mut sched = AutomationSchedulerState::new(june_10_ms(2, 59, 0));
        let stopped_runs =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, june_10_ms(3, 0, 30)).await;
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::Authorization;
                conn.authorizer(
                    None::<fn(af_desk_db::rusqlite::hooks::AuthContext<'_>) -> Authorization>,
                )?;
                Ok(())
            })
            .expect("clear authorizer");

        assert!(
            tripped.load(std::sync::atomic::Ordering::SeqCst),
            "authorizer should have tripped global pause mid-tick"
        );
        assert!(stopped_runs.is_empty());
        assert_eq!(count_runs("1 = 1"), 0);
        assert!(has_skip());
        let cursor_after_stop = read_cursor_snapshot(&runtime.db, &auto_skip.id, &pid)
            .expect("cursor row exists after precheck");
        assert_eq!(cursor_after_stop.2, None);

        std::fs::write(
            &settings_path,
            json!({ "automations": { "enabled": true } }).to_string(),
        )
        .expect("re-enable automations");
        let mut sched = AutomationSchedulerState::new(june_10_ms(3, 59, 0));
        let active_runs =
            run_automation_scheduler_tick(&runtime, &gate, &mut sched, june_10_ms(4, 0, 30)).await;
        let skip_row = active_runs
            .iter()
            .find(|r| r.automation_id == auto_skip.id)
            .expect("skip_next consumed after release");
        assert_eq!(skip_row.status, "skipped");
        assert_eq!(skip_row.skip_reason.as_deref(), Some("skip_next"));
        assert!(!has_skip());
        assert_eq!(count_runs("skip_reason = 'skip_next'"), 1);
        let cursor_after_release = read_cursor_snapshot(&runtime.db, &auto_skip.id, &pid)
            .expect("cursor row exists after release");
        assert!(cursor_after_release.2.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn cron_overlap_detects_shared_work_key_from_other_automation() {
        let (root, runtime, pid) = test_db_runtime("cron-shared-wk");
        let auto_a = runtime
            .db
            .create_automation(&json!({
                "name": "Cron A",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "a" },
                "guards": { "overlapPolicy": "skip-if-running", "maxConcurrent": 2 },
                "workKey": "wk:shared-cron",
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create A");
        let auto_b = runtime
            .db
            .create_automation(&json!({
                "name": "Manual B",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "b" },
                "workKey": "wk:shared-cron",
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create B");
        let t0 = Utc
            .with_ymd_and_hms(2026, 6, 10, 11, 59, 0)
            .unwrap()
            .timestamp_millis();
        let t_due = Utc
            .with_ymd_and_hms(2026, 6, 10, 12, 0, 30)
            .unwrap()
            .timestamp_millis();
        assert!(matches!(
            runtime
                .db
                .try_admit_automation_run(&AutomationAdmissionRequest {
                    automation_id: &auto_b.id,
                    project_id: Some(&pid),
                    triggered_by: "manual",
                    slot_key: None,
                    work_key_override: Some("wk:shared-cron"),
                    session_id: None,
                    now_ms: t0,
                    max_concurrent: 2,
                    max_per_day: None,
                    quiet_hours_active: false,
                    overlap_policy_skip: true,
                    force: false,
                    allow_when_disabled: true,
                    mode: AutomationAdmissionMode::ReserveSlot,
                    promote_run_id: None,
                    record_skip_run: false,
                })
                .expect("admit B"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));
        let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
        let mut sched = AutomationSchedulerState::new(t0);
        let runs = run_automation_scheduler_tick(&runtime, &gate, &mut sched, t_due).await;
        let a_runs: Vec<_> = runs
            .into_iter()
            .filter(|r| r.automation_id == auto_a.id)
            .collect();
        assert_eq!(a_runs.len(), 1);
        assert_eq!(a_runs[0].status, "skipped");
        assert_eq!(a_runs[0].skip_reason.as_deref(), Some("overlap"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    fn insert_live_test_terminal(runtime: &AutomationRuntime, pty_id: &str, session_id: &str) {
        use std::sync::Mutex;

        use crate::pty_registry::{ManagedPtyEntry, PtySessionSharedState, ScrollbackBuffer};

        let state = Arc::new(Mutex::new(PtySessionSharedState {
            scrollback: ScrollbackBuffer::new(16),
            cols: 80,
            rows: 24,
            active_client: None,
            detached_at: None,
            exited: false,
            exit_code: None,
            exited_at: None,
        }));
        let entry = ManagedPtyEntry {
            pid: 0,
            session_id: Some(session_id.to_string()),
            cmd_tx: tokio::sync::mpsc::channel(1).0,
            state,
            detach_notify: Arc::new(tokio::sync::Notify::new()),
            task: tokio::spawn(std::future::pending()),
        };
        assert!(
            runtime
                .realtime
                .pty_sessions
                .insert_entry(pty_id.to_string(), entry)
                .is_ok()
        );
    }

    #[cfg(unix)]
    fn seed_active_session_work(
        runtime: &AutomationRuntime,
        pid: &str,
        provider_id: &str,
        label: &str,
    ) -> (String, tokio::sync::oneshot::Receiver<()>) {
        let (session, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": label,
                    "provider": provider_id,
                    "projectId": pid,
                    "startedBy": { "kind": "user" }
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create session");
        let turn_val = runtime
            .db
            .append_session_turn_with_model(
                &session.id,
                "message",
                &json!({ "text": label }),
                None,
                &TurnEffortPatch::default(),
                TurnOrigin::Owner,
            )
            .expect("append turn");
        let turn_id = jstr(&turn_val, "turnId").unwrap_or("turn-1").to_string();
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        runtime
            .state
            .active_turns
            .lock()
            .expect("active_turns")
            .insert(
                session.id.clone(),
                crate::runtime_state::ActiveTurnHandle {
                    turn_id,
                    cancel_tx,
                    done_rx: None,
                    af_bound: false,
                },
            );
        insert_live_test_terminal(runtime, &format!("pty-{provider_id}-{label}"), &session.id);
        (session.id, cancel_rx)
    }

    #[cfg(unix)]
    fn admit_manual_reserved_run(
        runtime: &AutomationRuntime,
        automation_id: &str,
        pid: &str,
        work_key: &str,
        max_concurrent: i64,
    ) -> String {
        match runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id,
                project_id: Some(pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some(work_key),
                session_id: None,
                now_ms: now_millis(),
                max_concurrent,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("admit")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted run, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_finished_waiting_and_running_runs_respects_active_session_work() {
        let (root, runtime, pid) = test_db_runtime("cancel-finished-waiting-running");
        assert!(!af_protocol::providers::ProviderId::ALL.is_empty());

        for provider in af_protocol::providers::ProviderId::ALL {
            let provider_id = provider.id();
            let auto = runtime
                .db
                .create_automation(&json!({
                    "name": format!("Cancel Guard {provider_id}"),
                    "enabled": true,
                    "trigger": { "type": "manual" },
                    "action": { "type": "start_session", "prompt": "hi", "provider": provider_id },
                    "guards": { "overlapPolicy": "run-anyway", "maxConcurrent": 8 },
                    "target": { "type": "project", "projectId": pid }
                }))
                .expect("create auto");

            for terminal_status in ["completed", "failed", "cancelled"] {
                let (sid, mut cancel_rx) =
                    seed_active_session_work(&runtime, &pid, provider_id, terminal_status);
                let admitted_id = admit_manual_reserved_run(
                    &runtime,
                    &auto.id,
                    &pid,
                    &format!("wk:{provider_id}:{terminal_status}"),
                    8,
                );
                bind_admitted_run_session(
                    &runtime.db,
                    &admitted_id,
                    Some(&sid),
                    terminal_status,
                    true,
                    None,
                )
                .expect("finish run");

                let seq_before = runtime.db.head_seq().expect("head seq");
                let res =
                    cancel_automation_run_with_turn(Some(&runtime), &runtime.db, &admitted_id)
                        .await
                        .expect("late cancel");
                assert_eq!(res.status, terminal_status);
                let contract = run_to_contract(&res);
                assert_eq!(contract["id"], admitted_id);
                assert_eq!(contract["status"], terminal_status);
                assert_eq!(contract["sessionId"], sid);
                assert!(matches!(
                    cancel_rx.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                ));
                assert!(runtime.realtime.pty_sessions.has_live_terminal(&sid));
                assert_eq!(
                    runtime.db.get_session(&sid).expect("session").status,
                    "running"
                );
                assert_eq!(
                    runtime.db.list_turns(&sid).expect("turns")[0].status,
                    "running"
                );
                let after_events = runtime
                    .db
                    .list_events_after(seq_before, 50)
                    .expect("after events");
                assert!(
                    !after_events
                        .iter()
                        .any(|e| e.event_type == "automation.run.cancelled")
                );
                assert!(
                    !after_events
                        .iter()
                        .any(|e| e.event_type == "agent.turn.completed")
                );
            }

            let (wait_run_id, wait_sid) =
                enqueue_waiting_run(&runtime, &auto.id, &pid, provider_id);
            let wait_turn = runtime
                .db
                .append_session_turn_with_model(
                    &wait_sid,
                    "message",
                    &json!({ "text": "waiting-session-user-work" }),
                    None,
                    &TurnEffortPatch::default(),
                    TurnOrigin::Owner,
                )
                .expect("append waiting turn");
            let (wait_cancel_tx, mut wait_cancel_rx) = tokio::sync::oneshot::channel();
            runtime
                .state
                .active_turns
                .lock()
                .expect("active_turns")
                .insert(
                    wait_sid.clone(),
                    crate::runtime_state::ActiveTurnHandle {
                        turn_id: jstr(&wait_turn, "turnId").unwrap_or("turn-w").to_string(),
                        cancel_tx: wait_cancel_tx,
                        done_rx: None,
                        af_bound: false,
                    },
                );
            insert_live_test_terminal(
                &runtime,
                &format!("pty-waiting-work-{provider_id}"),
                &wait_sid,
            );
            let seq_before_wait = runtime.db.head_seq().expect("head seq");
            let cancelled_wait =
                cancel_automation_run_with_turn(Some(&runtime), &runtime.db, &wait_run_id)
                    .await
                    .expect("cancel waiting");
            assert_eq!(cancelled_wait.status, "cancelled");
            assert!(matches!(
                wait_cancel_rx.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            ));
            assert!(runtime.realtime.pty_sessions.has_live_terminal(&wait_sid));
            assert_eq!(
                runtime.db.get_session(&wait_sid).expect("wait sess").status,
                "running"
            );
            assert_eq!(
                runtime.db.list_turns(&wait_sid).expect("wait turns")[0].status,
                "running"
            );
            let wait_events = runtime
                .db
                .list_events_after(seq_before_wait, 50)
                .expect("wait events");
            assert!(
                wait_events
                    .iter()
                    .any(|e| e.event_type == "automation.run.cancelled")
            );
            assert!(
                !wait_events
                    .iter()
                    .any(|e| e.event_type == "agent.turn.completed")
            );

            let (run_sid, mut run_cancel_rx) =
                seed_active_session_work(&runtime, &pid, provider_id, "running");
            let running_id = admit_manual_reserved_run(
                &runtime,
                &auto.id,
                &pid,
                &format!("wk:{provider_id}:running"),
                8,
            );
            bind_admitted_run_session(
                &runtime.db,
                &running_id,
                Some(&run_sid),
                "running",
                false,
                None,
            )
            .expect("mark running");
            let seq_before_running = runtime.db.head_seq().expect("head seq");
            let cancelled_running =
                cancel_automation_run_with_turn(Some(&runtime), &runtime.db, &running_id)
                    .await
                    .expect("cancel running");
            assert_eq!(cancelled_running.status, "cancelled");
            assert!(run_cancel_rx.try_recv().is_ok());
            assert!(!runtime.realtime.pty_sessions.has_live_terminal(&run_sid));
            assert_eq!(
                runtime.db.get_session(&run_sid).expect("run sess").status,
                "stopped"
            );
            assert_eq!(
                runtime.db.list_turns(&run_sid).expect("run turns")[0].status,
                "interrupted"
            );
            let running_events = runtime
                .db
                .list_events_after(seq_before_running, 50)
                .expect("running events");
            assert!(
                running_events
                    .iter()
                    .any(|e| e.event_type == "automation.run.cancelled")
            );
        }

        runtime.realtime.pty_sessions.shutdown_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_rechecks_run_state_after_waiting_on_session_lock() {
        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let (root, runtime, pid) = test_db_runtime("cancel-lock-recheck");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Lock Recheck",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi", "provider": default_provider },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let (session, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "shared-session",
                    "provider": default_provider,
                    "projectId": pid,
                    "startedBy": { "kind": "user" }
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("create session");
        let sid = session.id;
        let run_id = admit_manual_reserved_run(&runtime, &auto.id, &pid, "wk:lock-race", 1);
        bind_admitted_run_session(&runtime.db, &run_id, Some(&sid), "running", false, None)
            .expect("mark running");

        let session_lock = runtime.state.session_lock(&sid);
        let lock_guard = Arc::clone(&session_lock).lock_owned().await;
        let cancel_rt = runtime.clone();
        let cancel_rid = run_id.clone();
        let cancel_task = tokio::spawn(async move {
            cancel_automation_run_with_turn(Some(&cancel_rt), &cancel_rt.db, &cancel_rid).await
        });

        let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&session_lock) < 4 {
            assert!(
                tokio::time::Instant::now() < wait_deadline,
                "cancel task did not wait on session lock"
            );
            tokio::task::yield_now().await;
        }

        bind_admitted_run_session(&runtime.db, &run_id, Some(&sid), "completed", true, None)
            .expect("complete while lock held");
        let next_turn = runtime
            .db
            .append_session_turn_with_model(
                &sid,
                "message",
                &json!({ "text": "follow-up turn" }),
                None,
                &TurnEffortPatch::default(),
                TurnOrigin::Owner,
            )
            .expect("start follow-up turn");
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel();
        runtime
            .state
            .active_turns
            .lock()
            .expect("active_turns")
            .insert(
                sid.clone(),
                crate::runtime_state::ActiveTurnHandle {
                    turn_id: jstr(&next_turn, "turnId")
                        .unwrap_or("turn-next")
                        .to_string(),
                    cancel_tx,
                    done_rx: None,
                    af_bound: false,
                },
            );
        insert_live_test_terminal(&runtime, "pty-lock-recheck", &sid);
        let seq_before = runtime.db.head_seq().expect("head seq");
        drop(lock_guard);

        let res = cancel_task
            .await
            .expect("join cancel task")
            .expect("cancel result");
        assert_eq!(res.status, "completed");
        assert!(matches!(
            cancel_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(runtime.realtime.pty_sessions.has_live_terminal(&sid));
        assert_eq!(
            runtime.db.get_session(&sid).expect("session").status,
            "running"
        );
        assert_eq!(
            runtime
                .db
                .list_turns(&sid)
                .expect("turns")
                .last()
                .expect("follow-up turn")
                .status,
            "running"
        );
        let after_events = runtime
            .db
            .list_events_after(seq_before, 50)
            .expect("after events");
        assert!(
            !after_events
                .iter()
                .any(|e| e.event_type == "automation.run.cancelled")
        );
        assert!(
            !after_events
                .iter()
                .any(|e| e.event_type == "agent.turn.completed")
        );

        let (cas_sid, mut cas_cancel_rx) =
            seed_active_session_work(&runtime, &pid, default_provider, "cas-race");
        let cas_run_id = admit_manual_reserved_run(&runtime, &auto.id, &pid, "wk:cas-race", 2);
        bind_admitted_run_session(
            &runtime.db,
            &cas_run_id,
            Some(&cas_sid),
            "running",
            false,
            None,
        )
        .expect("mark cas run running");
        let db_path = runtime.db.db_path().expect("db path").to_path_buf();
        let race_rid = cas_run_id.clone();
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let armed_hook = Arc::clone(&armed);
        let seq_before_cas = runtime.db.head_seq().expect("head seq");
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{
                    AuthAction, AuthContext, Authorization, TransactionOperation,
                };
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    if matches!(
                        ctx.action,
                        AuthAction::Transaction {
                            operation: TransactionOperation::Begin
                        }
                    ) && armed_hook.swap(false, std::sync::atomic::Ordering::SeqCst)
                    {
                        let peer = af_desk_db::rusqlite::Connection::open(&db_path)
                            .expect("open peer sqlite connection");
                        peer.busy_timeout(Duration::from_secs(5))
                            .expect("peer busy timeout");
                        let updated = peer
                            .execute(
                                "UPDATE automation_runs
                                 SET status = 'completed',
                                     admission_state = 'released',
                                     finished_at = COALESCE(finished_at, '2026-01-01T00:00:00Z')
                                 WHERE id = ?1 AND status = 'running'",
                                [race_rid.as_str()],
                            )
                            .expect("complete run before cancel cas");
                        assert_eq!(updated, 1);
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install cancel cas race authorizer");

        let cas_res = cancel_automation_run_with_turn(Some(&runtime), &runtime.db, &cas_run_id)
            .await
            .expect("cancel after concurrent completion");
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthContext, Authorization};
                conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
                Ok(())
            })
            .expect("clear authorizer");

        assert!(!armed.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(cas_res.status, "completed");
        assert!(matches!(
            cas_cancel_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(runtime.realtime.pty_sessions.has_live_terminal(&cas_sid));
        assert_eq!(
            runtime
                .db
                .get_session(&cas_sid)
                .expect("cas session")
                .status,
            "running"
        );
        assert_eq!(
            runtime.db.list_turns(&cas_sid).expect("cas turns")[0].status,
            "running"
        );
        let cas_events = runtime
            .db
            .list_events_after(seq_before_cas, 50)
            .expect("cas events");
        assert!(
            !cas_events
                .iter()
                .any(|e| e.event_type == "automation.run.cancelled")
        );
        assert!(
            !cas_events
                .iter()
                .any(|e| e.event_type == "agent.turn.completed")
        );

        runtime.realtime.pty_sessions.shutdown_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_before_session_bind_prevents_turn_start_while_uncancelled_starts_once() {
        use std::os::unix::fs::PermissionsExt;

        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let (root, runtime, pid) = test_db_runtime("cancel-before-bind");
        let calls_log = root.join("fake-cli-calls.log");
        let cli = root.join("fake-automation-provider.sh");
        let script = format!(
            "#!/bin/sh\n\
             case \"$*\" in *--input-format*) ;; *) /bin/cat >/dev/null ;; esac\n\
             printf 'call\\n' >> \"{}\"\n\
             printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"fake-auto-1\"}}\\n'\n\
             printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"fake-auto-1\",\"result\":\"ok\"}}\\n'\n",
            calls_log.display()
        );
        std::fs::write(&cli, script).expect("write fake cli");
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *runtime
            .state
            .env
            .test_provider_bin
            .lock()
            .expect("provider") = Some(cli);

        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Pre-bind Cancel",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "run once", "provider": default_provider },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let trigger_sql = format!(
            "CREATE TEMP TRIGGER cancel_before_bind AFTER INSERT ON sessions
             BEGIN
               UPDATE automation_runs
               SET status = 'cancelled',
                   admission_state = 'released',
                   finished_at = COALESCE(finished_at, NEW.created_at)
               WHERE automation_id = '{}'
                 AND status = 'queued'
                 AND admission_state = 'reserved';
             END;",
            auto.id
        );
        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch(&trigger_sql)?;
                Ok(())
            })
            .expect("install trigger");

        let cancelled =
            execute_automation_run(&runtime, &auto.id, Some(&pid), "manual", None, None)
                .await
                .unwrap_or_else(|_| panic!("cancelled run must return record"));
        assert_eq!(cancelled.status, "cancelled");
        assert!(cancelled.session_id.is_none());
        assert_eq!(
            runtime
                .db
                .get_automation_run(&cancelled.id)
                .expect("stored cancelled run")
                .status,
            "cancelled"
        );
        let live_sessions_after_cancel: i64 = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count live sessions");
        assert_eq!(live_sessions_after_cancel, 0);
        let turns_after_cancel: i64 = runtime
            .db
            .with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))
                    .map_err(Into::into)
            })
            .expect("count turns");
        assert_eq!(turns_after_cancel, 0);
        assert!(!calls_log.exists());

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch("DROP TRIGGER cancel_before_bind;")?;
                Ok(())
            })
            .expect("drop trigger");

        let (wait_run_id, wait_sid) =
            enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        let wait_turn = runtime
            .db
            .append_session_turn_with_model(
                &wait_sid,
                "message",
                &json!({ "text": "waiting-session-active-user-turn" }),
                None,
                &TurnEffortPatch::default(),
                TurnOrigin::Owner,
            )
            .expect("append active user turn");
        let (wait_cancel_tx, mut wait_cancel_rx) = tokio::sync::oneshot::channel();
        runtime
            .state
            .active_turns
            .lock()
            .expect("active_turns")
            .insert(
                wait_sid.clone(),
                crate::runtime_state::ActiveTurnHandle {
                    turn_id: jstr(&wait_turn, "turnId")
                        .unwrap_or("user-turn")
                        .to_string(),
                    cancel_tx: wait_cancel_tx,
                    done_rx: None,
                    af_bound: false,
                },
            );
        insert_live_test_terminal(&runtime, "pty-prebind-wait-user", &wait_sid);
        let wait_lock = runtime.state.session_lock(&wait_sid);
        let wait_guard = Arc::clone(&wait_lock).lock_owned().await;
        let promote_rt = runtime.clone();
        let promote_rid = wait_run_id.clone();
        let promote_task = tokio::spawn(async move {
            promote_waiting_automation_run(&promote_rt, &promote_rid, PROMOTE_OWNER_ACTOR).await
        });
        let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while {
            let adm: String = runtime
                .db
                .with_conn(|conn| {
                    conn.query_row(
                        "SELECT admission_state FROM automation_runs WHERE id = ?1",
                        [wait_run_id.as_str()],
                        |r| r.get(0),
                    )
                    .map_err(Into::into)
                })
                .expect("read admission state");
            adm != af_desk_db::AUTOMATION_ADMISSION_RESERVED || Arc::strong_count(&wait_lock) < 4
        } {
            assert!(
                tokio::time::Instant::now() < wait_deadline,
                "promote task did not wait on session lock after reserving slot"
            );
            tokio::task::yield_now().await;
        }
        assert_eq!(
            runtime
                .db
                .get_automation_run(&wait_run_id)
                .expect("wait run status while locked")
                .status,
            "queued"
        );
        let cancel_rt = runtime.clone();
        let cancel_rid = wait_run_id.clone();
        let cancel_task = tokio::spawn(async move {
            cancel_automation_run_with_turn(Some(&cancel_rt), &cancel_rt.db, &cancel_rid).await
        });
        let cancel_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&wait_lock) < 5 {
            assert!(
                tokio::time::Instant::now() < cancel_deadline,
                "cancel task did not wait on session lock"
            );
            tokio::task::yield_now().await;
        }
        drop(wait_guard);
        let cancel_res = cancel_task
            .await
            .expect("join cancel task")
            .expect("cancel waiting run with runtime");
        let promoted = promote_task
            .await
            .expect("join promote task")
            .expect("promoted run must return record");
        assert!(matches!(cancel_res.status.as_str(), "cancelled" | "failed"));
        assert_eq!(promoted.status, cancel_res.status);
        if promoted.status == "failed" {
            assert_eq!(
                promoted
                    .error
                    .as_ref()
                    .and_then(|e| e.get("code"))
                    .and_then(Value::as_str),
                Some("session_busy")
            );
        }
        assert!(matches!(
            wait_cancel_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(runtime.realtime.pty_sessions.has_live_terminal(&wait_sid));
        assert_eq!(
            runtime
                .db
                .get_session(&wait_sid)
                .expect("wait session")
                .status,
            "running"
        );
        let wait_turns = runtime.db.list_turns(&wait_sid).expect("wait turns");
        assert_eq!(wait_turns.len(), 1);
        assert_eq!(wait_turns[0].status, "running");
        assert!(!calls_log.exists());

        let mut rx = runtime.realtime.subscribe();
        let started = execute_automation_run(&runtime, &auto.id, Some(&pid), "manual", None, None)
            .await
            .unwrap_or_else(|_| panic!("uncancelled run must start"));
        assert_eq!(started.status, "running");
        let sid = started.session_id.clone().expect("started session id");
        assert_eq!(runtime.db.list_turns(&sid).expect("started turns").len(), 1);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "uncancelled turn did not complete");
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(ev))
                    if ev.session_id.as_deref() == Some(sid.as_str())
                        && matches!(
                            ev.event_type.as_str(),
                            "agent.turn.completed" | "turn.completed"
                        ) =>
                {
                    break;
                }
                Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(broadcast::error::RecvError::Closed)) => {
                    panic!("realtime channel closed before turn completion")
                }
                Err(_) => panic!("timed out waiting for uncancelled turn completion"),
            }
        }
        let logged_calls = std::fs::read_to_string(&calls_log)
            .expect("calls log")
            .lines()
            .count();
        assert_eq!(logged_calls, 1);
        runtime.realtime.pty_sessions.shutdown_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fail_admitted_run_respects_session_lock_and_live_terminal() {
        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let (root, runtime, pid) = test_db_runtime("fail-admitted-lock-pty");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Fail Guard",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi", "provider": default_provider },
                "guards": { "overlapPolicy": "run-anyway", "maxConcurrent": 4 },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let (live_run_id, live_sid) =
            enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        insert_live_test_terminal(&runtime, "pty-fail-guard-live", &live_sid);
        let failed_live = fail_admitted_run(
            &runtime,
            &live_run_id,
            &bad_db("unregistered_provider", "unregistered_stub"),
        )
        .await
        .expect("fail live terminal waiting run");
        assert_eq!(failed_live.status, "failed");
        assert!(runtime.realtime.pty_sessions.has_live_terminal(&live_sid));
        assert_eq!(
            runtime.db.get_session(&live_sid).expect("live sess").status,
            "queued"
        );
        assert!(
            runtime
                .db
                .list_turns(&live_sid)
                .expect("live turns")
                .is_empty()
        );

        let (locked_run_id, locked_sid) =
            enqueue_waiting_run(&runtime, &auto.id, &pid, default_provider);
        let lock = runtime.state.session_lock(&locked_sid);
        let guard = Arc::clone(&lock).lock_owned().await;
        let rt_clone = runtime.clone();
        let rid_clone = locked_run_id.clone();
        let fail_task = tokio::spawn(async move {
            fail_admitted_run(
                &rt_clone,
                &rid_clone,
                &bad_db("unregistered_provider", "unregistered_stub"),
            )
            .await
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&lock) < 4 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "fail_admitted_run did not wait on session lock"
            );
            tokio::task::yield_now().await;
        }
        insert_live_test_terminal(&runtime, "pty-fail-guard-race", &locked_sid);
        drop(guard);
        let failed_locked = fail_task
            .await
            .expect("join fail task")
            .expect("fail locked waiting run");
        assert_eq!(failed_locked.status, "failed");
        assert!(runtime.realtime.pty_sessions.has_live_terminal(&locked_sid));
        assert_eq!(
            runtime
                .db
                .get_session(&locked_sid)
                .expect("locked sess")
                .status,
            "queued"
        );
        assert!(
            runtime
                .db
                .list_turns(&locked_sid)
                .expect("locked turns")
                .is_empty()
        );

        runtime.realtime.pty_sessions.shutdown_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn start_failures_release_slot_clear_session_and_read_updated_run_in_tx() {
        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let (root, runtime, pid) = test_db_runtime("start-failures-cleanup");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Start Failure Cleanup",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi", "provider": default_provider },
                "guards": { "overlapPolicy": "run-anyway", "maxConcurrent": 1 },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let session_inserted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let deny_next_run_read = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let sess_flag = Arc::clone(&session_inserted);
        let deny_flag = Arc::clone(&deny_next_run_read);
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    match ctx.action {
                        AuthAction::Insert {
                            table_name: "sessions",
                        } => {
                            sess_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        AuthAction::Read { table_name, .. }
                            if table_name == "automation_runs"
                                && sess_flag.load(std::sync::atomic::Ordering::SeqCst)
                                && deny_flag.swap(false, std::sync::atomic::Ordering::SeqCst) =>
                        {
                            return Authorization::Deny;
                        }
                        _ => {}
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install read failure authorizer");
        let read_err =
            execute_automation_run(&runtime, &auto.id, Some(&pid), "manual", None, None).await;
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthContext, Authorization};
                conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
                Ok(())
            })
            .expect("clear read failure authorizer");
        assert!(read_err.is_err());
        assert!(!deny_next_run_read.load(std::sync::atomic::Ordering::SeqCst));
        let runs_after_read_err = runtime
            .db
            .list_scheduled_runs_filtered(None, Some(&auto.id), None, None, 10)
            .expect("list runs after read err");
        assert_eq!(runs_after_read_err.len(), 1);
        assert_eq!(runs_after_read_err[0].status, "failed");
        assert!(runs_after_read_err[0].session_id.is_none());
        let adm_after_read_err: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [runs_after_read_err[0].id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission state");
        assert_eq!(
            adm_after_read_err,
            af_desk_db::AUTOMATION_ADMISSION_RELEASED
        );
        let live_after_read_err: i64 = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count live sessions after read err");
        assert_eq!(live_after_read_err, 0);

        let repeat_sess_inserted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let repeat_scope_denies = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let repeat_sess_flag = Arc::clone(&repeat_sess_inserted);
        let repeat_deny_count = Arc::clone(&repeat_scope_denies);
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    match ctx.action {
                        AuthAction::Insert {
                            table_name: "sessions",
                        } => {
                            repeat_sess_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        AuthAction::Read {
                            table_name,
                            column_name: "scope",
                        } if table_name == "automation_runs"
                            && repeat_sess_flag.load(std::sync::atomic::Ordering::SeqCst) =>
                        {
                            repeat_deny_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            return Authorization::Deny;
                        }
                        _ => {}
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install persistent scope deny authorizer");
        let repeat_read_err =
            execute_automation_run(&runtime, &auto.id, Some(&pid), "manual", None, None).await;
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthContext, Authorization};
                conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
                Ok(())
            })
            .expect("clear persistent scope deny authorizer");
        assert!(repeat_read_err.is_err());
        assert!(repeat_scope_denies.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        let runs_after_repeat = runtime
            .db
            .list_scheduled_runs_filtered(None, Some(&auto.id), None, None, 10)
            .expect("list runs after repeat read err");
        assert_eq!(runs_after_repeat.len(), 2);
        let repeat_failed = runs_after_repeat
            .iter()
            .find(|r| r.id != runs_after_read_err[0].id)
            .expect("repeat failed run");
        assert_eq!(repeat_failed.status, "failed");
        assert!(repeat_failed.session_id.is_none());
        let adm_after_repeat: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [repeat_failed.id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission state after repeat read err");
        assert_eq!(adm_after_repeat, af_desk_db::AUTOMATION_ADMISSION_RELEASED);
        let live_after_repeat: i64 = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count live sessions after repeat read err");
        assert_eq!(live_after_repeat, 0);

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch(
                    "CREATE TEMP TRIGGER fail_first_turn BEFORE INSERT ON turns
                     BEGIN
                       SELECT RAISE(ABORT, 'turn_insert_failed');
                     END;",
                )?;
                Ok(())
            })
            .expect("install turn failure trigger");
        let turn_err =
            execute_automation_run(&runtime, &auto.id, Some(&pid), "manual", None, None).await;
        assert!(turn_err.is_err());
        let runs_after_turn_err = runtime
            .db
            .list_scheduled_runs_filtered(None, Some(&auto.id), None, None, 10)
            .expect("list runs after turn err");
        assert_eq!(runs_after_turn_err.len(), 3);
        let latest_failed = runs_after_turn_err
            .iter()
            .find(|r| r.id != runs_after_read_err[0].id && r.id != repeat_failed.id)
            .expect("third run");
        assert_eq!(latest_failed.status, "failed");
        assert!(latest_failed.session_id.is_none());
        assert!(latest_failed.skip_reason.is_none());
        let adm_after_turn_err: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [latest_failed.id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission state after turn err");
        assert_eq!(
            adm_after_turn_err,
            af_desk_db::AUTOMATION_ADMISSION_RELEASED
        );
        let live_after_turn_err: i64 = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count live sessions after turn err");
        assert_eq!(live_after_turn_err, 0);

        let tx_active = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reads_outside_tx = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let tx_flag = Arc::clone(&tx_active);
        let outside_reads = Arc::clone(&reads_outside_tx);
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{
                    AuthAction, AuthContext, Authorization, TransactionOperation,
                };
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    match ctx.action {
                        AuthAction::Transaction {
                            operation: TransactionOperation::Begin,
                        } => {
                            tx_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        AuthAction::Transaction {
                            operation:
                                TransactionOperation::Release
                                | TransactionOperation::Rollback
                                | TransactionOperation::Unknown,
                        } => {
                            tx_flag.store(false, std::sync::atomic::Ordering::SeqCst);
                        }
                        AuthAction::Read { table_name, .. }
                            if table_name == "automation_runs"
                                && !tx_flag.load(std::sync::atomic::Ordering::SeqCst) =>
                        {
                            outside_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                        _ => {}
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install tx read authorizer");
        let (checked_rec, changed) = runtime
            .db
            .update_automation_run_state_checked(
                &latest_failed.id,
                AutomationRunStateUpdate {
                    status: "failed",
                    session_id: None,
                    clear_session_id: false,
                    error: None,
                    finished: true,
                    release_admission: true,
                    expected_status: Some("queued"),
                    active_only: true,
                },
            )
            .expect("checked update");
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthContext, Authorization};
                conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
                Ok(())
            })
            .expect("clear tx read authorizer");
        assert!(!changed);
        assert_eq!(checked_rec.status, "failed");
        assert_eq!(
            reads_outside_tx.load(std::sync::atomic::Ordering::SeqCst),
            0
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn setup_running_watched_run(
        runtime: &AutomationRuntime,
        pid: &str,
        name: &str,
    ) -> (String, String, String) {
        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": name,
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hi", "provider": default_provider },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let (session, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": name,
                    "provider": default_provider,
                    "projectId": pid,
                    "startedBy": { "kind": "user" },
                    "startMeta": { "autonomyExplicit": true, "elevationGrant": "owner" },
                    "status": "queued"
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("create session");
        let run_id = match runtime
            .db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(pid),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: None,
                session_id: Some(&session.id),
                now_ms: now_millis(),
                max_concurrent: 1,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: true,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("admit run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted run, got {other:?}"),
        };
        let _ = bind_admitted_run_session(
            &runtime.db,
            &run_id,
            Some(&session.id),
            "running",
            false,
            None,
        )
        .expect("mark running");
        let turn_val = runtime
            .db
            .append_session_turn_with_model(
                &session.id,
                "message",
                &json!({ "text": "hi" }),
                None,
                &TurnEffortPatch::default(),
                TurnOrigin::Host,
            )
            .expect("append turn");
        let turn_id = jstr(&turn_val, "turnId").expect("turn id").to_string();
        (run_id, session.id, turn_id)
    }

    #[tokio::test]
    async fn unrelated_event_flood_does_not_starve_watcher_poll() {
        let (root, runtime, pid) = test_db_runtime("watcher-flood-poll");
        let (run_id, session_id, turn_id) = setup_running_watched_run(&runtime, &pid, "Flood Test");
        let rx = runtime.realtime.subscribe();
        let watcher = tokio::spawn(run_automation_run_watcher(WatchRunParams {
            db: Arc::clone(&runtime.db),
            rt: Arc::clone(&runtime.realtime),
            runtime: runtime.clone(),
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            turn_id: turn_id.clone(),
            rx,
            timeout: Duration::from_secs(10),
            poll_every: Duration::from_millis(RUN_WATCHER_POLL_INTERVAL_MS),
        }));

        let stop_flood = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop_flood);
        let flood_rt = Arc::clone(&runtime.realtime);
        let flood_task = tokio::spawn(async move {
            let mut seq = 1_000_000i64;
            while !stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                seq += 1;
                flood_rt.publish_event(
                    seq,
                    "agent.item.delta",
                    None,
                    Some("unrelated-session".to_string()),
                    json!({ "sessionId": "unrelated-session", "seq": seq }),
                );
                tokio::task::yield_now().await;
            }
        });

        tokio::task::yield_now().await;
        runtime
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE turns SET status = 'completed', completed_at = COALESCE(completed_at, started_at) WHERE id = ?1",
                    [turn_id.as_str()],
                )?;
                Ok(())
            })
            .expect("complete watched turn in db");

        let finished = tokio::time::timeout(Duration::from_secs(2), watcher).await;
        stop_flood.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = flood_task.await;
        assert!(
            finished.is_ok(),
            "unrelated event flood starved the 250ms DB terminal poll"
        );
        finished.expect("watcher timeout").expect("watcher join");

        let settled = runtime
            .db
            .get_automation_run(&run_id)
            .expect("read settled run");
        assert_eq!(settled.status, "completed");
        assert!(settled.finished_at.is_some());
        let adm: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [run_id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission state");
        assert_eq!(adm, af_desk_db::AUTOMATION_ADMISSION_RELEASED);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn transient_db_error_during_settle_retries_and_settles_run() {
        let (root, runtime, pid) = test_db_runtime("watcher-transient-settle-err");
        let (run_id, session_id, turn_id) =
            setup_running_watched_run(&runtime, &pid, "Transient DB Err");

        let direct_deny = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let direct_flag = Arc::clone(&direct_deny);
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    if let AuthAction::Update { table_name, .. } = ctx.action
                        && table_name == "automation_runs"
                        && direct_flag.load(std::sync::atomic::Ordering::SeqCst)
                    {
                        return Authorization::Deny;
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install persistent update deny");
        assert!(
            !settle_watched_run(
                &runtime.db,
                &runtime.realtime,
                &runtime,
                &run_id,
                &session_id,
                "completed",
                None,
            )
            .await
        );
        assert_eq!(
            runtime
                .db
                .get_automation_run(&run_id)
                .expect("still running")
                .status,
            "running"
        );

        let deny_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let once_flag = Arc::clone(&deny_once);
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    if let AuthAction::Update { table_name, .. } = ctx.action
                        && table_name == "automation_runs"
                        && once_flag.swap(false, std::sync::atomic::Ordering::SeqCst)
                    {
                        return Authorization::Deny;
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install one-shot update deny");

        let rx = runtime.realtime.subscribe();
        let watcher = tokio::spawn(run_automation_run_watcher(WatchRunParams {
            db: Arc::clone(&runtime.db),
            rt: Arc::clone(&runtime.realtime),
            runtime: runtime.clone(),
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            turn_id: turn_id.clone(),
            rx,
            timeout: Duration::from_secs(10),
            poll_every: Duration::from_millis(RUN_WATCHER_POLL_INTERVAL_MS),
        }));

        runtime.realtime.publish_event(
            runtime.db.head_seq().expect("head seq") + 1,
            "agent.turn.completed",
            None,
            Some(session_id.clone()),
            json!({
                "type": "turn.completed",
                "sessionId": session_id,
                "turnId": turn_id,
            }),
        );

        let finished = tokio::time::timeout(Duration::from_secs(2), watcher).await;
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthContext, Authorization};
                conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
                Ok(())
            })
            .expect("clear authorizer");

        assert!(
            finished.is_ok(),
            "watcher exited or stalled after transient DB error"
        );
        finished.expect("watcher timeout").expect("watcher join");
        assert!(
            !deny_once.load(std::sync::atomic::Ordering::SeqCst),
            "expected one-shot DB update error to trigger"
        );

        let settled = runtime
            .db
            .get_automation_run(&run_id)
            .expect("read settled run");
        assert_eq!(settled.status, "completed");
        assert!(settled.finished_at.is_some());
        let adm: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [run_id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission state");
        assert_eq!(adm, af_desk_db::AUTOMATION_ADMISSION_RELEASED);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stale_turn_completed_event_does_not_complete_new_automation_run() {
        use std::os::unix::fs::PermissionsExt;

        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let (root, runtime, pid) = test_db_runtime("stale-turn-completed");
        let gate_file = root.join("release-cli");
        let cli = root.join("fake-gated-provider.sh");
        let script = format!(
            "#!/bin/sh\n\
             case \"$*\" in *--input-format*) ;; *) /bin/cat >/dev/null ;; esac\n\
             printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"fake-gated-1\"}}\\n'\n\
             while [ ! -f \"{}\" ]; do sleep 0.05; done\n\
             printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"fake-gated-1\",\"result\":\"ok\"}}\\n'\n",
            gate_file.display()
        );
        std::fs::write(&cli, script).expect("write gated cli");
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *runtime
            .state
            .env
            .test_provider_bin
            .lock()
            .expect("provider") = Some(cli);

        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Stale Event Guard",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hold", "provider": default_provider },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let started = execute_automation_run(&runtime, &auto.id, Some(&pid), "manual", None, None)
            .await
            .unwrap_or_else(|_| panic!("run must start"));
        assert_eq!(started.status, "running");
        let sid = started.session_id.clone().expect("session id");
        let real_turn_id = runtime
            .db
            .list_turns(&sid)
            .expect("turns")
            .last()
            .expect("active turn")
            .id
            .clone();

        runtime.realtime.publish_event(
            runtime.db.head_seq().expect("head seq") + 1,
            "agent.turn.completed",
            None,
            Some(sid.clone()),
            json!({
                "type": "turn.completed",
                "sessionId": sid,
                "turnId": "stale-previous-turn-id",
            }),
        );
        runtime.realtime.publish_event(
            runtime.db.head_seq().expect("head seq") + 2,
            "agent.turn.completed",
            None,
            Some(sid.clone()),
            json!({
                "type": "turn.completed",
                "sessionId": sid,
            }),
        );
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(
            runtime
                .db
                .get_automation_run(&started.id)
                .expect("still running")
                .status,
            "running"
        );
        assert!(event_matches_turn(
            &json!({ "turnId": real_turn_id }),
            &real_turn_id
        ));
        assert!(event_matches_turn(
            &json!({ "turn": { "id": real_turn_id } }),
            &real_turn_id
        ));
        assert!(!event_matches_turn(
            &json!({ "turnId": "stale-previous-turn-id" }),
            &real_turn_id
        ));
        assert!(!event_matches_turn(&json!({}), &real_turn_id));

        std::fs::write(&gate_file, "go").expect("release cli");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if runtime
                .db
                .get_automation_run(&started.id)
                .expect("poll run")
                .status
                == "completed"
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "automation run did not complete after real turn finished"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn interrupted_turn_completed_event_settles_as_cancelled_with_stop_reason() {
        assert_eq!(
            terminal_status_for_event(
                "agent.turn.completed",
                &json!({ "interrupted": true, "reason": "estop_active", "stopReason": "user_stop" })
            ),
            Some(("cancelled", Some(json!({ "code": "estop_active" }))))
        );
        assert_eq!(
            terminal_status_for_event(
                "agent.turn.completed",
                &json!({ "interrupted": true, "stopReason": "user_stop", "turn": { "stopReason": "fallback" } })
            ),
            Some(("cancelled", Some(json!({ "code": "user_stop" }))))
        );
        assert_eq!(
            terminal_status_for_event(
                "agent.turn.completed",
                &json!({ "interrupted": true, "turn": { "stopReason": "system_interrupted" } })
            ),
            Some(("cancelled", Some(json!({ "code": "system_interrupted" }))))
        );
        assert_eq!(
            terminal_status_for_event(
                "agent.turn.completed",
                &json!({ "interrupted": true, "error": { "code": "explicit_err" }, "stopReason": "user_stop" })
            ),
            Some(("cancelled", Some(json!({ "code": "explicit_err" }))))
        );
        assert_eq!(
            terminal_status_for_event(
                "agent.turn.completed",
                &json!({ "interrupted": true, "error": null, "stopReason": "user_stop" })
            ),
            Some(("cancelled", Some(json!({ "code": "user_stop" }))))
        );
        assert_eq!(
            terminal_status_for_event(
                "agent.turn.completed",
                &json!({ "interrupted": true, "error": null, "turn": { "error": null, "stopReason": "system_interrupted" } })
            ),
            Some(("cancelled", Some(json!({ "code": "system_interrupted" }))))
        );
        assert_eq!(
            terminal_status_for_event("agent.turn.completed", &json!({ "interrupted": true })),
            Some(("cancelled", None))
        );

        let (root, runtime, pid) = test_db_runtime("watcher-interrupted-event-parity");
        let (run_id, session_id, turn_id) =
            setup_running_watched_run(&runtime, &pid, "Interrupted Event Parity");
        let rx = runtime.realtime.subscribe();
        let watcher = tokio::spawn(run_automation_run_watcher(WatchRunParams {
            db: Arc::clone(&runtime.db),
            rt: Arc::clone(&runtime.realtime),
            runtime: runtime.clone(),
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            turn_id: turn_id.clone(),
            rx,
            timeout: Duration::from_secs(10),
            poll_every: Duration::from_secs(5),
        }));

        runtime.realtime.publish_event(
            runtime.db.head_seq().expect("head seq") + 1,
            "agent.turn.completed",
            None,
            Some(session_id.clone()),
            json!({
                "type": "turn.completed",
                "sessionId": session_id,
                "turnId": turn_id,
                "interrupted": true,
                "stopReason": "user_stop",
            }),
        );

        tokio::time::timeout(Duration::from_secs(2), watcher)
            .await
            .expect("watcher timeout")
            .expect("watcher join");

        let settled = runtime
            .db
            .get_automation_run(&run_id)
            .expect("read settled run");
        assert_eq!(settled.status, "cancelled");
        assert_eq!(
            settled
                .error
                .as_ref()
                .and_then(|e| e.get("code"))
                .and_then(Value::as_str),
            Some("user_stop")
        );
        let adm: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [run_id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission state");
        assert_eq!(adm, af_desk_db::AUTOMATION_ADMISSION_RELEASED);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn deadline_final_settle_retries_transient_db_errors_and_releases_slot() {
        let (root, runtime, pid) = test_db_runtime("watcher-deadline-final-retry");
        let (run_id, session_id, turn_id) =
            setup_running_watched_run(&runtime, &pid, "Deadline Retry Test");

        runtime
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE turns SET status = 'completed', completed_at = COALESCE(completed_at, started_at) WHERE id = ?1",
                    [turn_id.as_str()],
                )?;
                Ok(())
            })
            .expect("complete watched turn in db");

        let remaining_denies = Arc::new(std::sync::atomic::AtomicUsize::new(2));
        let denies_flag = Arc::clone(&remaining_denies);
        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
                conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                    if let AuthAction::Update { table_name, .. } = ctx.action
                        && table_name == "automation_runs"
                        && denies_flag
                            .try_update(
                                std::sync::atomic::Ordering::SeqCst,
                                std::sync::atomic::Ordering::SeqCst,
                                |n| n.checked_sub(1),
                            )
                            .is_ok()
                    {
                        return Authorization::Deny;
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .expect("install two-shot update deny");

        let rx = runtime.realtime.subscribe();
        let watcher = tokio::spawn(run_automation_run_watcher(WatchRunParams {
            db: Arc::clone(&runtime.db),
            rt: Arc::clone(&runtime.realtime),
            runtime: runtime.clone(),
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            turn_id: turn_id.clone(),
            rx,
            timeout: Duration::from_millis(100),
            poll_every: Duration::from_secs(5),
        }));

        tokio::time::timeout(Duration::from_secs(3), watcher)
            .await
            .expect("deadline retry watcher timeout")
            .expect("deadline retry watcher join");

        runtime
            .db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::hooks::{AuthContext, Authorization};
                conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
                Ok(())
            })
            .expect("clear authorizer");

        assert_eq!(
            remaining_denies.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        let settled = runtime
            .db
            .get_automation_run(&run_id)
            .expect("read settled run");
        assert_eq!(settled.status, "completed");
        assert!(settled.finished_at.is_some());
        let adm: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [run_id.as_str()],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read admission state");
        assert_eq!(adm, af_desk_db::AUTOMATION_ADMISSION_RELEASED);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn silently_interrupted_automation_turn_settles_from_own_db_status_not_latest_turn() {
        use std::os::unix::fs::PermissionsExt;

        let default_provider = af_protocol::providers::ProviderId::ALL[0].id();
        let (root, runtime, pid) = test_db_runtime("silent-interrupt-db-settle");
        let gate_file = root.join("never-release");
        let cli = root.join("fake-hold-provider.sh");
        let script = format!(
            "#!/bin/sh\n\
             case \"$*\" in *--input-format*) ;; *) /bin/cat >/dev/null ;; esac\n\
             printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"fake-hold-1\"}}\\n'\n\
             while [ ! -f \"{}\" ]; do sleep 0.05; done\n",
            gate_file.display()
        );
        std::fs::write(&cli, script).expect("write hold cli");
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *runtime
            .state
            .env
            .test_provider_bin
            .lock()
            .expect("provider") = Some(cli);

        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Silent Interrupt Guard",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "hold", "provider": default_provider },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let started = execute_automation_run(&runtime, &auto.id, Some(&pid), "manual", None, None)
            .await
            .unwrap_or_else(|_| panic!("run must start"));
        assert_eq!(started.status, "running");
        let sid = started.session_id.clone().expect("session id");
        let auto_turn_id = runtime
            .db
            .list_turns(&sid)
            .expect("turns")
            .last()
            .expect("auto turn")
            .id
            .clone();

        runtime
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE turns SET status = 'interrupted', stop_reason = 'system_interrupted', completed_at = COALESCE(completed_at, started_at) WHERE id = ?1",
                    [auto_turn_id.as_str()],
                )?;
                Ok(())
            })
            .expect("silently interrupt auto turn");
        let later_turn_val = runtime
            .db
            .append_session_turn_with_model(
                &sid,
                "message",
                &json!({ "text": "later user turn" }),
                None,
                &TurnEffortPatch::default(),
                TurnOrigin::Host,
            )
            .expect("append later user turn");
        let later_turn_id = jstr(&later_turn_val, "turnId")
            .expect("later turn id")
            .to_string();
        assert_ne!(later_turn_id, auto_turn_id);
        runtime
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE turns SET status = 'completed', completed_at = COALESCE(completed_at, started_at) WHERE id = ?1",
                    [later_turn_id.as_str()],
                )?;
                Ok(())
            })
            .expect("complete later user turn");
        let turns_after = runtime.db.list_turns(&sid).expect("turns after later turn");
        let last_turn = turns_after.last().expect("last turn");
        assert_eq!(last_turn.id, later_turn_id);
        assert_eq!(last_turn.status, "completed");
        runtime.realtime.publish_event(
            runtime.db.head_seq().expect("head seq") + 1,
            "agent.turn.completed",
            None,
            Some(sid.clone()),
            json!({
                "type": "turn.completed",
                "sessionId": sid,
                "turnId": later_turn_id,
            }),
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let settled = loop {
            let rec = runtime
                .db
                .get_automation_run(&started.id)
                .expect("poll run");
            if rec.status != "running" {
                break rec;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "watcher stalled instead of settling silently interrupted turn"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(settled.status, "cancelled");
        assert_eq!(
            settled
                .error
                .as_ref()
                .and_then(|e| e.get("code"))
                .and_then(Value::as_str),
            Some("system_interrupted")
        );
        std::fs::write(&gate_file, "stop").expect("release hold cli");
        cancel_active_turn(&runtime.state, &sid);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn watch_disable_event_and_lag_replay_idempotency() {
        let (root, runtime, pid) = test_db_runtime("3381-7");

        let bot = runtime
            .db
            .create_bot(&json!({
                "displayName": "Watch Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        runtime
            .db
            .create_bot_routine(
                &bot_id,
                &json!({
                    "routineId": "rt-watch-7",
                    "title": "Routine 7",
                    "scheduleMode": "daily",
                    "timeOfDay": "09:00"
                }),
            )
            .expect("create routine");
        runtime
            .db
            .upsert_bot_watch_cursor(&json!({
                "botId": bot_id,
                "watchId": "watch-3381-7",
                "routineId": "rt-watch-7"
            }))
            .expect("create watch");
        let before_disable_seq = runtime.db.head_seq().expect("head seq before disable");
        runtime
            .db
            .upsert_bot_watch_cursor(&json!({
                "action": "set_disabled",
                "watchId": "watch-3381-7",
                "disabled": true
            }))
            .expect("disable watch");
        let watch_events = runtime
            .db
            .list_events_in_range(before_disable_seq, i64::MAX, 20)
            .expect("list watch events");
        assert!(
            watch_events.iter().any(|ev| {
                ev.event_type == "bot.watch.upserted"
                    && ev.payload.get("watchId").and_then(Value::as_str) == Some("watch-3381-7")
                    && ev.payload.get("botId").and_then(Value::as_str) == Some(bot_id.as_str())
                    && ev.payload.get("watchDisabled").and_then(Value::as_bool) == Some(true)
            }),
            "set_disabled must record bot.watch.upserted: {watch_events:?}"
        );

        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Lag Replay Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "replay check",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create event automation");
        let initial_seq = runtime.db.head_seq().expect("head seq before lagged event");
        let mut cursor = initial_seq;
        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid }),
                )?;
                Ok(())
            })
            .expect("append missed event directly to db");

        let mut completed_by_seq = HashMap::new();
        let (replayed, deferred) =
            replay_automation_events_from_cursor(&runtime, &mut cursor, &mut completed_by_seq)
                .await
                .expect("replay after lag");
        assert!(!deferred);
        assert_eq!(replayed, 1);
        assert!(cursor > initial_seq);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 1);

        let (replayed_again, deferred_again) =
            replay_automation_events_from_cursor(&runtime, &mut cursor, &mut completed_by_seq)
                .await
                .expect("second replay must be idempotent");
        assert!(!deferred_again);
        assert_eq!(replayed_again, 0);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn capture_cursor_before_subscribe_and_replay_handles_many_batches_and_deferral() {
        let (root, runtime, pid) = test_db_runtime("3381-r2-replay");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Replay Batch Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "batch check",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create event automation");

        let (captured_cursor_opt, _subscribed_at_ts, _rx) =
            capture_automation_cursor_and_subscribe(&runtime.db, &runtime.realtime);
        let mut captured_cursor = captured_cursor_opt.expect("initial cursor");
        let baseline_seq = captured_cursor;
        let mut completed_by_seq = HashMap::new();

        runtime
            .db
            .with_conn(|conn| {
                let tx = conn.unchecked_transaction()?;
                for i in 0..55 {
                    let event_type = if i == 54 {
                        "session.finished"
                    } else {
                        "noop.event"
                    };
                    let _ = af_desk_db::write::append_event_on_conn(
                        &tx,
                        None,
                        event_type,
                        &json!({ "projectId": pid }),
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .expect("seed 55 events across >50 batches of size 1");

        let head_after_seed = runtime.db.head_seq().expect("head after seed");
        assert!(head_after_seed >= baseline_seq + 55);

        runtime.db.set_estop(true).expect("enable estop");
        let (dispatched_deferred, was_deferred) = replay_automation_events_from_cursor_with_batch(
            &runtime,
            &mut captured_cursor,
            &mut completed_by_seq,
            1,
        )
        .await
        .expect("replay while estopped");
        assert_eq!(dispatched_deferred, 0);
        assert!(was_deferred);
        assert!(
            captured_cursor < head_after_seed,
            "cursor must not skip past deferred event (cursor={captured_cursor}, head={head_after_seed})"
        );

        runtime.db.set_estop(false).expect("clear estop");
        let head_before_resume = runtime.db.head_seq().expect("head before resume");
        let (dispatched_ok, still_deferred) = replay_automation_events_from_cursor_with_batch(
            &runtime,
            &mut captured_cursor,
            &mut completed_by_seq,
            1,
        )
        .await
        .expect("replay after estop cleared");
        assert_eq!(dispatched_ok, 1);
        assert!(!still_deferred);
        assert_eq!(captured_cursor, head_before_resume);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn uninitialized_cursor_skips_history_and_partial_deferral_never_reruns_succeeded_automation()
     {
        let (root, runtime, pid_a) = test_db_runtime("3381-r3-cursor");

        let auto_a = runtime
            .db
            .create_automation(&json!({
                "name": "Auto A",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "run A once",
                    "provider": "never-registered"
                },
                "target": { "type": "all" }
            }))
            .expect("create auto a");
        let auto_b = runtime
            .db
            .create_automation(&json!({
                "name": "Auto B",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "run B after unpause",
                    "provider": "never-registered"
                },
                "target": { "type": "all" }
            }))
            .expect("create auto b");

        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid_a }),
                )?;
                Ok(())
            })
            .expect("seed historical event");

        let mut uninit_cursor: Option<i64> = None;
        let mut earliest_live_seq_seen: Option<i64> = None;
        assert!(
            ensure_automation_cursor_initialized(
                &runtime,
                &mut uninit_cursor,
                &mut earliest_live_seq_seen
            )
            .await
        );
        let mut cursor = uninit_cursor.expect("initialized to head_seq");
        let mut completed_by_seq = HashMap::new();
        let (hist_replayed, hist_deferred) =
            replay_automation_events_from_cursor(&runtime, &mut cursor, &mut completed_by_seq)
                .await
                .expect("replay after late init");
        assert_eq!(hist_replayed, 0);
        assert!(!hist_deferred);
        assert_eq!(stored_run_statuses(&runtime, &auto_a.id).len(), 0);
        assert_eq!(stored_run_statuses(&runtime, &auto_b.id).len(), 0);

        let before_ev_seq = cursor;
        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid_a }),
                )?;
                Ok(())
            })
            .expect("seed live event");
        let ev_seq = runtime.db.head_seq().expect("ev seq");
        assert!(ev_seq > before_ev_seq);

        runtime
            .db
            .update_automation(&auto_b.id, &json!({ "enabled": true, "guards": {} }))
            .expect("keep auto_b enabled");
        let mut partial_completed: HashMap<i64, HashSet<String>> = HashMap::new();
        partial_completed
            .entry(ev_seq)
            .or_default()
            .insert(auto_a.id.clone());

        let (dispatched_first, deferred_first) =
            replay_automation_events_from_cursor(&runtime, &mut cursor, &mut partial_completed)
                .await
                .expect("replay with A already completed");
        assert!(!deferred_first);
        assert_eq!(dispatched_first, 1);
        assert_eq!(stored_run_statuses(&runtime, &auto_a.id).len(), 0);
        assert_eq!(stored_run_statuses(&runtime, &auto_b.id).len(), 1);
        assert!(!partial_completed.contains_key(&ev_seq));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn uninitialized_cursor_recovery_on_live_event_preserves_live_event_without_replaying_history()
     {
        let (root, runtime, pid) = test_db_runtime("3508b-m2-live-recovery");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Recovery Live Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "process live event only",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid, "phase": "history" }),
                )?;
                Ok(())
            })
            .expect("seed pre-startup historical event");
        let pre_startup_head = runtime.db.head_seq().expect("pre-startup head");

        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid, "phase": "live-1" }),
                )?;
                Ok(())
            })
            .expect("seed first live event");
        let live_seq_1 = runtime.db.head_seq().expect("live seq 1");
        assert!(live_seq_1 > pre_startup_head);

        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid, "phase": "live-2" }),
                )?;
                Ok(())
            })
            .expect("seed second live event");
        let live_seq_2 = runtime.db.head_seq().expect("live seq 2");
        assert!(live_seq_2 > live_seq_1);

        let mut last_event_seq: Option<i64> = None;
        let mut earliest_live_seq_seen: Option<i64> = None;
        record_uninitialized_live_event_seq(
            &last_event_seq,
            &mut earliest_live_seq_seen,
            live_seq_1,
        );
        record_uninitialized_live_event_seq(
            &last_event_seq,
            &mut earliest_live_seq_seen,
            live_seq_2,
        );
        assert_eq!(earliest_live_seq_seen, Some(live_seq_1));

        assert!(
            ensure_automation_cursor_initialized(
                &runtime,
                &mut last_event_seq,
                &mut earliest_live_seq_seen
            )
            .await
        );
        assert_eq!(earliest_live_seq_seen, None);
        let mut cursor = last_event_seq.expect("initialized cursor");
        assert_eq!(cursor, live_seq_1.saturating_sub(1));

        let mut completed_by_seq = HashMap::new();
        let (replayed, deferred) =
            replay_automation_events_from_cursor(&runtime, &mut cursor, &mut completed_by_seq)
                .await
                .expect("replay after live recovery");
        assert!(!deferred);
        assert_eq!(replayed, 2);
        assert_eq!(cursor, live_seq_2);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn timer_recovery_drains_buffered_live_event_before_initializing_cursor() {
        let (root, runtime, pid) = test_db_runtime("3508b-r2-m2-drain");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Drain Recovery Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "process buffered live event",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid, "phase": "history" }),
                )?;
                Ok(())
            })
            .expect("seed historical event");
        let pre_startup_head = runtime.db.head_seq().expect("pre-startup head");

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery = AutomationRecoveryState::new(None);

        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid, "phase": "live-buffered" }),
                )?;
                Ok(())
            })
            .expect("seed live event");
        let live_seq = runtime.db.head_seq().expect("live seq");
        assert!(live_seq > pre_startup_head);
        runtime.realtime.publish_event(
            live_seq,
            "session.finished",
            None,
            None,
            json!({ "projectId": pid, "phase": "live-buffered" }),
        );

        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert_eq!(recovery.last_event_seq, Some(live_seq));
        assert!(!recovery.needs_replay);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 1);

        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn non_persisted_zero_seq_partial_deferral_does_not_pollute_completed_by_seq() {
        let (root, runtime, pid) = test_db_runtime("3508b-r2-zero-seq");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Zero Seq Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "run zero seq",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let mut last_seq = 10_i64;
        let mut completed_by_seq: HashMap<i64, HashSet<String>> = HashMap::new();
        completed_by_seq
            .entry(5)
            .or_default()
            .insert("stale-auto".to_string());

        runtime.db.set_estop(true).expect("enable estop");
        let deferred = dispatch_live_automation_event(
            &runtime,
            crate::event_hub::RealtimeEvent {
                seq: 0,
                event_type: "session.finished".to_string(),
                bot_id: None,
                session_id: None,
                payload: json!({ "projectId": pid }),
            },
            &mut last_seq,
            &mut completed_by_seq,
        )
        .await;
        assert!(deferred);
        assert!(!completed_by_seq.contains_key(&0));
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 0);

        runtime.db.set_estop(false).expect("clear estop");
        let deferred_second = dispatch_live_automation_event(
            &runtime,
            crate::event_hub::RealtimeEvent {
                seq: 0,
                event_type: "session.finished".to_string(),
                bot_id: None,
                session_id: None,
                payload: json!({ "projectId": pid }),
            },
            &mut last_seq,
            &mut completed_by_seq,
        )
        .await;
        assert!(!deferred_second);
        assert!(!completed_by_seq.contains_key(&0));
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 1);

        let deferred_persisted = dispatch_live_automation_event(
            &runtime,
            crate::event_hub::RealtimeEvent {
                seq: 11,
                event_type: "session.finished".to_string(),
                bot_id: None,
                session_id: None,
                payload: json!({ "projectId": pid }),
            },
            &mut last_seq,
            &mut completed_by_seq,
        )
        .await;
        assert!(!deferred_persisted);
        assert_eq!(last_seq, 11);
        assert!(!completed_by_seq.contains_key(&5));
        assert!(completed_by_seq.is_empty());
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn deferred_event_replay_does_not_block_timer_scheduled_automation_for_other_project() {
        let (root, runtime, pid_a) = test_db_runtime("3508b-r3-m2-timer");
        let repo_b = root.join("repo-b");
        std::fs::create_dir_all(repo_b.join(".git")).expect("mkdir git b");
        let (proj_b, _) = runtime
            .db
            .create_project(&json!({
                "name": "ProjB",
                "path": repo_b.display().to_string()
            }))
            .expect("create project b");

        let auto_a = runtime
            .db
            .create_automation(&json!({
                "name": "Deferred Event A",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "defer me",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid_a }
            }))
            .expect("create auto a");
        let auto_b = runtime
            .db
            .create_automation(&json!({
                "name": "Scheduled B",
                "enabled": true,
                "trigger": { "type": "cron", "expression": "* * * * *", "timezone": "UTC" },
                "action": {
                    "type": "start_session",
                    "prompt": "must still run",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": proj_b.id }
            }))
            .expect("create auto b");

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch(&format!(
                    "CREATE TRIGGER defer_auto_a \
                     BEFORE INSERT ON automation_runs \
                     WHEN NEW.automation_id = '{}' \
                     BEGIN SELECT RAISE(ABORT, 'forced_defer_a'); END;",
                    auto_a.id
                ))
                .map_err(Into::into)
            })
            .expect("install defer trigger");

        let mut recovery = AutomationRecoveryState::new(Some(runtime.db.head_seq().expect("head")));
        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid_a }),
                )?;
                Ok(())
            })
            .expect("seed deferred event for A");

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let power_gate = Arc::new(PowerGate::from_provider(FakePowerStateProvider::new(
            false, true, 1,
        )));
        let t0 = Utc
            .with_ymd_and_hms(2026, 12, 7, 10, 0, 0)
            .unwrap()
            .timestamp_millis();
        let mut sched_state = AutomationSchedulerState::new(t0 - 10_000);
        run_automation_timer_tick(
            &runtime,
            &power_gate,
            &mut sched_state,
            &mut event_rx,
            &mut events_open,
            &mut recovery,
            t0 + 5_000,
        )
        .await;

        assert!(recovery.needs_replay);
        assert_eq!(stored_run_statuses(&runtime, &auto_a.id).len(), 0);
        assert_eq!(stored_run_statuses(&runtime, &auto_b.id).len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn pending_non_persisted_caps_fifo_and_preserves_partial_deferral_state() {
        let (root, runtime, pid) = test_db_runtime("3508b-r3-m3-pending");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Pending Non-Persisted Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "non-persisted",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");
        let auto_second = runtime
            .db
            .create_automation(&json!({
                "name": "Pending Non-Persisted Auto 2",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "non-persisted 2",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto 2");

        let mut queue = VecDeque::new();
        for i in 0..(MAX_PENDING_NON_PERSISTED + 10) {
            enqueue_pending_non_persisted(
                &mut queue,
                crate::event_hub::RealtimeEvent {
                    seq: 0,
                    event_type: "session.finished".to_string(),
                    bot_id: None,
                    session_id: None,
                    payload: json!({ "idx": i }),
                },
                HashSet::new(),
            );
        }
        assert_eq!(queue.len(), MAX_PENDING_NON_PERSISTED);
        assert_eq!(
            queue
                .front()
                .and_then(|(ev, _)| ev.payload.get("idx"))
                .and_then(Value::as_u64),
            Some(10)
        );
        assert_eq!(
            queue
                .back()
                .and_then(|(ev, _)| ev.payload.get("idx"))
                .and_then(Value::as_u64),
            Some((MAX_PENDING_NON_PERSISTED + 9) as u64)
        );

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery = AutomationRecoveryState::new(Some(runtime.db.head_seq().expect("head")));
        let mut partial_completed = HashSet::new();
        partial_completed.insert(auto.id.clone());
        enqueue_pending_non_persisted(
            &mut recovery.pending_non_persisted,
            crate::event_hub::RealtimeEvent {
                seq: 0,
                event_type: "session.finished".to_string(),
                bot_id: None,
                session_id: None,
                payload: json!({ "projectId": pid }),
            },
            partial_completed,
        );
        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch(&format!(
                    "CREATE TRIGGER defer_auto_second \
                     BEFORE INSERT ON automation_runs \
                     WHEN NEW.automation_id = '{}' \
                     BEGIN SELECT RAISE(ABORT, 'defer_second'); END;",
                    auto_second.id
                ))
                .map_err(Into::into)
            })
            .expect("install defer trigger");

        recovery.needs_replay = false;
        assert!(
            !recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert_eq!(recovery.pending_non_persisted.len(), 1);
        assert!(
            recovery
                .pending_non_persisted
                .front()
                .expect("still queued")
                .1
                .contains(&auto.id)
        );
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 0);
        assert_eq!(stored_run_statuses(&runtime, &auto_second.id).len(), 0);

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch("DROP TRIGGER defer_auto_second;")
                    .map_err(Into::into)
            })
            .expect("drop defer trigger");
        recovery.needs_replay = false;
        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert!(recovery.pending_non_persisted.is_empty());
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 0);
        assert_eq!(stored_run_statuses(&runtime, &auto_second.id).len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn uninitialized_recovery_head_seq_before_drain_and_lagged_boundary_never_drop_events() {
        let (root, runtime, pid) = test_db_runtime("3508b-r3-m1-lag");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Lag Boundary Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "process lagged live events",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery = AutomationRecoveryState::new(None);

        let baseline = runtime.db.head_seq().expect("baseline");
        let mut seeded_seqs = Vec::new();
        for i in 0..3 {
            runtime
                .db
                .with_conn(|conn| {
                    let _ = af_desk_db::write::append_event_on_conn(
                        conn,
                        None,
                        "session.finished",
                        &json!({ "projectId": pid, "n": i }),
                    )?;
                    Ok(())
                })
                .expect("seed live event");
            let seq = runtime.db.head_seq().expect("seq");
            seeded_seqs.push(seq);
            runtime.realtime.publish_event(
                seq,
                "session.finished",
                None,
                None,
                json!({ "projectId": pid, "n": i }),
            );
        }
        assert!(seeded_seqs[0] > baseline);
        record_uninitialized_live_event_seq(
            &recovery.last_event_seq,
            &mut recovery.earliest_live_seq_seen,
            seeded_seqs[0],
        );
        for pad in 0..1024 {
            runtime.realtime.publish_event(
                seeded_seqs[2] + 1 + pad,
                "noop.lag",
                None,
                None,
                json!({}),
            );
        }

        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert_eq!(recovery.last_event_seq, Some(seeded_seqs[2]));
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 3);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn live_non_persisted_event_retained_and_delivered_after_recovery_failure() {
        let (root, runtime, pid) = test_db_runtime("3508b-r4-m1-zero-retain");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Retain Live Zero Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "retain live zero seq",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery = AutomationRecoveryState::new(Some(runtime.db.head_seq().expect("head")));

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch(&format!(
                    "CREATE TRIGGER defer_live_zero \
                     BEFORE INSERT ON automation_runs \
                     WHEN NEW.automation_id = '{}' \
                     BEGIN SELECT RAISE(ABORT, 'defer_live_zero'); END;",
                    auto.id
                ))
                .map_err(Into::into)
            })
            .expect("install defer trigger");

        runtime
            .db
            .with_conn(|conn| {
                let _ = af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "session.finished",
                    &json!({ "projectId": pid, "phase": "persisted-before-zero" }),
                )?;
                Ok(())
            })
            .expect("seed persisted event");

        process_live_automation_event(
            &runtime,
            &mut event_rx,
            &mut events_open,
            &mut recovery,
            crate::event_hub::RealtimeEvent {
                seq: 0,
                event_type: "session.finished".to_string(),
                bot_id: None,
                session_id: None,
                payload: json!({ "projectId": pid, "tag": "live-zero" }),
            },
        )
        .await;

        assert!(recovery.needs_replay);
        assert_eq!(recovery.pending_non_persisted.len(), 1);
        assert_eq!(
            recovery
                .pending_non_persisted
                .front()
                .and_then(|(ev, _)| ev.payload.get("tag"))
                .and_then(Value::as_str),
            Some("live-zero")
        );
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 0);

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch("DROP TRIGGER defer_live_zero;")
                    .map_err(Into::into)
            })
            .expect("drop defer trigger");

        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert!(recovery.pending_non_persisted.is_empty());
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn pre_init_lagged_before_first_event_recovers_missed_persisted_events() {
        let (root, runtime, pid) = test_db_runtime("3508b-r4-m2-pre-init-lag");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Pre-Init Lag Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "recover missed persisted events",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let history_ts = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let subscribed_at_ts = chrono::Utc::now().to_rfc3339();
        runtime
            .db
            .with_conn(|conn| {
                for i in 0..2 {
                    let payload = json!({ "projectId": pid, "phase": "history", "n": i }).to_string();
                    conn.execute(
                        "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'session.finished', ?1, ?2)",
                        [payload.as_str(), history_ts.as_str()],
                    )?;
                }
                Ok(())
            })
            .expect("seed pre-subscription history");

        let mut event_rx = runtime.realtime.subscribe();
        let mut tick_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery =
            AutomationRecoveryState::new_with_subscribed_at(None, subscribed_at_ts.clone());
        let mut tick_recovery =
            AutomationRecoveryState::new_with_subscribed_at(None, subscribed_at_ts);

        let mut seeded_seqs = Vec::new();
        for i in 0..3 {
            runtime
                .db
                .with_conn(|conn| {
                    let _ = af_desk_db::write::append_event_on_conn(
                        conn,
                        None,
                        "session.finished",
                        &json!({ "projectId": pid, "n": i }),
                    )?;
                    Ok(())
                })
                .expect("seed persisted event");
            let seq = runtime.db.head_seq().expect("seq");
            seeded_seqs.push(seq);
            runtime.realtime.publish_event(
                seq,
                "session.finished",
                None,
                None,
                json!({ "projectId": pid, "n": i }),
            );
        }
        for pad in 0..1024 {
            runtime.realtime.publish_event(
                seeded_seqs[2] + 1 + pad,
                "noop.lag",
                None,
                None,
                json!({}),
            );
        }

        assert!(matches!(
            event_rx.recv().await,
            Err(broadcast::error::RecvError::Lagged(_))
        ));
        assert!(
            handle_automation_event_lag(&runtime, &mut event_rx, &mut events_open, &mut recovery)
                .await
        );
        assert_eq!(recovery.last_event_seq, Some(seeded_seqs[2]));
        assert!(!recovery.saw_uninitialized_lag);
        assert_eq!(recovery.earliest_live_seq_seen, None);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 3);

        let mut tick_events_open = true;
        let expected_tick_head = runtime.db.head_seq().expect("tick head");
        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut tick_rx,
                &mut tick_events_open,
                &mut tick_recovery,
            )
            .await
        );
        assert_eq!(tick_recovery.last_event_seq, Some(expected_tick_head));
        assert!(!tick_recovery.saw_uninitialized_lag);
        assert_eq!(tick_recovery.earliest_live_seq_seen, None);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 6);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn pre_init_lag_preserves_flag_across_head_seq_failure_and_recovers_after_floor() {
        let (root, runtime, pid) = test_db_runtime("3508b-r5-m1-retry-lag");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Retry Lag Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "recover after db error",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let history_ts = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let subscribed_at_ts = chrono::Utc::now().to_rfc3339();
        runtime
            .db
            .with_conn(|conn| {
                let payload = json!({ "projectId": pid, "phase": "history" }).to_string();
                conn.execute(
                    "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'session.finished', ?1, ?2)",
                    [payload.as_str(), history_ts.as_str()],
                )?;
                Ok(())
            })
            .expect("seed pre-subscription history");

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery = AutomationRecoveryState::new_with_subscribed_at(None, subscribed_at_ts);

        let mut seeded_seqs = Vec::new();
        for i in 0..2 {
            runtime
                .db
                .with_conn(|conn| {
                    let _ = af_desk_db::write::append_event_on_conn(
                        conn,
                        None,
                        "session.finished",
                        &json!({ "projectId": pid, "n": i }),
                    )?;
                    Ok(())
                })
                .expect("seed persisted event");
            let seq = runtime.db.head_seq().expect("seq");
            seeded_seqs.push(seq);
            runtime.realtime.publish_event(
                seq,
                "session.finished",
                None,
                None,
                json!({ "projectId": pid, "n": i }),
            );
        }
        for pad in 0..1024 {
            runtime.realtime.publish_event(
                seeded_seqs[1] + 1 + pad,
                "noop.lag",
                None,
                None,
                json!({}),
            );
        }

        assert!(matches!(
            event_rx.recv().await,
            Err(broadcast::error::RecvError::Lagged(_))
        ));

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch("ALTER TABLE events RENAME TO events_hidden;")
                    .map_err(Into::into)
            })
            .expect("hide events table");

        assert!(
            !handle_automation_event_lag(&runtime, &mut event_rx, &mut events_open, &mut recovery)
                .await
        );
        assert!(recovery.saw_uninitialized_lag);
        assert_eq!(recovery.last_event_seq, None);
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 0);

        runtime
            .db
            .with_conn(|conn| {
                conn.execute_batch("ALTER TABLE events_hidden RENAME TO events;")
                    .map_err(Into::into)
            })
            .expect("restore events table");

        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert!(!recovery.saw_uninitialized_lag);
        assert_eq!(recovery.earliest_live_seq_seen, None);
        assert_eq!(recovery.last_event_seq, Some(seeded_seqs[1]));
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn pre_init_lag_recovers_out_of_order_ts_event_inserted_after_post_sub_event() {
        let (root, runtime, pid) = test_db_runtime("3508b-r6-m1-ooo-lag");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Out-of-Order Lag Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "recover out-of-order event",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let old_ts = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let racing_ts = (chrono::Utc::now() - chrono::Duration::seconds(5)).to_rfc3339();
        let subscribed_at_ts =
            (chrono::Utc::now() + chrono::Duration::milliseconds(10)).to_rfc3339();
        let post_ts = (chrono::Utc::now() + chrono::Duration::seconds(1)).to_rfc3339();

        let (seq_history, seq_post, seq_racing) = runtime
            .db
            .with_conn(|conn| {
                let p1 = json!({ "projectId": pid, "phase": "history" }).to_string();
                conn.execute(
                    "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'session.finished', ?1, ?2)",
                    [p1.as_str(), old_ts.as_str()],
                )?;
                let s1 = conn.last_insert_rowid();

                let p2 = json!({ "projectId": pid, "phase": "post" }).to_string();
                conn.execute(
                    "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'session.finished', ?1, ?2)",
                    [p2.as_str(), post_ts.as_str()],
                )?;
                let s2 = conn.last_insert_rowid();

                let p3 = json!({ "projectId": pid, "phase": "racing" }).to_string();
                conn.execute(
                    "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'session.finished', ?1, ?2)",
                    [p3.as_str(), racing_ts.as_str()],
                )?;
                let s3 = conn.last_insert_rowid();
                Ok((s1, s2, s3))
            })
            .expect("seed out-of-order events");
        assert!(seq_history < seq_post && seq_post < seq_racing);

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery = AutomationRecoveryState::new_with_subscribed_at(None, subscribed_at_ts);

        for pad in 0..1024 {
            runtime
                .realtime
                .publish_event(seq_racing + 1 + pad, "noop.lag", None, None, json!({}));
        }

        assert!(matches!(
            event_rx.recv().await,
            Err(broadcast::error::RecvError::Lagged(_))
        ));
        assert!(
            handle_automation_event_lag(&runtime, &mut event_rx, &mut events_open, &mut recovery)
                .await
        );
        assert_eq!(recovery.last_event_seq, Some(seq_racing));
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn non_lag_recovery_preserves_earliest_live_event_with_ts_before_subscribe() {
        let (root, runtime, pid) = test_db_runtime("3508b-r6-m1-ooo-live");
        let auto = runtime
            .db
            .create_automation(&json!({
                "name": "Out-of-Order Live Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.finished" },
                "action": {
                    "type": "start_session",
                    "prompt": "do not skip racing live event",
                    "provider": "never-registered"
                },
                "target": { "type": "project", "projectId": pid }
            }))
            .expect("create auto");

        let old_ts = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let racing_ts = (chrono::Utc::now() - chrono::Duration::seconds(5)).to_rfc3339();
        let subscribed_at_ts = (chrono::Utc::now() - chrono::Duration::seconds(1)).to_rfc3339();

        let (seq_history, seq_racing) = runtime
            .db
            .with_conn(|conn| {
                let p1 = json!({ "projectId": pid, "phase": "history" }).to_string();
                conn.execute(
                    "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'session.finished', ?1, ?2)",
                    [p1.as_str(), old_ts.as_str()],
                )?;
                let s1 = conn.last_insert_rowid();

                let p2 = json!({ "projectId": pid, "phase": "racing" }).to_string();
                conn.execute(
                    "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'session.finished', ?1, ?2)",
                    [p2.as_str(), racing_ts.as_str()],
                )?;
                let s2 = conn.last_insert_rowid();
                Ok((s1, s2))
            })
            .expect("seed racing live event");
        assert!(seq_history < seq_racing);

        let mut event_rx = runtime.realtime.subscribe();
        let mut events_open = true;
        let mut recovery = AutomationRecoveryState::new_with_subscribed_at(None, subscribed_at_ts);
        record_uninitialized_live_event_seq(
            &recovery.last_event_seq,
            &mut recovery.earliest_live_seq_seen,
            seq_racing,
        );

        assert!(
            recover_automation_cursor_after_drain(
                &runtime,
                &mut event_rx,
                &mut events_open,
                &mut recovery,
            )
            .await
        );
        assert_eq!(recovery.last_event_seq, Some(seq_racing));
        assert_eq!(stored_run_statuses(&runtime, &auto.id).len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn automation_timezone_rule_defaults_local_and_preserves_legacy_version() {
        let (root, runtime, _pid) = test_db_runtime("auto-tz-rule");
        let db = &runtime.db;
        let created = db
            .create_automation(&json!({
                "name": "콜카타 아침 점검",
                "enabled": false,
                "trigger": {
                    "type": "cron",
                    "expression": "0 9 * * *",
                    "timezone": "Asia/Kolkata"
                },
                "action": { "type": "message-pm", "prompt": "hi" },
                "target": { "mode": "global" },
                "guards": {}
            }))
            .expect("create cron automation");
        assert_eq!(created.trigger["timezoneRule"], "local");
        assert_eq!(
            schedule_version_for_automation(&created, Some("Asia/Kolkata")),
            "v1|0 9 * * *|Asia/Kolkata|0|local"
        );

        let updated = db
            .update_automation(
                &created.id,
                &json!({
                    "trigger": {
                        "type": "cron",
                        "expression": "30 9 * * *",
                        "timezone": "Asia/Kolkata"
                    }
                }),
            )
            .expect("preserve rule on trigger edit");
        assert_eq!(updated.trigger["timezoneRule"], "local");

        let legacy_auto = db
            .create_automation(&json!({
                "name": "기존 규칙 점검",
                "enabled": false,
                "trigger": {
                    "type": "cron",
                    "expression": "0 9 * * *",
                    "timezone": "America/New_York",
                    "timezoneRule": "legacy"
                },
                "action": { "type": "message-pm", "prompt": "hi" },
                "target": { "mode": "global" },
                "guards": {}
            }))
            .expect("create legacy cron automation");
        assert_eq!(
            schedule_version_for_automation(&legacy_auto, Some("America/New_York")),
            "v1|0 9 * * *|America/New_York|0"
        );

        let summer_ms = chrono::DateTime::parse_from_rfc3339("2026-07-15T13:00:00Z")
            .unwrap()
            .timestamp_millis();
        let local_ctx = build_default_template_context_with_rule(
            Some("proj"),
            Some("America/New_York"),
            summer_ms,
            true,
        );
        let legacy_ctx = build_default_template_context_with_rule(
            Some("proj"),
            Some("America/New_York"),
            summer_ms,
            false,
        );
        assert_eq!(local_ctx["time"], "09:00");
        assert_eq!(legacy_ctx["time"], "08:00");

        let _ = std::fs::remove_dir_all(&root);
    }
}
