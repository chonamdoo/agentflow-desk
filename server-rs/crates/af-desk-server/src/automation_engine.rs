#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::write::{AutomationRunSpec, now_millis};
use af_desk_db::write_sessions::TurnEffortPatch;
use af_desk_db::{AutomationRecord, AutomationRunRecord, DbError, DeskDb};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::power_gate::PowerGate;
use crate::routes_batch3::Batch3State;
use crate::schedule::{ParsedCron, resolve_timezone_offset};
use crate::session_runner::{SpawnTurnParams, cancel_active_turn, spawn_session_turn};

const AUTOMATION_SCHEDULER_TICK_SECS: u64 = 15;
const RUN_WATCHER_TIMEOUT_SECS: u64 = 600;

#[derive(Clone)]
pub struct AutomationRuntime {
    pub db: Arc<DeskDb>,
    pub state: Arc<Batch3State>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct AutomationSchedulerState {
    pub last_checked_ms: i64,
}
impl AutomationSchedulerState {
    pub fn new(now_ms: i64) -> Self {
        Self {
            last_checked_ms: now_ms,
        }
    }
}

pub enum AutomationExecuteError {
    Paused,
    Conflict(Vec<Value>),
    Db(DbError),
}
impl From<DbError> for AutomationExecuteError {
    fn from(value: DbError) -> Self {
        Self::Db(value)
    }
}

struct RunDispatchOpts<'a> {
    triggered_by: &'a str,
    trigger_context: Option<&'a Value>,
    slot_work_key: Option<&'a str>,
    force_when_paused: bool,
    check_overlap: bool,
}

struct ReadyTurn {
    run: AutomationRunRecord,
    session: af_desk_db::SessionRecord,
    thread_id: String,
    turn_id: String,
    prompt: String,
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

pub fn jstr<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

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

pub fn is_valid_work_key(wk: &str) -> bool {
    wk.len() <= 200
        && wk.split_once(':').is_some_and(|(p, r)| {
            !r.trim().is_empty()
                && p.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
        })
}

pub fn default_guards_value(overrides: Option<&Value>) -> Value {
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
            out
        }
        "event" => {
            let mut out = json!({ "type": "event", "event": jstr(trigger, "event").unwrap_or("session.finished") });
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

pub fn automation_to_list_item(
    db: &DeskDb,
    auto: &AutomationRecord,
    last_run: Option<&AutomationRunRecord>,
) -> Value {
    let source = match auto.source.as_str() {
        "builtin" | "global_file" | "project_file" | "database" => auto.source.as_str(),
        _ => "database",
    };
    let created_by = auto
        .created_by
        .as_deref()
        .or_else(|| (auto.source == "imported").then_some("import"));
    let target = match jstr(&auto.target, "projectId") {
        Some(pid) => json!({ "type": "project", "projectId": pid }),
        None => json!({ "type": "all_projects" }),
    };
    let states: Vec<Value> = jstr(&target, "projectId")
        .map(|pid| {
            let paused = db.is_automation_paused(&auto.id, Some(pid)).unwrap_or(false);
            json!({ "projectId": pid, "enabled": auto.enabled && !paused, "enabledOverride": Value::Null, "paused": paused, "nextRunAt": Value::Null, "skipNextAt": Value::Null })
        })
        .into_iter()
        .collect();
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
    json!({ "automation": auto_json, "states": states, "lastRun": last_run.map(run_to_contract), "path": Value::Null, "readOnly": false })
}

pub fn build_automation_list_response(db: &DeskDb) -> Result<(usize, Vec<Value>), DbError> {
    let list = db.list_automations()?;
    let runs = db.list_scheduled_runs(200)?;
    let mut latest: BTreeMap<String, &AutomationRunRecord> = BTreeMap::new();
    for r in &runs {
        latest.entry(r.automation_id.clone()).or_insert(r);
    }
    let mut active = 0usize;
    let mut items = Vec::with_capacity(list.len());
    for auto in &list {
        if auto.enabled && !db.is_automation_paused(&auto.id, jstr(&auto.target, "projectId"))? {
            active += 1;
        }
        items.push(automation_to_list_item(
            db,
            auto,
            latest.get(&auto.id).copied(),
        ));
    }
    Ok((active, items))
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

fn resolve_effective_project_id(
    db: &DeskDb,
    auto: &AutomationRecord,
    explicit: Option<&str>,
) -> Option<String> {
    explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| jstr(&auto.target, "projectId"))
        .map(ToString::to_string)
        .or_else(|| {
            db.list_projects(false)
                .ok()
                .and_then(|l| l.into_iter().next().map(|p| p.id))
        })
}

fn resolve_template_value(ctx: &Value, path: &str) -> Option<String> {
    let val = ctx
        .get(path)
        .or_else(|| path.split('.').try_fold(ctx, |c, s| c.get(s)))?;
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(arr) => Some(
            arr.iter()
                .filter_map(|i| i.as_str().or_else(|| i.get("name").and_then(Value::as_str)))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Value::Object(_) => Some(val.to_string()),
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

fn build_automation_prompt(auto: &AutomationRecord, trigger_context: Option<&Value>) -> String {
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
    let Some(ctx) = trigger_context.filter(|c| !c.is_null()) else {
        return base.to_string();
    };
    let rendered = render_template_placeholders(base, ctx);
    let s = serde_json::to_string(ctx).unwrap_or_default();
    if s.is_empty() || s == "{}" {
        rendered
    } else {
        format!("{rendered}\n\nTrigger context: {s}")
    }
}

fn resolve_automation_provider(auto: &AutomationRecord) -> String {
    jstr(&auto.action, "provider")
        .unwrap_or("claude")
        .to_string()
}

pub async fn execute_manual_automation_run(
    runtime: &AutomationRuntime,
    automation_id: &str,
    project_id: Option<&str>,
    conflict: Option<&Value>,
    force_flag: bool,
    context: Option<&Value>,
) -> Result<ManualRunOutcome, AutomationExecuteError> {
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
            let (run, session_id, behind) = run_db_err(&runtime.db, move |db| {
                let auto = db.get_automation(&aid)?;
                let eff = resolve_effective_project_id(db, &auto, pid_opt.as_deref());
                let wk = normalize_work_key(auto.work_key.as_deref(), &auto.id);
                let behind: Vec<String> = db.find_active_automation_runs(&auto.id, &wk, eff.as_deref())?.into_iter().map(|r| r.id).collect();
                let mut si = json!({ "title": format!("[자동화] {}", auto.name), "provider": resolve_automation_provider(&auto), "autonomy": auto.approved_autonomy.as_deref().unwrap_or("supervised"), "status": "queued" });
                if let Some(ref pid) = eff {
                    si["projectId"] = json!(pid);
                }
                let (sess, _) = db.create_session(&si)?;
                let run = db.create_automation_run_with_details(run_spec(&auto.id, eff.as_deref(), "manual", "queued", Some(&sess.id), None, None))?;
                Ok((run, sess.id, behind))
            })
            .await?;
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
    let check_overlap = !(force_flag || resolution == Some("force"));
    let run = execute_automation_run_inner(
        runtime,
        automation_id,
        project_id,
        RunDispatchOpts {
            triggered_by: "manual",
            trigger_context: context,
            slot_work_key: None,
            force_when_paused: force_flag,
            check_overlap,
        },
    )
    .await?;
    Ok(ManualRunOutcome::Started(run))
}

pub async fn execute_automation_run(
    runtime: &AutomationRuntime,
    automation_id: &str,
    project_id: Option<&str>,
    triggered_by: &str,
    trigger_context: Option<&Value>,
    slot_work_key: Option<&str>,
    force_when_paused: bool,
) -> Result<AutomationRunRecord, AutomationExecuteError> {
    execute_automation_run_inner(
        runtime,
        automation_id,
        project_id,
        RunDispatchOpts {
            triggered_by,
            trigger_context,
            slot_work_key,
            force_when_paused,
            check_overlap: false,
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
    let (aid, pid_opt, trig, ctx_clone, wk_clone) = (
        automation_id.to_string(),
        project_id.map(ToString::to_string),
        opts.triggered_by.to_string(),
        opts.trigger_context.cloned(),
        opts.slot_work_key.map(ToString::to_string),
    );
    let (force_when_paused, check_overlap) = (opts.force_when_paused, opts.check_overlap);
    let prepared = tokio::task::spawn_blocking(move || {
        let auto = db.get_automation(&aid)?;
        let eff_pid = resolve_effective_project_id(&db, &auto, pid_opt.as_deref());
        if !force_when_paused && db.is_automation_paused(&auto.id, eff_pid.as_deref())? {
            return Err(AutomationExecuteError::Paused);
        }
        let rendered_wk = wk_clone.clone().or_else(|| {
            ctx_clone.as_ref().zip(auto.work_key.as_deref()).and_then(|(ctx, raw)| {
                raw.contains("{{").then(|| render_template_placeholders(raw, ctx))
            })
        });
        let wk = normalize_work_key(auto.work_key.as_deref(), &auto.id);
        if check_overlap {
            let active = db.find_active_automation_runs(&auto.id, &wk, eff_pid.as_deref())?;
            if !active.is_empty() {
                return Err(AutomationExecuteError::Conflict(active.iter().map(run_to_work_summary).collect()));
            }
        } else if trig == "cron"
            && jstr(&auto.guards, "overlapPolicy").unwrap_or("skip-if-running") != "run-anyway"
            && !db.find_active_automation_runs(&auto.id, &wk, eff_pid.as_deref())?.is_empty()
        {
            let skipped = db.create_automation_run_with_details(run_spec(&auto.id, eff_pid.as_deref(), &trig, "skipped", None, Some("overlap"), rendered_wk.as_deref()))?;
            return Ok(Err(skipped));
        }
        let mut session_input = json!({ "title": format!("[자동화] {}", auto.name), "provider": resolve_automation_provider(&auto), "autonomy": auto.approved_autonomy.as_deref().unwrap_or("supervised") });
        if let Some(ref pid) = eff_pid {
            session_input["projectId"] = json!(pid);
        }
        let (session, _) = db.create_session(&session_input)?;
        let run = db.create_automation_run_with_details(run_spec(&auto.id, eff_pid.as_deref(), &trig, "running", Some(&session.id), None, rendered_wk.as_deref()))?;
        let prompt = build_automation_prompt(&auto, ctx_clone.as_ref());
        let turn_val = db.append_session_turn_with_model(&session.id, "message", &json!({ "text": prompt, "clientMessageId": format!("auto-run-{}", run.id), "backgroundTrigger": trig != "manual" }), None, &TurnEffortPatch::default())?;
        Ok(Ok(ReadyTurn {
            run,
            session: db.get_session(&session.id)?,
            thread_id: jstr(&turn_val, "threadId").unwrap_or(&session.id).to_string(),
            turn_id: jstr(&turn_val, "turnId").unwrap_or_default().to_string(),
            prompt,
        }))
    })
    .await
    .map_err(|e| bad_db("internal_error", format!("automation dispatch join failed: {e}")))??;

    let ready = match prepared {
        Err(skipped) => {
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Ok(skipped);
        }
        Ok(ready) => ready,
    };
    let (run, session_id) = (ready.run, ready.session.id.clone());
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    let mut rx = runtime.realtime.subscribe();
    let (watch_db, watch_rt, watch_rid, watch_sid) = (
        Arc::clone(&runtime.db),
        Arc::clone(&runtime.realtime),
        run.id.clone(),
        session_id,
    );

    spawn_session_turn(SpawnTurnParams {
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
    });

    tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(RUN_WATCHER_TIMEOUT_SECS);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(ev)) if ev.session_id.as_deref() == Some(watch_sid.as_str()) => {
                    let terminal =
                        match ev.event_type.as_str() {
                            "agent.turn.completed" | "turn.completed" => Some(("completed", None)),
                            "agent.turn.failed" | "turn.failed" => Some((
                                "failed",
                                Some(ev.payload.get("error").cloned().unwrap_or_else(
                                    || json!({ "message": "Automation turn failed" }),
                                )),
                            )),
                            "agent.turn.cancelled" | "turn.cancelled" => Some(("cancelled", None)),
                            _ => None,
                        };
                    if let Some((final_status, err_val)) = terminal {
                        let (rid, sid, st) = (
                            watch_rid.clone(),
                            watch_sid.clone(),
                            final_status.to_string(),
                        );
                        let _ = run_db_err(&watch_db, move |db| {
                            if let Ok(cur) = db.get_automation_run(&rid)
                                && matches!(cur.status.as_str(), "queued" | "running")
                            {
                                let _ = db.update_automation_run_state(
                                    &rid,
                                    &st,
                                    Some(&sid),
                                    err_val.as_ref(),
                                    true,
                                );
                            }
                            Ok(())
                        })
                        .await;
                        sync_db_events_and_notify(&watch_db, &watch_rt).await;
                        break;
                    }
                }
                Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(broadcast::error::RecvError::Closed)) | Err(_) => break,
            }
        }
    });
    Ok(run)
}

pub async fn cancel_automation_run_with_turn(
    runtime: Option<&AutomationRuntime>,
    db: &Arc<DeskDb>,
    run_id: &str,
) -> Result<AutomationRunRecord, DbError> {
    let rid_l = run_id.to_string();
    let existing = run_db_err(db, move |conn| conn.get_automation_run(&rid_l)).await?;
    let session_lock = runtime
        .zip(existing.session_id.as_deref())
        .map(|(rt, sid)| rt.state.session_lock(sid));
    let _guard = match session_lock.as_ref() {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };
    if let (Some(rt), Some(sid)) = (runtime, existing.session_id.as_deref()) {
        cancel_active_turn(&rt.state, sid);
        rt.realtime.pty_sessions.kill_for_session(sid).await;
    }
    let rid = run_id.to_string();
    let cancelled = run_db_err(db, move |conn| {
        let run = conn.cancel_automation_run(&rid)?;
        if let Some(sid) = run.session_id.as_deref() {
            let _ = conn.append_session_turn_with_model(
                sid,
                "stop",
                &json!({}),
                None,
                &TurnEffortPatch::default(),
            );
        }
        Ok(run)
    })
    .await?;
    if let Some(rt) = runtime {
        sync_db_events_and_notify(&rt.db, &rt.realtime).await;
    }
    Ok(cancelled)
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
    let Ok(Ok(automations)) = tokio::task::spawn_blocking(move || db_list.list_automations()).await
    else {
        return Vec::new();
    };
    let mut dispatched = Vec::new();
    for auto in automations {
        if !auto.enabled
            || !jstr(&auto.trigger, "type")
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
        let offset = resolve_timezone_offset(jstr(&auto.trigger, "timezone"), 0);
        let Some(latest_due) = parsed
            .expand_in_range(window_start, now_ms, offset, 8)
            .into_iter()
            .rfind(|ts| *ts > window_start)
        else {
            continue;
        };
        let slot_key = format!("cron:{}:{}", auto.id, latest_due / 60_000);
        let (auto_c, sk_c) = (auto.clone(), slot_key.clone());
        let Ok((paused, already, skip_next, eff_pid)) = run_db_err(&runtime.db, move |db| {
            let eff_pid = resolve_effective_project_id(db, &auto_c, None);
            if db.is_automation_paused(&auto_c.id, eff_pid.as_deref())? {
                return Ok((true, false, false, eff_pid));
            }
            if db.has_automation_run_for_work_key(&auto_c.id, &sk_c)? {
                return Ok((false, true, false, eff_pid));
            }
            Ok((
                false,
                false,
                db.consume_automation_skip_next(&auto_c.id, eff_pid.as_deref())?,
                eff_pid,
            ))
        })
        .await
        else {
            continue;
        };
        if paused || already {
            continue;
        }
        if skip_next {
            let (aid_s, pid_s, wk_s) = (auto.id.clone(), eff_pid.clone(), slot_key.clone());
            if let Ok(skipped) = run_db_err(&runtime.db, move |db| {
                db.create_automation_run_with_details(run_spec(
                    &aid_s,
                    pid_s.as_deref(),
                    "cron",
                    "skipped",
                    None,
                    Some("skip_next"),
                    Some(&wk_s),
                ))
            })
            .await
            {
                dispatched.push(skipped);
            }
            continue;
        }
        if let Ok(run) = execute_automation_run(
            runtime,
            &auto.id,
            eff_pid.as_deref(),
            "cron",
            None,
            Some(&slot_key),
            false,
        )
        .await
        {
            dispatched.push(run);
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
            "/branch|/ref|/baseRefName|/headRefName|/pull_request/base/ref|/pull_request/head/ref|/pr/baseRefName|/pr/headRefName|/pr/branch|/branches",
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

pub async fn dispatch_automation_event(
    runtime: &AutomationRuntime,
    event_type: &str,
    project_id: Option<&str>,
    payload: &Value,
) -> Vec<AutomationRunRecord> {
    if is_internal_lifecycle_event(event_type) {
        return Vec::new();
    }
    let Ok(automations) = run_db_err(&runtime.db, DeskDb::list_automations).await else {
        return Vec::new();
    };
    let mut dispatched = Vec::new();
    for auto in automations {
        if !auto.enabled
            || !jstr(&auto.trigger, "type")
                .unwrap_or("manual")
                .eq_ignore_ascii_case("event")
            || jstr(&auto.trigger, "event") != Some(event_type)
            || !matches_event_filter(&auto.trigger, payload)
        {
            continue;
        }
        let target_pid = jstr(&auto.target, "projectId");
        if let (Some(want), Some(actual)) = (target_pid, project_id)
            && want != actual
        {
            continue;
        }
        if let Ok(run) = execute_automation_run(
            runtime,
            &auto.id,
            project_id.or(target_pid),
            "event",
            Some(payload),
            None,
            false,
        )
        .await
        {
            dispatched.push(run);
        }
    }
    dispatched
}

pub fn spawn_automation_scheduler(
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    power_gate: Arc<PowerGate>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut event_rx = realtime.subscribe();
    let runtime = AutomationRuntime {
        db,
        state,
        realtime,
        data_dir,
    };
    tokio::spawn(async move {
        let mut sched_state = AutomationSchedulerState::new(now_millis());
        let mut ticker = tokio::time::interval(Duration::from_secs(AUTOMATION_SCHEDULER_TICK_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        let mut events_open = true;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() { break; }
                    let _ = run_automation_scheduler_tick(&runtime, &power_gate, &mut sched_state, now_millis()).await;
                }
                ev_res = event_rx.recv(), if events_open => {
                    if *shutdown_rx.borrow() { break; }
                    match ev_res {
                        Ok(ev) => {
                            if let Some(sid) = ev.session_id.clone()
                                && run_db_err(&runtime.db, move |db| db.is_automation_run_session(&sid)).await.unwrap_or(false)
                            {
                                continue;
                            }
                            let _ = dispatch_automation_event(&runtime, &ev.event_type, ev.payload.get("projectId").and_then(Value::as_str), &ev.payload).await;
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => events_open = false,
                    }
                }
                changed = shutdown_rx.changed() => if changed.is_err() || *shutdown_rx.borrow() { break; }
            }
        }
    });
}
