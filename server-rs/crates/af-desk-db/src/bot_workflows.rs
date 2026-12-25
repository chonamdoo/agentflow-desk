use std::fs;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params, types::Value as SqlVal, types::ValueRef};
use serde_json::{Map, Value, json};

use crate::af_delegations::{
    AF_DELEGATION_STATUS_CANCELLED, AF_DELEGATION_STATUS_DONE_VERIFIED,
    AF_DELEGATION_STATUS_FAILED, AF_DELEGATION_STATUS_NEEDS_YOU, AF_DELEGATION_STATUS_PENDING,
    AfDelegationApprovalConsume, AfDelegationRecord, AfRunSeal, CreateAfDelegationInput,
    af_delegate_payload_sha256, submit_af_delegation_on_conn,
};
use crate::bot_policy::{AutonomyLevel, DecisionEffect};
use crate::migrate::{DbError, DeskDb, ProtectedLoginDirs};
use crate::read_bots::{
    attach_workflow_delegation_progress_on_conn, get_bot_on_conn, row_to_workflow_run_json,
};
use crate::rooms::evaluate_af_delegation_policy_on_conn;
use crate::write::{append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::{
    CreateBotApprovalBoundInput, approve_bot_approval_only_on_tx, create_bot_approval_bound_on_tx,
    estop_epoch_on_conn,
};

pub mod personal;

pub const MAX_WORKFLOW_STEPS: usize = 64;
pub const MAX_WORKFLOW_SKILLS: usize = 24;
pub const MAX_TABULAR_INPUT_ROWS: usize = 10_000;
pub const MAX_TABULAR_INPUT_BYTES: usize = 4_194_304;
pub const MAX_TABULAR_OUTPUT_ROWS: usize = 50;
pub const MAX_HANDED_INPUT_BYTES: usize = 8_192;

const DEF_COLS: &str = "workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at";
const BAD_SQL: &str = "insert update delete drop create alter attach detach pragma vacuum reindex replace trigger load_extension recursive with values explain analyze begin commit rollback savepoint release join cross natural left right full inner outer union intersect except over window sqlite_master sqlite_schema";
const GOAL_KEYS: &[&str] = &[
    "goalPrompt",
    "question",
    "repoId",
    "taskSummary",
    "outputSchema",
    "approvalLabel",
];

const RESERVED_STATE_KEY_BOT_RUN_ID: &str = "botRunId";

pub(crate) fn reject_reserved_bot_run_id_in_state(
    state: &Map<String, Value>,
    err_fn: fn(&str) -> DbError,
) -> Result<(), DbError> {
    if state.contains_key(RESERVED_STATE_KEY_BOT_RUN_ID) {
        return Err(err_fn("initialState.botRunId is reserved"));
    }
    Ok(())
}

fn delegate_af_unavailable() -> DbError {
    DbError::CapabilityUnavailable {
        capability: af_protocol::capabilities::CapabilityId::BotsWorkflowHandoffSteps,
        reason: af_protocol::capabilities::CapabilityUnavailableReason::Disabled,
        message: "Coding delegation is not enabled for workflow steps".into(),
    }
}

pub(crate) fn jstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn jlen(v: &Value) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(0)
}
fn sf(c: impl Into<String>) -> (String, &'static str) {
    (c.into(), "FAILED")
}
fn bd(m: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_workflow_definition",
        message: m.into(),
    }
}
fn br(m: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_workflow_run",
        message: m.into(),
    }
}
fn nf(c: &'static str, m: String) -> DbError {
    DbError::NotFound {
        code: c,
        message: m,
    }
}
fn cf(c: &'static str, m: String) -> DbError {
    DbError::Conflict {
        code: c,
        message: m,
    }
}

fn has_row(c: &Connection, tbl: &str, col: &str, id: &str) -> Result<bool, DbError> {
    let q = format!("SELECT 1 FROM {tbl} WHERE {col}=?1 LIMIT 1");
    Ok(c.query_row(&q, [id], |r| r.get::<_, i64>(0))
        .optional()?
        .is_some())
}

pub(crate) fn check_estop(c: &Connection) -> Result<(), DbError> {
    let f: Option<String> = c
        .query_row(
            "SELECT value FROM desk_flags WHERE key='estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let estop = matches!(f.as_deref(), Some("1" | "true" | "on"));
    let stop = af_protocol::policy::StopInput {
        estop,
        ..Default::default()
    };
    if let Some(reason) = af_protocol::policy::stop_decision(&stop) {
        return Err(DbError::Forbidden {
            code: reason.as_str(),
            message: "Desk E-STOP active".into(),
        });
    }
    Ok(())
}

fn bot_info(c: &Connection, bot_id: &str) -> Result<(String, i64), DbError> {
    let b = get_bot_on_conn(c, bot_id)?;
    Ok((
        jstr(&b, "botId").into(),
        b["policyEpoch"].as_i64().unwrap_or(1).max(1),
    ))
}

pub(crate) fn effective_policy_epoch(c: &Connection, bot_epoch: i64) -> Result<i64, DbError> {
    let estop_epoch = estop_epoch_on_conn(c)?.max(0);
    Ok(bot_epoch.max(1).saturating_add(estop_epoch))
}

fn opt_str(v: Option<&Value>, l: &str, max: usize, ok0: bool) -> Result<Option<String>, DbError> {
    let Some(v) = v.filter(|x| !x.is_null()) else {
        return Ok(None);
    };
    let s = v
        .as_str()
        .map(str::trim)
        .ok_or_else(|| bd(&format!("{l} str")))?;
    if (!ok0 && s.is_empty()) || s.chars().count() > max {
        return Err(bd(&format!("{l} len")));
    }
    Ok(Some(s.into()))
}

fn req_str(o: &Map<String, Value>, k: &str, max: usize) -> Result<String, DbError> {
    opt_str(o.get(k), k, max, false)?.ok_or_else(|| bd(&format!("{k} required")))
}

fn valid_id(raw: &str, l: &str, max: usize, run: bool) -> Result<String, DbError> {
    let t = raw.trim();
    if t.is_empty()
        || t.chars().count() > max
        || matches!(t, "." | "..")
        || t.contains(['/', '\\', '\0'])
    {
        return Err(if run {
            br(&format!("{l} bad"))
        } else {
            bd(&format!("{l} bad"))
        });
    }
    Ok(t.into())
}

fn valid_rel_path(raw: &str, l: &str) -> Result<String, DbError> {
    let (t, b) = (raw.trim(), raw.trim().as_bytes());
    let drv = b.get(1) == Some(&b':') && b.first().is_some_and(u8::is_ascii_alphabetic);
    let dot = af_protocol::policy::is_protected_write_target(t, &[])
        || t.split('/').any(|p| p.eq_ignore_ascii_case("agent-flow"));
    if t.is_empty() || t.starts_with('/') || t.contains(['\\', '\0']) || t.len() > 256 || drv || dot
    {
        return Err(bd(&format!("{l} unsafe")));
    }
    Ok(t.into())
}

fn valid_trigger(val: &Value) -> Result<Value, DbError> {
    let o = val.as_object().ok_or_else(|| bd("trigger object"))?;
    match jstr(val, "type") {
        "manual" => Ok(json!({ "type": "manual" })),
        "schedule" => {
            let mut out = json!({ "type": "schedule", "cron": req_str(o, "cron", 120)? });
            if let Some(tz) = opt_str(o.get("timezone"), "tz", 64, true)?.filter(|s| !s.is_empty())
            {
                out["timezone"] = Value::String(tz);
            }
            Ok(out)
        }
        "watch" => Ok(json!({ "type": "watch", "watchId": req_str(o, "watchId", 128)? })),
        "event" => Ok(json!({ "type": "event", "event": req_str(o, "event", 128)? })),
        x => Err(bd(&format!("trigger '{x}'"))),
    }
}

fn finite_number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite())
}

fn req_pred(v: Option<&Value>) -> Result<(), DbError> {
    let p = v
        .and_then(Value::as_object)
        .ok_or_else(|| bd("predicate object"))?;
    if p.keys()
        .any(|k| !matches!(k.as_str(), "stateKey" | "op" | "expected"))
    {
        return Err(bd("predicate unknown field"));
    }
    req_str(p, "stateKey", 128)?;
    let expected = p.get("expected");
    match p.get("op").and_then(Value::as_str) {
        Some("equals" | "not_equals") => {
            expected.ok_or_else(|| bd("predicate.expected required"))?;
            Ok(())
        }
        Some("gt" | "gte" | "lt" | "lte") => {
            expected
                .and_then(finite_number)
                .ok_or_else(|| bd("predicate.expected finite number required"))?;
            Ok(())
        }
        Some("exists" | "non_empty") => {
            if expected.is_some() {
                return Err(bd("predicate.expected forbidden"));
            }
            Ok(())
        }
        _ => Err(bd("predicate op")),
    }
}

fn validate_steps(steps: &[Value]) -> Result<Vec<Value>, DbError> {
    if steps.is_empty() || steps.len() > MAX_WORKFLOW_STEPS {
        return Err(bd("steps count"));
    }
    for (idx, step) in steps.iter().enumerate() {
        let o = step.as_object().ok_or_else(|| bd("step object"))?;
        req_str(o, "stepName", 128)?;
        let reqs: &[&str] = match jstr(step, "kind") {
            "check" => {
                req_pred(o.get("predicate"))?;
                &[]
            }
            "file" => {
                valid_rel_path(&req_str(o, "relPath", 256)?, "relPath")?;
                match jstr(step, "mode") {
                    "read" | "write" => &["outputKey"],
                    _ => return Err(bd("file.mode")),
                }
            }
            "tabular_query" => match jstr(step, "inputFormat") {
                "csv" | "json" => &["sourceStateKey", "sql", "outputKey"],
                _ => return Err(bd("inputFormat")),
            },
            "connector_read" => &["connectorId", "operation", "outputKey"],
            "decide_rule" => {
                req_pred(o.get("predicate"))?;
                let ti = o
                    .get("thenNextIndex")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| bd("thenNextIndex"))? as usize;
                let ei = o
                    .get("elseNextIndex")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| bd("elseNextIndex"))? as usize;
                if ti <= idx
                    || ti > steps.len()
                    || ei <= idx
                    || ei > steps.len()
                    || steps[idx + 1..ti.max(ei)]
                        .iter()
                        .any(|s| matches!(jstr(s, "kind"), "check" | "delegate_af"))
                {
                    return Err(bd("decide_rule jump"));
                }
                &[]
            }
            "code" => {
                if !req_str(o, "command", 64)?
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                {
                    return Err(bd("command"));
                }
                valid_rel_path(&req_str(o, "scratchSubdir", 128)?, "scratchSubdir")?;
                &["outputKey"]
            }
            "ai" | "review" => &["goalPrompt", "outputKey"],
            "ask_owner" => &["question", "outputKey"],
            "delegate_af" => &["repoId", "taskSummary", "outputKey"],
            k => return Err(bd(&format!("step kind '{k}'"))),
        };
        for k in reqs {
            let val = req_str(o, k, 2_048)?;
            if *k == "outputKey" && val == RESERVED_STATE_KEY_BOT_RUN_ID {
                return Err(bd("outputKey 'botRunId' is reserved"));
            }
        }
    }
    Ok(steps.to_vec())
}

fn def_row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let p = |i, fb: Value| {
        r.get::<_, String>(i)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(fb)
    };
    Ok(json!({
        "workflowId": r.get::<_, String>(0)?, "botId": r.get::<_, String>(1)?, "version": r.get::<_, i64>(2)?,
        "definitionSha256": r.get::<_, String>(3)?, "name": r.get::<_, String>(4)?, "description": r.get::<_, String>(5)?,
        "enabled": r.get::<_, i64>(6)? != 0, "trigger": p(7, json!({ "type": "manual" })), "skillIds": p(8, json!([])),
        "definition": p(9, json!({})), "createdAt": r.get::<_, i64>(10)?, "updatedAt": r.get::<_, i64>(11)?
    }))
}

fn get_def_json(c: &Connection, bot_id: &str, wf_id: &str) -> Result<Value, DbError> {
    let q = format!(
        "SELECT {DEF_COLS} FROM workflow_definitions WHERE workflow_id=?1 AND bot_id=?2 LIMIT 1"
    );
    c.query_row(&q, params![wf_id, bot_id], def_row_to_json)
        .optional()?
        .ok_or_else(|| nf("workflow_not_found", format!("Workflow {wf_id} not found")))
}

fn load_validated_def_on_conn(
    c: &Connection,
    bot_id: &str,
    wf_id: &str,
) -> Result<(Value, Vec<Value>), DbError> {
    let q = format!(
        "SELECT {DEF_COLS} FROM workflow_definitions WHERE workflow_id=?1 AND bot_id=?2 LIMIT 1"
    );
    let (def, raw_def, sha) = c
        .query_row(&q, params![wf_id, bot_id], |r| {
            Ok((
                def_row_to_json(r)?,
                r.get::<_, String>(9)?,
                r.get::<_, String>(3)?,
            ))
        })
        .optional()?
        .ok_or_else(|| nf("workflow_not_found", format!("Workflow {wf_id} not found")))?;
    if sha256_lower_hex(raw_def.as_bytes()) != sha {
        return Err(bd("definition hash mismatch"));
    }
    let parsed: Value =
        serde_json::from_str(&raw_def).map_err(|_| bd("definition json invalid"))?;
    let steps = parsed
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| bd("steps array required"))?;
    let validated = validate_steps(steps)?;
    Ok((def, validated))
}

pub(crate) fn get_definition_steps_on_conn(
    c: &Connection,
    wf_id: &str,
) -> Result<Option<Vec<Value>>, DbError> {
    let raw: Option<String> = c
        .query_row(
            "SELECT definition_json FROM workflow_definitions WHERE workflow_id=?1 LIMIT 1",
            [wf_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .map(|s| serde_json::from_str::<Value>(&s))
        .transpose()?
        .and_then(|v| v["steps"].as_array().cloned()))
}

pub(crate) fn load_pinned_workflow_steps_on_conn(
    tx: &Connection,
    run: &Value,
    rs: &RunState,
) -> Result<Vec<Value>, DbError> {
    let stale = |msg: String| cf("handoff_stale_step", msg);
    let q = "SELECT d.version,d.definition_sha256,d.definition_json,r.definition_version,r.definition_sha256 \
             FROM workflow_runs AS r \
             JOIN workflow_definitions AS d ON d.workflow_id=r.workflow_id AND d.bot_id=r.bot_id \
             WHERE r.workflow_run_id=?1 LIMIT 1";
    let row: Option<(i64, String, String, i64, String)> = tx
        .query_row(q, [&rs.run_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?;
    let Some((d_ver, d_sha, d_json, r_ver, r_sha)) = row else {
        return Err(stale(format!("Workflow {} no longer exists", rs.wf_id)));
    };
    if d_ver != r_ver || d_sha != r_sha {
        return Err(stale(format!(
            "Workflow {} definition changed for run {}",
            rs.wf_id, rs.run_id
        )));
    }
    if sha256_lower_hex(d_json.as_bytes()) != d_sha {
        return Err(stale(format!(
            "Workflow {} definition hash mismatch",
            rs.wf_id
        )));
    }
    let def_val: Value = serde_json::from_str(&d_json)
        .map_err(|_| stale(format!("Workflow {} definition JSON invalid", rs.wf_id)))?;
    if jstr(&def_val, "workflowId") != rs.wf_id
        || jstr(&def_val, "botId") != rs.bot_id
        || def_val.get("version").and_then(Value::as_i64) != Some(r_ver)
        || run.get("definitionVersion").and_then(Value::as_i64) != Some(r_ver)
        || run.get("definitionSha256").and_then(Value::as_str) != Some(r_sha.as_str())
    {
        return Err(stale(format!(
            "Workflow {} definition metadata mismatch",
            rs.wf_id
        )));
    }
    let steps = def_val
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| stale(format!("Workflow {} missing steps", rs.wf_id)))?;
    if steps.len() as i64 != rs.count {
        return Err(stale(format!("Workflow {} step count mismatch", rs.wf_id)));
    }
    validate_steps(&steps)?;
    Ok(steps)
}

pub(crate) fn validate_handoff_matches_step(
    steps: &[Value],
    cur: usize,
    kind: &str,
    goal_json: &str,
) -> Result<(), DbError> {
    let stale = |msg: &str| cf("handoff_stale_step", msg.into());
    let step = steps
        .get(cur)
        .ok_or_else(|| stale("Current step missing from pinned definition"))?;
    if jstr(step, "kind") != kind {
        return Err(stale("Handoff kind does not match pinned step"));
    }
    let goal: Value =
        serde_json::from_str(goal_json).map_err(|_| stale("Invalid handoff goal_json"))?;
    let goal_obj = goal
        .as_object()
        .ok_or_else(|| stale("Handoff goal_json must be an object"))?;
    if let Some(goal_idx) = goal_obj.get("stepIndex")
        && goal_idx.as_u64() != Some(cur as u64)
    {
        return Err(stale("Handoff goal stepIndex mismatch"));
    }
    if let Some(goal_kind) = goal_obj.get("kind")
        && goal_kind.as_str() != Some(kind)
    {
        return Err(stale("Handoff goal kind mismatch"));
    }
    let expected_name = step
        .get("stepName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| stale("Pinned step missing stepName"))?;
    if goal_obj.get("stepName").and_then(Value::as_str) != Some(expected_name) {
        return Err(stale("Handoff goal stepName mismatch"));
    }
    let step_output_key = step.get("outputKey").and_then(Value::as_str);
    let goal_output_key = goal_obj
        .get("outputKey")
        .filter(|v| !v.is_null())
        .and_then(Value::as_str);
    if goal_output_key != step_output_key {
        return Err(stale("Handoff goal outputKey mismatch"));
    }
    if kind == "delegate_af" {
        let step_repo = step.get("repoId").and_then(Value::as_str);
        let goal_repo = goal_obj.get("repoId").and_then(Value::as_str);
        let step_task = step.get("taskSummary").and_then(Value::as_str);
        let goal_task = goal_obj.get("taskSummary").and_then(Value::as_str);
        if step_repo.is_none()
            || goal_repo != step_repo
            || step_task.is_none()
            || goal_task != step_task
        {
            return Err(stale("Handoff delegate_af goal mismatch"));
        }
    }
    Ok(())
}

fn invalidate_pending_handoffs_on_def_change(
    tx: &Connection,
    bot_id: &str,
    wf_id: &str,
    now: i64,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE workflow_handoffs SET state='superseded',updated_at=?3 \
         WHERE state IN ('queued','dispatched') \
         AND workflow_run_id IN ( \
             SELECT workflow_run_id FROM workflow_runs \
             WHERE bot_id=?1 AND workflow_id=?2 AND status IN ('WAITING_HANDOFF','RUNNING') \
         )",
        params![bot_id, wf_id, now],
    )?;
    tx.execute(
        "UPDATE workflow_handoffs SET state='superseded',updated_at=?3 \
         WHERE state='consumed' AND kind='delegate_af' \
         AND handoff_id IN ( \
             SELECT l.handoff_id FROM workflow_af_delegations AS l \
             JOIN workflow_runs AS r ON r.workflow_run_id=l.workflow_run_id \
             WHERE r.bot_id=?1 AND r.workflow_id=?2 \
               AND r.status IN ('RUNNING','NEEDS_YOU') \
               AND r.current_step_index=l.step_index \
         )",
        params![bot_id, wf_id, now],
    )?;
    tx.execute(
        "UPDATE workflow_af_delegations SET updated_at=?3 \
         WHERE workflow_run_id IN ( \
             SELECT workflow_run_id FROM workflow_runs \
             WHERE bot_id=?1 AND workflow_id=?2 AND status='RUNNING' \
         ) AND NOT EXISTS ( \
             SELECT 1 FROM workflow_handoffs AS newer \
             WHERE newer.workflow_run_id=workflow_af_delegations.workflow_run_id \
               AND newer.step_index=workflow_af_delegations.step_index \
               AND newer.generation>workflow_af_delegations.generation \
         )",
        params![bot_id, wf_id, now],
    )?;
    tx.execute(
        "UPDATE workflow_runs SET status='NEEDS_YOU',state_seq=state_seq+1,updated_at=?3 \
         WHERE bot_id=?1 AND workflow_id=?2 AND ( \
             status='WAITING_HANDOFF' OR ( \
                 status='RUNNING' AND EXISTS ( \
                     SELECT 1 FROM workflow_af_delegations AS l \
                     WHERE l.workflow_run_id=workflow_runs.workflow_run_id \
                       AND l.step_index=workflow_runs.current_step_index \
                       AND NOT EXISTS ( \
                           SELECT 1 FROM workflow_handoffs AS newer \
                           WHERE newer.workflow_run_id=l.workflow_run_id \
                             AND newer.step_index=l.step_index \
                             AND newer.generation>l.generation \
                       ) \
                 ) \
             ) \
         )",
        params![bot_id, wf_id, now],
    )?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct WorkflowAfDelegationInput {
    pub workflow_run_id: String,
    pub handoff_id: String,
    pub generation: i64,
    pub actor: String,
    pub create: CreateAfDelegationInput,
    pub submit_json: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowAfDelegationLink {
    pub workflow_run_id: String,
    pub step_index: i64,
    pub generation: i64,
    pub definition_sha256: String,
    pub handoff_id: String,
    pub delegation_id: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct WorkflowAfDelegationStarted {
    pub delegation: AfDelegationRecord,
    pub workflow_run: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowDelegationAdvance {
    Unlinked,
    Ignored,
    Advanced {
        workflow_run_id: String,
        state_seq: i64,
    },
    Succeeded,
    Failed,
    NeedsYou,
}

pub(crate) fn touch_workflow_af_delegation_updated_at_on_conn(
    tx: &Connection,
    delegation_id: &str,
    now: i64,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE workflow_af_delegations SET updated_at = MAX(updated_at, ?2) WHERE delegation_id = ?1",
        params![delegation_id, now],
    )?;
    Ok(())
}

pub(crate) fn load_workflow_af_delegation_link_on_conn(
    conn: &Connection,
    delegation_id: &str,
) -> Result<Option<WorkflowAfDelegationLink>, DbError> {
    conn.query_row(
        "SELECT workflow_run_id, step_index, generation, definition_sha256, handoff_id, delegation_id, updated_at \
         FROM workflow_af_delegations \
         WHERE delegation_id = ?1 LIMIT 1",
        [delegation_id],
        |r| {
            Ok(WorkflowAfDelegationLink {
                workflow_run_id: r.get(0)?,
                step_index: r.get(1)?,
                generation: r.get(2)?,
                definition_sha256: r.get(3)?,
                handoff_id: r.get(4)?,
                delegation_id: r.get(5)?,
                updated_at: r.get(6)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

pub(crate) fn has_workflow_af_delegation_link_on_conn(
    conn: &Connection,
    delegation_id: &str,
) -> Result<bool, DbError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM workflow_af_delegations WHERE delegation_id = ?1 LIMIT 1",
            [delegation_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

pub(crate) fn latest_handoff_generation_on_conn(
    conn: &Connection,
    workflow_run_id: &str,
    step_index: i64,
) -> Result<i64, DbError> {
    conn.query_row(
        "SELECT COALESCE(MAX(generation),0) FROM workflow_handoffs WHERE workflow_run_id=?1 AND step_index=?2",
        params![workflow_run_id, step_index],
        |r| r.get(0),
    )
    .map_err(DbError::from)
}

fn mark_workflow_needs_you_raw_on_conn(
    tx: &Connection,
    workflow_run_id: &str,
    expected_state_seq: i64,
    reason: &str,
    delegation_id: &str,
    now: i64,
) -> Result<bool, DbError> {
    let changed = tx.execute(
        "UPDATE workflow_runs \
         SET status='NEEDS_YOU', state_seq=state_seq+1, updated_at=?3 \
         WHERE workflow_run_id=?1 AND status='RUNNING' AND state_seq=?2",
        params![workflow_run_id, expected_state_seq, now],
    )?;
    if changed == 1 {
        touch_workflow_af_delegation_updated_at_on_conn(tx, delegation_id, now)?;
        append_event_on_conn(
            tx,
            None,
            "workflow.run.needs_you",
            &json!({
                "workflowRunId": workflow_run_id,
                "delegationId": delegation_id,
                "reason": reason,
            }),
        )?;
    }
    Ok(changed == 1)
}

fn record_workflow_step_raw_on_conn(
    tx: &Connection,
    workflow_run_id: &str,
    step_index: i64,
    kind: &str,
    status: &str,
    out: &Value,
    now: i64,
) -> Result<(), DbError> {
    let os = serde_json::to_string(out)?;
    let oh = sha256_lower_hex(os.as_bytes());
    let att: i64 = tx.query_row(
        "SELECT COALESCE(MAX(attempt),0)+1 FROM workflow_step_executions WHERE workflow_run_id=?1 AND step_index=?2",
        params![workflow_run_id, step_index],
        |x| x.get(0),
    )?;
    tx.execute(
        "INSERT INTO workflow_step_executions \
         (workflow_run_id,step_index,attempt,kind,status,input_sha256,output_sha256,output_json,llm_calls,started_at,ended_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,0,?9,?9)",
        params![workflow_run_id, step_index, att, kind, status, oh, oh, os, now],
    )?;
    Ok(())
}

pub(crate) fn fail_workflow_delegation_on_conn(
    tx: &Connection,
    link: &WorkflowAfDelegationLink,
    delegation_id: &str,
    reason: &str,
    now: i64,
) -> Result<WorkflowDelegationAdvance, DbError> {
    let row: Option<(String, i64, i64, String)> = tx
        .query_row(
            "SELECT status, current_step_index, state_seq, definition_sha256 \
             FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1",
            [&link.workflow_run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((status, cur_idx, state_seq, def_sha)) = row else {
        return Ok(WorkflowDelegationAdvance::Ignored);
    };
    if matches!(status.as_str(), "SUCCEEDED" | "FAILED" | "CANCELLED") {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if cur_idx != link.step_index {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let latest_gen = latest_handoff_generation_on_conn(tx, &link.workflow_run_id, link.step_index)?;
    if link.generation != latest_gen {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if def_sha != link.definition_sha256 {
        if status == "RUNNING" {
            let _ = mark_workflow_needs_you_raw_on_conn(
                tx,
                &link.workflow_run_id,
                state_seq,
                "definition_changed",
                delegation_id,
                now,
            )?;
            return Ok(WorkflowDelegationAdvance::NeedsYou);
        }
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let loaded = RunState::load(tx, &link.workflow_run_id);
    if loaded.is_err() {
        if status == "RUNNING" {
            let _ = mark_workflow_needs_you_raw_on_conn(
                tx,
                &link.workflow_run_id,
                state_seq,
                "workflow_state_corrupt",
                delegation_id,
                now,
            )?;
            return Ok(WorkflowDelegationAdvance::NeedsYou);
        }
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if status != "RUNNING" && status != "NEEDS_YOU" {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if status == "NEEDS_YOU" {
        let Ok((run, rs)) = loaded else {
            return Ok(WorkflowDelegationAdvance::Ignored);
        };
        if load_pinned_workflow_steps_on_conn(tx, &run, &rs).is_err() {
            return Ok(WorkflowDelegationAdvance::Ignored);
        }
    }
    let changed = tx.execute(
        "UPDATE workflow_runs \
         SET status='FAILED', state_seq=state_seq+1, updated_at=?3 \
         WHERE workflow_run_id=?1 AND status=?4 AND current_step_index=?5 \
           AND state_seq=?2 AND definition_sha256=?6",
        params![
            link.workflow_run_id,
            state_seq,
            now,
            status,
            link.step_index,
            link.definition_sha256
        ],
    )?;
    if changed != 1 {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    touch_workflow_af_delegation_updated_at_on_conn(tx, delegation_id, now)?;
    record_workflow_step_raw_on_conn(
        tx,
        &link.workflow_run_id,
        link.step_index,
        "delegate_af",
        "failed",
        &json!({
            "delegationId": delegation_id,
            "errorCode": reason,
        }),
        now,
    )?;
    append_event_on_conn(
        tx,
        None,
        "workflow.run.failed",
        &json!({
            "workflowRunId": link.workflow_run_id,
            "delegationId": delegation_id,
            "stepIndex": link.step_index,
            "reason": reason,
        }),
    )?;
    Ok(WorkflowDelegationAdvance::Failed)
}

pub(crate) fn needs_you_workflow_delegation_on_conn(
    tx: &Connection,
    link: &WorkflowAfDelegationLink,
    delegation_id: &str,
    reason: &str,
    now: i64,
) -> Result<WorkflowDelegationAdvance, DbError> {
    let row: Option<(String, i64, i64)> = tx
        .query_row(
            "SELECT status, current_step_index, state_seq \
             FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1",
            [&link.workflow_run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((status, cur_idx, state_seq)) = row else {
        return Ok(WorkflowDelegationAdvance::Ignored);
    };
    if status != "RUNNING" || cur_idx != link.step_index {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let latest_gen = latest_handoff_generation_on_conn(tx, &link.workflow_run_id, link.step_index)?;
    if link.generation != latest_gen {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let updated = mark_workflow_needs_you_raw_on_conn(
        tx,
        &link.workflow_run_id,
        state_seq,
        reason,
        delegation_id,
        now,
    )?;
    if updated {
        Ok(WorkflowDelegationAdvance::NeedsYou)
    } else {
        Ok(WorkflowDelegationAdvance::Ignored)
    }
}

pub(crate) fn is_workflow_run_intact_for_delegation_recovery_on_conn(
    conn: &Connection,
    wf_run_id: &str,
    handoff_id: &str,
    step_index: i64,
    generation: i64,
    expected_repo_id: &str,
) -> Result<bool, DbError> {
    let goal_json: Option<String> = conn
        .query_row(
            "SELECT goal_json FROM workflow_handoffs \
             WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?3 AND generation=?4 \
               AND kind='delegate_af' AND state='consumed' LIMIT 1",
            params![handoff_id, wf_run_id, step_index, generation],
            |r| r.get(0),
        )
        .optional()?;
    let Some(goal_json) = goal_json else {
        return Ok(false);
    };
    let Ok((run, rs)) = RunState::load(conn, wf_run_id) else {
        return Ok(false);
    };
    let Ok(steps) = load_pinned_workflow_steps_on_conn(conn, &run, &rs) else {
        return Ok(false);
    };
    if rs.cur != step_index as usize {
        return Ok(false);
    }
    if validate_handoff_matches_step(&steps, rs.cur, "delegate_af", &goal_json).is_err() {
        return Ok(false);
    }
    Ok(steps[rs.cur].get("repoId").and_then(Value::as_str) == Some(expected_repo_id))
}

pub(crate) fn ensure_workflow_run_ready_for_delegation_completion_on_conn(
    tx: &Connection,
    link: &WorkflowAfDelegationLink,
    delegation_id: &str,
    expected_repo_id: &str,
    goal_json: &str,
    now: i64,
) -> Result<Option<WorkflowDelegationAdvance>, DbError> {
    let (current_status, state_seq_raw): (String, i64) = tx.query_row(
        "SELECT status, state_seq FROM workflow_runs WHERE workflow_run_id=?1",
        [&link.workflow_run_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (run, rs) = match RunState::load(tx, &link.workflow_run_id) {
        Ok(loaded) => loaded,
        Err(_) => {
            if current_status == "RUNNING" {
                let _ = mark_workflow_needs_you_raw_on_conn(
                    tx,
                    &link.workflow_run_id,
                    state_seq_raw,
                    "workflow_state_corrupt",
                    delegation_id,
                    now,
                )?;
                return Ok(Some(WorkflowDelegationAdvance::NeedsYou));
            }
            return Ok(Some(WorkflowDelegationAdvance::Ignored));
        }
    };
    let steps = match load_pinned_workflow_steps_on_conn(tx, &run, &rs) {
        Ok(s) => s,
        Err(_) => {
            if current_status == "RUNNING" {
                let _ = mark_workflow_needs_you_raw_on_conn(
                    tx,
                    &link.workflow_run_id,
                    rs.seq,
                    "definition_changed",
                    delegation_id,
                    now,
                )?;
                return Ok(Some(WorkflowDelegationAdvance::NeedsYou));
            }
            return Ok(Some(WorkflowDelegationAdvance::Ignored));
        }
    };
    if validate_handoff_matches_step(&steps, rs.cur, "delegate_af", goal_json).is_err()
        || steps[rs.cur].get("repoId").and_then(Value::as_str) != Some(expected_repo_id)
    {
        if current_status == "RUNNING" {
            let _ = mark_workflow_needs_you_raw_on_conn(
                tx,
                &link.workflow_run_id,
                rs.seq,
                "definition_changed",
                delegation_id,
                now,
            )?;
            return Ok(Some(WorkflowDelegationAdvance::NeedsYou));
        }
        return Ok(Some(WorkflowDelegationAdvance::Ignored));
    }
    Ok(None)
}

pub(crate) fn complete_workflow_delegation_step_on_conn(
    tx: &Connection,
    record: &AfDelegationRecord,
    seal: &AfRunSeal,
    now: i64,
) -> Result<WorkflowDelegationAdvance, DbError> {
    let Some(link) = load_workflow_af_delegation_link_on_conn(tx, &record.delegation_id)? else {
        return Ok(WorkflowDelegationAdvance::Unlinked);
    };
    let row: Option<(String, i64, String, String)> = tx
        .query_row(
            "SELECT status, current_step_index, definition_sha256, bot_id \
             FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1",
            [&link.workflow_run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((run_status, cur_idx, run_def_sha, run_bot_id)) = row else {
        return Ok(WorkflowDelegationAdvance::Ignored);
    };
    if !matches!(run_status.as_str(), "RUNNING" | "NEEDS_YOU")
        || cur_idx != link.step_index
        || run_bot_id != record.bot_id
    {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let handoff: Option<(String, String, String)> = tx
        .query_row(
            "SELECT kind, state, goal_json FROM workflow_handoffs \
             WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?3 AND generation=?4 LIMIT 1",
            params![
                link.handoff_id,
                link.workflow_run_id,
                link.step_index,
                link.generation
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((h_kind, h_state, goal_json)) = handoff else {
        return Ok(WorkflowDelegationAdvance::Ignored);
    };
    let latest_gen = latest_handoff_generation_on_conn(tx, &link.workflow_run_id, link.step_index)?;
    if h_kind != "delegate_af" || h_state != "consumed" || link.generation != latest_gen {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if seal.repo_id != record.repo_id
        || seal.step_id != record.step_id
        || record.af_run_id.as_deref() != Some(seal.af_run_id.as_str())
    {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if record.status != AF_DELEGATION_STATUS_DONE_VERIFIED
        || record.run_done_event_sha256.as_deref() != Some(seal.run_done_event_sha256.as_str())
        || record.tamper_verdict_sha256.as_deref() != Some(seal.tamper_verdict_sha256.as_str())
    {
        return Err(cf(
            "af_delegation_seal_mismatch",
            "Delegation record does not match verified seal".into(),
        ));
    }
    let state_seq_raw: i64 = tx.query_row(
        "SELECT state_seq FROM workflow_runs WHERE workflow_run_id=?1",
        [&link.workflow_run_id],
        |r| r.get(0),
    )?;
    if run_def_sha != link.definition_sha256 {
        let _ = mark_workflow_needs_you_raw_on_conn(
            tx,
            &link.workflow_run_id,
            state_seq_raw,
            "definition_changed",
            &record.delegation_id,
            now,
        )?;
        return Ok(WorkflowDelegationAdvance::NeedsYou);
    }
    let (run, mut rs) = match RunState::load(tx, &link.workflow_run_id) {
        Ok(loaded) => loaded,
        Err(_) => {
            let _ = mark_workflow_needs_you_raw_on_conn(
                tx,
                &link.workflow_run_id,
                state_seq_raw,
                "workflow_state_corrupt",
                &record.delegation_id,
                now,
            )?;
            return Ok(WorkflowDelegationAdvance::NeedsYou);
        }
    };
    let steps = match load_pinned_workflow_steps_on_conn(tx, &run, &rs) {
        Ok(s) => s,
        Err(_) => {
            let _ = mark_workflow_needs_you_raw_on_conn(
                tx,
                &link.workflow_run_id,
                rs.seq,
                "definition_changed",
                &record.delegation_id,
                now,
            )?;
            return Ok(WorkflowDelegationAdvance::NeedsYou);
        }
    };
    if validate_handoff_matches_step(&steps, rs.cur, "delegate_af", &goal_json).is_err() {
        let _ = mark_workflow_needs_you_raw_on_conn(
            tx,
            &link.workflow_run_id,
            rs.seq,
            "definition_changed",
            &record.delegation_id,
            now,
        )?;
        return Ok(WorkflowDelegationAdvance::NeedsYou);
    }
    let step = &steps[rs.cur];
    if step.get("repoId").and_then(Value::as_str) != Some(seal.repo_id.as_str()) {
        let _ = mark_workflow_needs_you_raw_on_conn(
            tx,
            &link.workflow_run_id,
            rs.seq,
            "definition_changed",
            &record.delegation_id,
            now,
        )?;
        return Ok(WorkflowDelegationAdvance::NeedsYou);
    }
    let already_succeeded: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM workflow_step_executions \
         WHERE workflow_run_id=?1 AND step_index=?2 AND status='succeeded')",
        params![link.workflow_run_id, link.step_index],
        |r| r.get(0),
    )?;
    if already_succeeded {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let sname = jstr(step, "stepName");
    let okey = step
        .get("outputKey")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let verified_out = json!({
        "stepName": sname,
        "outputKey": okey,
        "verified": true,
        "delegationId": record.delegation_id,
        "afRunId": seal.af_run_id,
        "repoId": seal.repo_id,
        "headCommitSha": seal.head_commit_sha,
        "runDoneEventSha256": seal.run_done_event_sha256,
        "tamperVerdictSha256": seal.tamper_verdict_sha256,
        "scopeExecOutputSha256": seal.scope_exec_output_sha256,
        "compositeArtifactSha256": seal.composite_artifact_sha256,
        "artifactSha256": seal.artifact_sha256,
    });
    if let Some(ok) = okey {
        rs.state.insert(ok.to_string(), verified_out.clone());
    }
    let state_str = serde_json::to_string(&rs.state)?;
    let state_sha = sha256_lower_hex(state_str.as_bytes());
    let next_cur = rs.cur + 1;
    let next_comp = (rs.comp + 1).min(steps.len());
    let done = next_cur >= steps.len() && next_comp == steps.len();
    let next_status = if done { "SUCCEEDED" } else { "RUNNING" };
    let updated = tx.execute(
        "UPDATE workflow_runs \
         SET status=?2, completed_steps=?3, current_step_index=?4, \
             state_seq=state_seq+1, state_json=?5, state_sha256=?6, updated_at=?7 \
         WHERE workflow_run_id=?1 AND status=?12 \
           AND current_step_index=?8 AND completed_steps=?9 \
           AND state_seq=?10 AND definition_sha256=?11",
        params![
            link.workflow_run_id,
            next_status,
            next_comp as i64,
            next_cur as i64,
            state_str,
            state_sha,
            now,
            rs.cur as i64,
            rs.comp as i64,
            rs.seq,
            link.definition_sha256,
            run_status,
        ],
    )?;
    if updated != 1 {
        return Err(cf(
            "workflow_state_conflict",
            format!("Workflow run {} state conflicted", link.workflow_run_id),
        ));
    }
    touch_workflow_af_delegation_updated_at_on_conn(tx, &record.delegation_id, now)?;
    rs.rec(
        tx,
        rs.cur,
        "delegate_af",
        "succeeded",
        &verified_out,
        (0, now, now),
    )?;
    append_event_on_conn(
        tx,
        None,
        "workflow.delegation.verified",
        &json!({
            "workflowRunId": link.workflow_run_id,
            "stepIndex": link.step_index,
            "generation": link.generation,
            "delegationId": record.delegation_id,
            "afRunId": seal.af_run_id,
            "status": next_status,
        }),
    )?;
    if done {
        Ok(WorkflowDelegationAdvance::Succeeded)
    } else {
        Ok(WorkflowDelegationAdvance::Advanced {
            workflow_run_id: link.workflow_run_id,
            state_seq: rs.seq + 1,
        })
    }
}

pub(crate) fn propagate_workflow_delegation_status_on_conn(
    tx: &Connection,
    record: &AfDelegationRecord,
    now: i64,
) -> Result<WorkflowDelegationAdvance, DbError> {
    let Some(link) = load_workflow_af_delegation_link_on_conn(tx, &record.delegation_id)? else {
        return Ok(WorkflowDelegationAdvance::Unlinked);
    };
    if !matches!(
        record.status.as_str(),
        AF_DELEGATION_STATUS_NEEDS_YOU
            | AF_DELEGATION_STATUS_FAILED
            | AF_DELEGATION_STATUS_CANCELLED
    ) {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let row: Option<(String, i64, i64, String, String)> = tx
        .query_row(
            "SELECT status, current_step_index, state_seq, definition_sha256, bot_id \
             FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1",
            [&link.workflow_run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((run_status, cur_idx, state_seq, run_def_sha, run_bot_id)) = row else {
        return Ok(WorkflowDelegationAdvance::Ignored);
    };
    if matches!(run_status.as_str(), "SUCCEEDED" | "FAILED" | "CANCELLED") {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if run_bot_id != record.bot_id || cur_idx != link.step_index {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    let handoff: Option<(String, String)> = tx
        .query_row(
            "SELECT kind, state FROM workflow_handoffs \
             WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?3 AND generation=?4 LIMIT 1",
            params![
                link.handoff_id,
                link.workflow_run_id,
                link.step_index,
                link.generation
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let latest_gen = latest_handoff_generation_on_conn(tx, &link.workflow_run_id, link.step_index)?;
    let Some((h_kind, h_state)) = handoff else {
        return Ok(WorkflowDelegationAdvance::Ignored);
    };
    if h_kind != "delegate_af" || h_state != "consumed" || link.generation != latest_gen {
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    if run_def_sha != link.definition_sha256 {
        if run_status == "RUNNING" {
            let _ = mark_workflow_needs_you_raw_on_conn(
                tx,
                &link.workflow_run_id,
                state_seq,
                "definition_changed",
                &record.delegation_id,
                now,
            )?;
            return Ok(WorkflowDelegationAdvance::NeedsYou);
        }
        return Ok(WorkflowDelegationAdvance::Ignored);
    }
    match record.status.as_str() {
        AF_DELEGATION_STATUS_NEEDS_YOU => needs_you_workflow_delegation_on_conn(
            tx,
            &link,
            &record.delegation_id,
            "delegation_needs_you",
            now,
        ),
        AF_DELEGATION_STATUS_FAILED => fail_workflow_delegation_on_conn(
            tx,
            &link,
            &record.delegation_id,
            "delegation_failed",
            now,
        ),
        AF_DELEGATION_STATUS_CANCELLED => {
            if run_status != "RUNNING" && run_status != "NEEDS_YOU" {
                return Ok(WorkflowDelegationAdvance::Ignored);
            }
            if run_status == "NEEDS_YOU" {
                let Ok((run, rs)) = RunState::load(tx, &link.workflow_run_id) else {
                    return Ok(WorkflowDelegationAdvance::Ignored);
                };
                if load_pinned_workflow_steps_on_conn(tx, &run, &rs).is_err() {
                    return Ok(WorkflowDelegationAdvance::Ignored);
                }
            }
            let changed = tx.execute(
                "UPDATE workflow_runs \
                 SET status='CANCELLED', state_seq=state_seq+1, updated_at=?3 \
                 WHERE workflow_run_id=?1 AND status=?4 AND current_step_index=?5 \
                   AND state_seq=?2 AND definition_sha256=?6",
                params![
                    link.workflow_run_id,
                    state_seq,
                    now,
                    run_status,
                    link.step_index,
                    link.definition_sha256,
                ],
            )?;
            if changed == 1 {
                touch_workflow_af_delegation_updated_at_on_conn(tx, &record.delegation_id, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.run.cancelled",
                    &json!({
                        "workflowRunId": link.workflow_run_id,
                        "delegationId": record.delegation_id,
                        "stepIndex": link.step_index,
                    }),
                )?;
            }
            Ok(WorkflowDelegationAdvance::Ignored)
        }
        _ => Ok(WorkflowDelegationAdvance::Ignored),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PredicateError {
    InvalidDefinition,
    MissingStateKey,
    NonNumericState,
}

impl PredicateError {
    fn code(self) -> &'static str {
        match self {
            Self::InvalidDefinition => "E_WORKFLOW_PREDICATE_INVALID",
            Self::MissingStateKey => "E_WORKFLOW_PREDICATE_STATE_MISSING",
            Self::NonNumericState => "E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::InvalidDefinition => "Invalid workflow predicate",
            Self::MissingStateKey => "Required workflow state key is missing",
            Self::NonNumericState => "Workflow state value must be a finite number",
        }
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    matches!(
        (a.as_f64(), b.as_f64()),
        (Some(x), Some(y))
            if a.is_number()
                && b.is_number()
                && x.is_finite()
                && y.is_finite()
                && (x - y).abs() < f64::EPSILON
    ) || a == b
}

fn eval_pred(state: &Map<String, Value>, pred: &Value) -> Result<bool, PredicateError> {
    req_pred(Some(pred)).map_err(|_| PredicateError::InvalidDefinition)?;
    let key = jstr(pred, "stateKey");
    let actual = state.get(key);
    let expected = pred.get("expected");
    let required = || actual.ok_or(PredicateError::MissingStateKey);
    let numbers = || {
        let a = required()?
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or(PredicateError::NonNumericState)?;
        let e = expected
            .and_then(finite_number)
            .ok_or(PredicateError::InvalidDefinition)?;
        Ok::<(f64, f64), PredicateError>((a, e))
    };
    match jstr(pred, "op") {
        "equals" => {
            let e = expected.ok_or(PredicateError::InvalidDefinition)?;
            Ok(values_equal(required()?, e))
        }
        "not_equals" => {
            let e = expected.ok_or(PredicateError::InvalidDefinition)?;
            Ok(!values_equal(required()?, e))
        }
        "gt" => {
            let (a, e) = numbers()?;
            Ok(a > e)
        }
        "gte" => {
            let (a, e) = numbers()?;
            Ok(a >= e)
        }
        "lt" => {
            let (a, e) = numbers()?;
            Ok(a < e)
        }
        "lte" => {
            let (a, e) = numbers()?;
            Ok(a <= e)
        }
        "exists" => Ok(actual.is_some_and(|v| !v.is_null())),
        "non_empty" => Ok(
            matches!(actual, Some(Value::String(s)) if !s.trim().is_empty())
                || matches!(actual, Some(Value::Array(a)) if !a.is_empty())
                || matches!(actual, Some(Value::Object(m)) if !m.is_empty()),
        ),
        _ => Err(PredicateError::InvalidDefinition),
    }
}

fn check_tabular_sql(sql: &str) -> Result<(String, &'static str), &'static str> {
    let t = sql.trim();
    if t.contains('\0') {
        return Err("E_TABULAR_SQL_INVALID_CHAR");
    }
    if t.contains(';') {
        return Err("E_TABULAR_SQL_MULTI_STATEMENT");
    }
    if ["--", "/*", "||", "`", "[", "]"]
        .iter()
        .any(|p| t.contains(p))
        || !t.matches('\'').count().is_multiple_of(2)
    {
        return Err("E_TABULAR_SQL_FORBIDDEN_SYNTAX");
    }
    let st: String = t
        .split('\'')
        .enumerate()
        .map(|(i, s)| if i % 2 == 0 { s } else { " _s " })
        .collect();
    let w: Vec<String> = st
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|x| !x.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let fi = w.iter().position(|x| x == "from");
    match () {
        () if w.first().map(String::as_str) != Some("select") => {
            Err("E_TABULAR_SQL_READ_ONLY_REQUIRED")
        }
        () if w.iter().any(|x| {
            BAD_SQL.split_ascii_whitespace().any(|k| k == x)
                || x.starts_with("pragma_")
                || x.starts_with("sqlite_")
        }) =>
        {
            Err("E_TABULAR_SQL_FORBIDDEN_KEYWORD")
        }
        () if w.iter().filter(|x| x.as_str() == "select").count() != 1 => {
            Err("E_TABULAR_SQL_SUBQUERY_FORBIDDEN")
        }
        () if w.iter().filter(|x| x.as_str() == "from").count() != 1 => {
            Err("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED")
        }
        _ => match fi.and_then(|i| w.get(i + 1)).map(String::as_str) {
            Some("rows") => Ok((t.into(), "rows")),
            Some("input") => Ok((t.into(), "input")),
            _ => Err("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED"),
        },
    }
}

fn to_sql_val(val: Option<&Value>) -> SqlVal {
    match val {
        None | Some(Value::Null) => SqlVal::Null,
        Some(Value::String(s)) => SqlVal::Text(s.clone()),
        Some(Value::Bool(b)) => SqlVal::Integer(i64::from(*b)),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(SqlVal::Integer)
            .or_else(|| n.as_f64().map(SqlVal::Real))
            .unwrap_or_else(|| SqlVal::Text(n.to_string())),
        Some(x) => SqlVal::Text(x.to_string()),
    }
}

fn parse_csv_cell(raw: &str) -> SqlVal {
    let x = raw.trim().trim_matches('"');
    x.parse::<i64>()
        .map(SqlVal::Integer)
        .or_else(|_| x.parse::<f64>().map(SqlVal::Real))
        .unwrap_or_else(|_| SqlVal::Text(x.into()))
}

fn parse_tabular_rows(
    step: &Value,
    state: &Map<String, Value>,
) -> Result<(Vec<String>, Vec<Vec<SqlVal>>), String> {
    let src = state.get(jstr(step, "sourceStateKey"));
    if jstr(step, "inputFormat") == "csv" {
        let s = src
            .and_then(Value::as_str)
            .ok_or("E_TABULAR_CSV_STRING_REQUIRED")?;
        if s.len() > MAX_TABULAR_INPUT_BYTES {
            return Err("E_TABULAR_INPUT_TOO_LARGE".into());
        }
        let mut lines = s.lines().filter(|l| !l.trim().is_empty());
        let cols = lines
            .next()
            .map(|h| {
                h.split(',')
                    .map(|c| c.trim().trim_matches('"').into())
                    .collect()
            })
            .unwrap_or_default();
        return Ok((
            cols,
            lines
                .map(|l| l.split(',').map(parse_csv_cell).collect())
                .collect(),
        ));
    }
    let v = match src {
        Some(Value::String(s)) if s.len() > MAX_TABULAR_INPUT_BYTES => {
            return Err("E_TABULAR_INPUT_TOO_LARGE".into());
        }
        Some(Value::String(s)) => {
            serde_json::from_str(s).map_err(|_| "E_TABULAR_JSON_ARRAY_REQUIRED")?
        }
        Some(v) => v.clone(),
        None => return Err("E_TABULAR_JSON_ARRAY_REQUIRED".into()),
    };
    let objs: Vec<&Map<String, Value>> = v
        .as_array()
        .ok_or("E_TABULAR_JSON_ARRAY_REQUIRED")?
        .iter()
        .filter_map(Value::as_object)
        .collect();
    let mut cols = Vec::new();
    for o in &objs {
        for k in o.keys() {
            if !cols.contains(k) {
                cols.push(k.clone());
            }
        }
    }
    Ok((
        cols.clone(),
        objs.into_iter()
            .map(|o| cols.iter().map(|k| to_sql_val(o.get(k))).collect())
            .collect(),
    ))
}

fn execute_tabular_query(
    step: &Value,
    state: &Map<String, Value>,
) -> Result<(Value, Value), String> {
    let (sql, table) = check_tabular_sql(jstr(step, "sql")).map_err(str::to_string)?;
    let (cols, rows) = parse_tabular_rows(step, state)?;
    if rows.len() > MAX_TABULAR_INPUT_ROWS {
        return Err("E_TABULAR_INPUT_TOO_MANY_ROWS".into());
    }
    let sq = |e: rusqlite::Error| format!("E_TABULAR_SQLITE:{e}");
    let mem = Connection::open_in_memory().map_err(sq)?;
    if cols.is_empty() {
        mem.execute_batch(&format!("CREATE TABLE {table} (__empty TEXT);"))
            .map_err(sq)?;
    } else {
        let cs = cols
            .iter()
            .map(|c| format!("\"{}\"", c.replace('"', "")))
            .collect::<Vec<_>>()
            .join(",");
        mem.execute_batch(&format!("CREATE TABLE {table} ({cs});"))
            .map_err(sq)?;
        let ph = vec!["?"; cols.len()].join(",");
        let mut ins = mem
            .prepare(&format!("INSERT INTO {table} ({cs}) VALUES ({ph})"))
            .map_err(sq)?;
        for r in rows {
            ins.execute(rusqlite::params_from_iter(r)).map_err(sq)?;
        }
    }
    mem.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(sq)?;
    let mr = step["maxRows"]
        .as_u64()
        .unwrap_or(MAX_TABULAR_OUTPUT_ROWS as u64)
        .clamp(1, MAX_TABULAR_OUTPUT_ROWS as u64) as usize;
    let mb = step["maxOutputBytes"]
        .as_u64()
        .unwrap_or(MAX_HANDED_INPUT_BYTES as u64)
        .clamp(64, MAX_HANDED_INPUT_BYTES as u64) as usize;
    let mut stmt = mem.prepare(&sql).map_err(sq)?;
    let names: Vec<String> = stmt
        .column_names()
        .into_iter()
        .map(ToString::to_string)
        .collect();
    let (mut it, mut out, mut trunc, mut bytes) =
        (stmt.query([]).map_err(sq)?, Vec::new(), false, 2usize);
    while let Some(row) = it.next().map_err(sq)? {
        if out.len() >= mr {
            trunc = true;
            break;
        }
        let mut obj = Map::new();
        for (i, c) in names.iter().enumerate() {
            let v = match row.get_ref(i).map_err(sq)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(f) => serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(Value::Null),
                ValueRef::Text(t) => {
                    let s = String::from_utf8_lossy(t).into_owned();
                    if s.len() > mb {
                        return Err("E_TABULAR_CELL_TOO_LARGE".into());
                    }
                    Value::String(s)
                }
                ValueRef::Blob(_) => return Err("E_TABULAR_BLOB_FORBIDDEN".into()),
            };
            obj.insert(c.clone(), v);
        }
        let rv = Value::Object(obj);
        let rlen = jlen(&rv) + usize::from(!out.is_empty());
        if bytes + rlen > mb {
            trunc = true;
            break;
        }
        bytes += rlen;
        out.push(rv);
    }
    let out_v = Value::Array(out);
    let (n, b) = (out_v.as_array().map(Vec::len).unwrap_or(0), jlen(&out_v));
    Ok((
        json!({ "rows": out_v, "rowCount": n, "truncated": trunc, "outputBytes": b }),
        json!({ "rowCount": n, "outputBytes": b, "truncated": trunc }),
    ))
}

pub(crate) fn cap_value(value: Value, max_bytes: usize) -> (Value, usize, bool) {
    let raw = serde_json::to_string(&value).unwrap_or_else(|_| "null".into());
    if raw.len() <= max_bytes {
        return (value, raw.len(), false);
    }
    let mut cut = max_bytes.saturating_sub(48).min(raw.len());
    while cut > 0 && !raw.is_char_boundary(cut) {
        cut -= 1;
    }
    let env = json!({ "truncated": true, "preview": &raw[..cut] });
    let len = jlen(&env);
    (env, len, true)
}

pub(crate) struct FileStepScope {
    data_dir: PathBuf,
    protected_login_dirs: ProtectedLoginDirs,
}

fn exec_file_step(
    scope: Option<&FileStepScope>,
    step: &Value,
    rs: &mut RunState,
) -> Result<Value, (String, &'static str)> {
    let home = std::env::var("HOME").ok();
    exec_file_step_with_home(scope, home.as_deref(), step, rs)
}

fn exec_file_step_with_home(
    scope: Option<&FileStepScope>,
    home: Option<&str>,
    step: &Value,
    rs: &mut RunState,
) -> Result<Value, (String, &'static str)> {
    let mode = jstr(step, "mode");
    if mode == "write" && (rs.taint == 1 || rs.ceil <= 1) {
        return Err(("E_POLICY_ASK_CEILING".into(), "NEEDS_YOU"));
    }
    let scope = scope.ok_or_else(|| sf("E_WF_WORKSPACE_UNAVAILABLE"))?;
    let rel =
        valid_rel_path(jstr(step, "relPath"), "relPath").map_err(|_| sf("E_WF_UNSAFE_PATH"))?;
    let workspace_root: PathBuf = scope
        .data_dir
        .join("bots")
        .join(&rs.bot_id)
        .join("workspace");
    let mut target: PathBuf = workspace_root.clone();
    for c in Path::new(&rel).components() {
        match c {
            Component::Normal(s) => target.push(s),
            _ => return Err(sf("E_WF_UNSAFE_PATH")),
        }
    }
    let Some(resolved_workspace) =
        af_protocol::policy::resolve_path_for_policy_strict(&workspace_root)
    else {
        return Err(sf("E_WF_UNSAFE_PATH"));
    };
    let login_dirs = (scope.protected_login_dirs)(&scope.data_dir, home);
    if af_protocol::policy::is_protected_write_target(&target.to_string_lossy(), &login_dirs) {
        return Err(sf("E_WF_UNSAFE_PATH"));
    }
    let Some(resolved_target) = af_protocol::policy::resolve_path_for_policy_strict(&target) else {
        return Err(sf("E_WF_UNSAFE_PATH"));
    };
    if af_protocol::policy::is_protected_write_target(
        &resolved_target.to_string_lossy(),
        &login_dirs,
    ) || !resolved_target.starts_with(&resolved_workspace)
    {
        return Err(sf("E_WF_UNSAFE_PATH"));
    }
    let ok = jstr(step, "outputKey").to_string();
    if mode == "read" {
        let raw = fs::read_to_string(&target).map_err(|_| sf("E_WF_FILE_READ_FAILED"))?;
        let (capped, bytes, trunc) = cap_value(Value::String(raw), MAX_HANDED_INPUT_BYTES);
        rs.state.insert(ok, capped);
        return Ok(json!({ "bytes": bytes, "truncated": trunc }));
    }
    if let Some(p) = target.parent() {
        fs::create_dir_all(p).map_err(|_| sf("E_WF_FILE_WRITE_FAILED"))?;
    }
    let txt = match rs.state.get(jstr(step, "contentFromStateKey")) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => serde_json::to_string(v).unwrap_or_default(),
        None => String::new(),
    };
    fs::write(&target, txt.as_bytes()).map_err(|_| sf("E_WF_FILE_WRITE_FAILED"))?;
    let out = json!({ "written": true, "bytes": txt.len() });
    rs.state.insert(ok, out.clone());
    Ok(out)
}

pub(crate) struct RunState {
    pub(crate) run_id: String,
    pub(crate) bot_id: String,
    pub(crate) wf_id: String,
    pub(crate) count: i64,
    pub(crate) comp: usize,
    pub(crate) cur: usize,
    pub(crate) seq: i64,
    pub(crate) state: Map<String, Value>,
    pub(crate) taint: i64,
    pub(crate) ceil: i64,
    pub(crate) policy_epoch: i64,
}

impl RunState {
    pub(crate) fn load(c: &Connection, rid: &str) -> Result<(Value, Self), DbError> {
        let q = "SELECT workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1";
        let Some(run) = c.query_row(q, [rid], row_to_workflow_run_json).optional()? else {
            return Err(nf("workflow_run_not_found", format!("Run {rid} not found")));
        };
        let raw_state = run
            .get("stateJson")
            .and_then(Value::as_str)
            .ok_or_else(|| cf("workflow_state_conflict", "Missing workflow state".into()))?;
        let expected_sha = run
            .get("stateSha256")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                cf(
                    "workflow_state_conflict",
                    "Missing workflow state hash".into(),
                )
            })?;
        if sha256_lower_hex(raw_state.as_bytes()) != expected_sha {
            return Err(cf(
                "workflow_state_conflict",
                "Workflow state hash mismatch".into(),
            ));
        }
        let state = serde_json::from_str::<Map<String, Value>>(raw_state)
            .map_err(|_| cf("workflow_state_conflict", "Invalid workflow state".into()))?;
        let count = run
            .get("stepCount")
            .and_then(Value::as_i64)
            .filter(|&n| n >= 1)
            .ok_or_else(|| cf("workflow_state_conflict", "Invalid step_count".into()))?;
        let comp = run
            .get("completedSteps")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= count as usize)
            .ok_or_else(|| cf("workflow_state_conflict", "Invalid completed_steps".into()))?;
        let cur = run
            .get("currentStepIndex")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= count as usize)
            .ok_or_else(|| {
                cf(
                    "workflow_state_conflict",
                    "Invalid current_step_index".into(),
                )
            })?;
        let seq = run
            .get("stateSeq")
            .and_then(Value::as_i64)
            .filter(|&n| n >= 0)
            .ok_or_else(|| cf("workflow_state_conflict", "Invalid state_seq".into()))?;
        let taint = run
            .get("taint")
            .and_then(Value::as_i64)
            .filter(|&n| matches!(n, 0 | 1))
            .ok_or_else(|| cf("workflow_state_conflict", "Invalid taint".into()))?;
        let ceil = run
            .get("authorityCeiling")
            .and_then(Value::as_i64)
            .filter(|&n| (0..=3).contains(&n))
            .ok_or_else(|| {
                cf(
                    "workflow_state_conflict",
                    "Invalid authority_ceiling".into(),
                )
            })?;
        let policy_epoch = run
            .get("policyEpoch")
            .and_then(Value::as_i64)
            .filter(|&n| n >= 1)
            .ok_or_else(|| cf("workflow_state_conflict", "Invalid policy_epoch".into()))?;
        let rs = Self {
            run_id: rid.into(),
            bot_id: jstr(&run, "botId").into(),
            wf_id: jstr(&run, "workflowId").into(),
            count,
            comp,
            cur,
            seq,
            state,
            taint,
            ceil,
            policy_epoch,
        };
        Ok((run, rs))
    }

    pub(crate) fn rec(
        &self,
        c: &Connection,
        idx: usize,
        k: &str,
        st: &str,
        out: &Value,
        tm: (i64, i64, i64),
    ) -> Result<(), DbError> {
        let os = serde_json::to_string(out)?;
        let (oh, r, i, (llm, s, e)) = (
            sha256_lower_hex(os.as_bytes()),
            &self.run_id,
            idx as i64,
            tm,
        );
        let att: i64 = c.query_row("SELECT COALESCE(MAX(attempt),0)+1 FROM workflow_step_executions WHERE workflow_run_id=?1 AND step_index=?2", params![r, i], |x| x.get(0))?;
        let iq = "INSERT INTO workflow_step_executions (workflow_run_id,step_index,attempt,kind,status,input_sha256,output_sha256,output_json,llm_calls,started_at,ended_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)";
        c.execute(iq, params![r, i, att, k, st, oh, oh, os, llm, s, e])?;
        Ok(())
    }

    pub(crate) fn save(
        &self,
        c: &Connection,
        st: &str,
        comp: usize,
        cur: usize,
        now: i64,
    ) -> Result<(), DbError> {
        let (s, (r, co, cu, sq)) = (
            serde_json::to_string(&self.state)?,
            (&self.run_id, comp as i64, cur as i64, self.seq),
        );
        let (sh, ta, ce) = (sha256_lower_hex(s.as_bytes()), self.taint, self.ceil);
        let q = "UPDATE workflow_runs SET status=?2,completed_steps=?3,current_step_index=?4,state_seq=state_seq+1,state_json=?5,state_sha256=?6,taint=MAX(taint,?7),authority_ceiling=CASE WHEN MAX(taint,?7)=1 THEN MIN(authority_ceiling,?8,1) ELSE MIN(authority_ceiling,?8) END,updated_at=?9 WHERE workflow_run_id=?1 AND state_seq=?10 AND status NOT IN ('SUCCEEDED','FAILED','CANCELLED')";
        if c.execute(q, params![r, st, co, cu, s, sh, ta, ce, now, sq])? != 1 {
            return Err(cf("workflow_state_conflict", format!("Run {r} conflicted")));
        }
        Ok(())
    }

    fn handoff(&self, c: &Connection, step: &Value, now: i64) -> Result<Value, DbError> {
        let (k, sn, ok) = (
            jstr(step, "kind"),
            jstr(step, "stepName"),
            step.get("outputKey").and_then(Value::as_str),
        );
        let (capped, _, _) = cap_value(Value::Object(self.state.clone()), MAX_HANDED_INPUT_BYTES);
        let mut goal = json!({ "stepIndex": self.cur, "stepName": sn, "kind": k, "outputKey": ok, "handedState": capped });
        for key in GOAL_KEYS {
            if let Some(v) = step.get(*key) {
                goal[*key] = v.clone();
            }
        }
        let (r, ci) = (&self.run_id, self.cur as i64);
        c.execute("UPDATE workflow_handoffs SET state='superseded',updated_at=?3 WHERE workflow_run_id=?1 AND step_index=?2 AND state IN ('queued','dispatched')", params![r, ci, now])?;
        let gn: i64 = c.query_row("SELECT COALESCE(MAX(generation),0)+1 FROM workflow_handoffs WHERE workflow_run_id=?1 AND step_index=?2", params![r, ci], |x| x.get(0))?;
        let (hid, sh) = (
            format!("hoff_{}", new_uuid()),
            sha256_lower_hex(format!("af_hoff_{}", new_uuid().replace('-', "")).as_bytes()),
        );
        let def_dl = match k {
            "ask_owner" => 1_800_000,
            "delegate_af" => 3_600_000,
            _ => 300_000,
        };
        let dl = now
            + step["deadlineMs"]
                .as_i64()
                .unwrap_or(def_dl)
                .clamp(1_000, 86_400_000);
        let gs = serde_json::to_string(&goal)?;
        let iq = "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'dispatched',NULL,NULL,?9,?9)";
        c.execute(iq, params![hid, r, ci, gn, k, sh, gs, dl, now])?;
        let out = json!({ "stepName": sn, "outputKey": ok, "handoffId": hid, "generation": gn });
        self.rec(c, self.cur, k, "waiting_handoff", &out, (0, now, now))?;
        Ok(json!({ "handoffId": hid, "generation": gn, "kind": k }))
    }
}

pub(crate) fn execute_steps(
    c: &Connection,
    files: Option<&FileStepScope>,
    rid: &str,
    steps: &[Value],
    now: i64,
    allow_delegate_af_handoff: bool,
) -> Result<(Value, Option<Value>, Option<String>), DbError> {
    let max_t = (steps.len() * 4).max(4) as i64;
    loop {
        let (run, mut rs) = RunState::load(c, rid)?;
        if matches!(jstr(&run, "status"), "SUCCEEDED" | "FAILED" | "CANCELLED") {
            return Ok((run, None, None));
        }
        if rs.seq >= max_t || rs.cur >= steps.len() {
            let (st, code) = if rs.seq >= max_t {
                ("FAILED", Some("E_WORKFLOW_MAX_ITERATIONS".into()))
            } else if rs.comp == steps.len() {
                ("SUCCEEDED", None)
            } else {
                ("FAILED", Some("E_WORKFLOW_INCOMPLETE_STEPS".into()))
            };
            rs.save(c, st, rs.comp, rs.cur, now)?;
            return Ok((RunState::load(c, rid)?.0, None, code));
        }
        let step = &steps[rs.cur];
        let (kind, sname) = (jstr(step, "kind"), jstr(step, "stepName").to_string());
        let okey = step["outputKey"].as_str().map(str::to_string);
        if kind == "delegate_af" && !allow_delegate_af_handoff && rs.taint == 0 && rs.ceil > 1 {
            return Err(delegate_af_unavailable());
        }
        if matches!(kind, "ai" | "review" | "ask_owner" | "delegate_af")
            && !(kind == "delegate_af" && (rs.taint == 1 || rs.ceil <= 1))
        {
            let pending = rs.handoff(c, step, now)?;
            rs.save(c, "WAITING_HANDOFF", rs.comp, rs.cur, now)?;
            return Ok((RunState::load(c, rid)?.0, Some(pending), None));
        }
        let (mut next_i, mut skip) = (rs.cur + 1, 0usize);
        let mut predicate_error = None;
        let res: Result<Value, (String, &'static str)> = match kind {
            "delegate_af" => Err(("E_POLICY_ASK_CEILING".into(), "NEEDS_YOU")),
            "check" => match eval_pred(&rs.state, &step["predicate"]) {
                Ok(ok) => {
                    if let Some(k) = &okey {
                        rs.state.insert(k.clone(), Value::Bool(ok));
                    }
                    if ok {
                        Ok(json!({ "passed": true }))
                    } else {
                        Err(sf("E_WORKFLOW_CHECK_FAILED"))
                    }
                }
                Err(e) => {
                    predicate_error = Some(e);
                    Err(sf(e.code()))
                }
            },
            "decide_rule" => match eval_pred(&rs.state, &step["predicate"]) {
                Err(e) => {
                    predicate_error = Some(e);
                    Err(sf(e.code()))
                }
                Ok(m) => {
                    let tgt = step[if m { "thenNextIndex" } else { "elseNextIndex" }]
                        .as_u64()
                        .unwrap_or(0) as usize;
                    match () {
                        () if tgt <= rs.cur || tgt > steps.len() => {
                            Err(sf("E_WORKFLOW_STEP_OUT_OF_RANGE"))
                        }
                        () if steps[rs.cur + 1..tgt]
                            .iter()
                            .any(|s| jstr(s, "kind") == "check") =>
                        {
                            Err(sf("E_WORKFLOW_CANNOT_SKIP_CHECK"))
                        }
                        () if steps[rs.cur + 1..tgt]
                            .iter()
                            .any(|s| jstr(s, "kind") == "delegate_af") =>
                        {
                            Err(sf("E_WORKFLOW_CANNOT_SKIP_DELEGATE"))
                        }
                        _ => {
                            skip = tgt - rs.cur - 1;
                            next_i = tgt;
                            Ok(
                                json!({ "matched": m, "nextStepIndex": next_i, "skippedCount": skip }),
                            )
                        }
                    }
                }
            },
            "tabular_query" => match execute_tabular_query(step, &rs.state) {
                Ok((full, sum)) => {
                    if let Some(k) = &okey {
                        rs.state.insert(k.clone(), full);
                    }
                    Ok(sum)
                }
                Err(c) => Err(sf(c)),
            },
            "file" => exec_file_step(files, step, &mut rs),
            "connector_read" => Err(sf("E_WF_CONNECTOR_CONTEXT_REQUIRED")),
            "code" if rs.taint == 1 || rs.ceil <= 1 => {
                Err(("E_POLICY_ASK_CEILING".into(), "NEEDS_YOU"))
            }
            "code" => Err(sf("E_WF_COMMAND_NOT_ALLOWED")),
            _ => Err(sf("E_WORKFLOW_STEP_INVALID")),
        };
        let mut out_v = match res {
            Ok(v) => v,
            Err((code, err_st)) => {
                let mut out = json!({ "stepName": sname, "errorCode": code });
                if let Some(e) = predicate_error {
                    out["message"] = json!(e.message());
                    out["stateKey"] = json!(jstr(&step["predicate"], "stateKey"));
                    out["op"] = json!(jstr(&step["predicate"], "op"));
                }
                rs.rec(c, rs.cur, kind, "failed", &out, (0, now, now))?;
                rs.save(c, err_st, rs.comp, rs.cur, now)?;
                return Ok((RunState::load(c, rid)?.0, None, Some(code)));
            }
        };
        if let Some(o) = out_v.as_object_mut() {
            o.insert("stepName".into(), json!(sname));
            if let Some(k) = &okey {
                o.insert("outputKey".into(), json!(k));
            }
        }
        if kind == "decide_rule" {
            for (si, sk) in steps.iter().enumerate().take(next_i).skip(rs.cur + 1) {
                rs.rec(
                    c,
                    si,
                    jstr(sk, "kind"),
                    "skipped",
                    &json!({ "stepName": jstr(sk, "stepName"), "skipped": true }),
                    (0, now, now),
                )?;
            }
        }
        let (nc, done) = (rs.comp + 1 + skip, next_i >= steps.len());
        let rst = if done && nc == steps.len() {
            "SUCCEEDED"
        } else if done {
            "FAILED"
        } else {
            "RUNNING"
        };
        rs.rec(c, rs.cur, kind, "succeeded", &out_v, (0, now, now))?;
        rs.save(c, rst, nc, next_i, now)?;
        if matches!(rst, "SUCCEEDED" | "FAILED") {
            return Ok((
                RunState::load(c, rid)?.0,
                None,
                (rst == "FAILED").then(|| "E_WORKFLOW_INCOMPLETE_STEPS".into()),
            ));
        }
    }
}

fn upsert_def_tx(
    conn: &Connection,
    bot_id: &str,
    wf_opt: Option<&str>,
    val: &Value,
    create: bool,
) -> Result<Value, DbError> {
    let obj = val.as_object().ok_or_else(|| bd("Body must be object"))?;
    let wf_id = match wf_opt {
        Some(id) => id.to_string(),
        None => match obj.get("workflowId").filter(|v| !v.is_null()) {
            Some(v) => valid_id(
                v.as_str().ok_or_else(|| bd("workflowId str"))?,
                "workflowId",
                128,
                false,
            )?,
            None => format!("wf_{}", &new_uuid().replace('-', "")[..12]),
        },
    };
    let now = now_millis();
    with_write_tx(conn, |tx| {
        let (bid, _) = bot_info(tx, bot_id)?;
        let (prev_ver, prev_sha, mut d): (Option<i64>, Option<String>, Map<String, Value>) =
            if create {
                if has_row(tx, "workflow_definitions", "workflow_id", &wf_id)? {
                    return Err(cf(
                        "workflow_definition_exists",
                        format!("Workflow {wf_id} exists"),
                    ));
                }
                (
                    None,
                    None,
                    serde_json::from_value(
                        json!({ "workflowId": wf_id, "version": 0, "botId": bid, "name": "", "description": "", "enabled": false, "trigger": { "type": "manual" }, "skillIds": [], "steps": [] }),
                    )?,
                )
            } else {
                let existing = get_def_json(tx, &bid, &wf_id)?;
                let pv = existing["version"].as_i64().unwrap_or(1);
                let ps = jstr(&existing, "definitionSha256").to_string();
                (
                    Some(pv),
                    Some(ps),
                    serde_json::from_value(existing["definition"].clone())?,
                )
            };
        if let Some(n) = opt_str(obj.get("name"), "name", 160, false)? {
            d.insert("name".into(), Value::String(n));
        } else if create {
            return Err(bd("name required"));
        }
        if let Some(ds) = opt_str(obj.get("description"), "description", 1_024, true)? {
            d.insert("description".into(), Value::String(ds));
        }
        if let Some(v) = obj.get("enabled").filter(|v| !v.is_null()) {
            d.insert(
                "enabled".into(),
                Value::Bool(v.as_bool().ok_or_else(|| bd("enabled bool"))?),
            );
        }
        let en = i64::from(d["enabled"].as_bool().unwrap_or(false));
        if create || en == 1 {
            check_estop(tx)?;
        }
        let mut bump = false;
        if let Some(v) = obj.get("trigger").filter(|v| !v.is_null()) {
            d.insert("trigger".into(), valid_trigger(v)?);
            bump = true;
        }
        if let Some(v) = obj.get("skillIds").filter(|v| !v.is_null()) {
            let a = v.as_array().ok_or_else(|| bd("skillIds array"))?;
            if a.len() > MAX_WORKFLOW_SKILLS {
                return Err(bd("too many skills"));
            }
            let mut list = Vec::with_capacity(a.len());
            for x in a {
                list.push(Value::String(
                    opt_str(Some(x), "skillIds", 128, false)?.ok_or_else(|| bd("skill"))?,
                ));
            }
            d.insert("skillIds".into(), Value::Array(list));
            bump = true;
        }
        if let Some(v) = obj.get("steps").filter(|v| !v.is_null()) {
            d.insert(
                "steps".into(),
                Value::Array(validate_steps(
                    v.as_array().ok_or_else(|| bd("steps array"))?,
                )?),
            );
            bump = true;
        } else if create {
            return Err(bd("steps required"));
        } else {
            validate_steps(d["steps"].as_array().map(Vec::as_slice).unwrap_or(&[]))?;
        }
        let ver = if create {
            1
        } else {
            d["version"].as_i64().unwrap_or(1) + i64::from(bump)
        };
        d.insert("version".into(), json!(ver));
        let def_v = Value::Object(d);
        let (ds, ts, ks) = (
            serde_json::to_string(&def_v)?,
            serde_json::to_string(&def_v["trigger"])?,
            serde_json::to_string(&def_v["skillIds"])?,
        );
        let (sh, nm, dsc) = (
            sha256_lower_hex(ds.as_bytes()),
            jstr(&def_v, "name").to_string(),
            jstr(&def_v, "description").to_string(),
        );
        let q = if create {
            "INSERT INTO workflow_definitions (workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)"
        } else {
            "UPDATE workflow_definitions SET version=?3,definition_sha256=?4,name=?5,description=?6,enabled=?7,trigger_json=?8,skill_ids_json=?9,definition_json=?10,updated_at=?11 WHERE workflow_id=?1 AND bot_id=?2"
        };
        tx.execute(
            q,
            params![wf_id, bid, ver, sh, nm, dsc, en, ts, ks, ds, now],
        )?;
        if !create && (prev_ver != Some(ver) || prev_sha.as_deref() != Some(sh.as_str())) {
            invalidate_pending_handoffs_on_def_change(tx, &bid, &wf_id, now)?;
        }
        personal::invalidate_definition(tx, &bid, &wf_id, Some(&sh))?;
        let ev_n = if create {
            "workflow.definition.created"
        } else {
            "workflow.definition.updated"
        };
        let ev =
            json!({ "workflowId": wf_id, "botId": bid, "version": ver, "definitionSha256": sh });
        append_event_on_conn(tx, None, ev_n, &ev)?;
        get_def_json(tx, &bid, &wf_id)
    })
}

impl DeskDb {
    pub fn list_bot_workflow_definitions(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.with_conn(|c| {
            let (bid, _) = bot_info(c, bot_id)?;
            let mut s = c.prepare(&format!("SELECT {DEF_COLS} FROM workflow_definitions WHERE bot_id=?1 ORDER BY updated_at DESC,workflow_id ASC"))?;
            Ok(s.query_map([&bid], def_row_to_json)?.collect::<Result<Vec<_>, _>>()?)
        })
    }
    pub fn get_bot_workflow_definition(&self, bot_id: &str, wf_id: &str) -> Result<Value, DbError> {
        self.with_conn(|c| get_def_json(c, &bot_info(c, bot_id)?.0, wf_id))
    }
    pub fn get_validated_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| {
            let (bid, _) = bot_info(c, bot_id)?;
            Ok(load_validated_def_on_conn(c, &bid, wf_id)?.0)
        })
    }
    pub fn create_bot_workflow_definition(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| upsert_def_tx(c, bot_id, None, body, true))
    }
    pub fn update_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| upsert_def_tx(c, bot_id, Some(wf_id), patch, false))
    }

    pub fn delete_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        self.with_conn(|c| {
            with_write_tx(c, |tx| {
                let (bid, _) = bot_info(tx, bot_id)?;
                let n = tx.execute(
                    "DELETE FROM workflow_definitions WHERE workflow_id=?1 AND bot_id=?2",
                    params![wf_id, bid],
                )?;
                if n == 0 {
                    return Err(nf(
                        "workflow_not_found",
                        format!("Workflow {wf_id} not found"),
                    ));
                }
                invalidate_pending_handoffs_on_def_change(tx, &bid, wf_id, now_millis())?;
                personal::invalidate_definition(tx, &bid, wf_id, None)?;
                let ev = json!({ "workflowId": wf_id, "botId": bid });
                append_event_on_conn(tx, None, "workflow.definition.deleted", &ev)?;
                Ok(json!({ "ok": true, "workflowId": wf_id }))
            })
        })
    }

    pub fn dry_run_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        let def = self.get_validated_bot_workflow_definition(bot_id, wf_id)?;
        let bid = jstr(&def, "botId");
        let steps = def["definition"]["steps"]
            .as_array()
            .ok_or_else(|| bd("steps array required"))?;
        let (mut planned, mut approvals) = (Vec::with_capacity(steps.len()), Vec::new());
        for (idx, step) in steps.iter().enumerate() {
            let (k, req) = (
                jstr(step, "kind"),
                matches!(jstr(step, "kind"), "ask_owner" | "review" | "delegate_af"),
            );
            let lbl = opt_str(step.get("approvalLabel"), "approvalLabel", 200, true)
                .ok()
                .flatten()
                .filter(|s| !s.is_empty())
                .or_else(|| match k {
                    "ask_owner" | "review" => Some("승인/거절 필요".into()),
                    "delegate_af" => Some("코딩 위임 실행 승인".into()),
                    _ => None,
                });
            let e = json!({ "stepIndex": idx, "stepName": jstr(step, "stepName"), "kind": k, "requiresApproval": req, "approvalLabel": lbl });
            if req {
                approvals.push(e.clone());
            }
            planned.push(e);
        }
        Ok(
            json!({ "dryRun": true, "workflowId": wf_id, "botId": bid, "stepsPlanned": planned, "wouldRequireApproval": approvals }),
        )
    }

    pub(crate) fn file_step_scope(&self) -> Option<FileStepScope> {
        Some(FileStepScope {
            data_dir: self.data_dir()?.to_path_buf(),
            protected_login_dirs: self.protected_login_dirs?,
        })
    }

    pub fn start_bot_workflow_run(
        &self,
        bot_id: &str,
        wf_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.start_bot_workflow_run_inner(bot_id, wf_id, body, false)
    }

    pub fn start_bot_workflow_run_with_delegate_af(
        &self,
        bot_id: &str,
        wf_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.start_bot_workflow_run_inner(bot_id, wf_id, body, true)
    }

    fn start_bot_workflow_run_inner(
        &self,
        bot_id: &str,
        wf_id: &str,
        body: &Value,
        allow_delegate_af_handoff: bool,
    ) -> Result<Value, DbError> {
        let obj = body.as_object().ok_or_else(|| br("Run payload object"))?;
        let init = match obj.get("initialState") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            _ => return Err(br("initialState object")),
        };
        reject_reserved_bot_run_id_in_state(&init, br)?;
        let taint = obj
            .get("taint")
            .filter(|v| !v.is_null())
            .map(|v| {
                v.as_i64()
                    .filter(|n| matches!(n, 0 | 1))
                    .ok_or_else(|| br("taint 0|1"))
            })
            .transpose()?
            .unwrap_or(0);
        let req_c = obj
            .get("authorityCeiling")
            .filter(|v| !v.is_null())
            .map(|v| {
                v.as_i64()
                    .filter(|n| (0..=3).contains(n))
                    .ok_or_else(|| br("authorityCeiling"))
            })
            .transpose()?
            .unwrap_or(3);
        let ceil = if taint == 1 { req_c.min(1) } else { req_c };
        let rid = match obj.get("workflowRunId").filter(|v| !v.is_null()) {
            Some(v) => valid_id(
                v.as_str().ok_or_else(|| br("workflowRunId str"))?,
                "workflowRunId",
                128,
                true,
            )?,
            None => format!("wfr_{}", &new_uuid().replace('-', "")[..12]),
        };
        let files = self.file_step_scope();
        self.with_conn(|c| with_write_tx(c, |tx| {
            let now = now_millis();
            check_estop(tx)?;
            let (bid, bot_ep) = bot_info(tx, bot_id)?;
            let ep = effective_policy_epoch(tx, bot_ep)?;
            let (def, steps) = load_validated_def_on_conn(tx, &bid, wf_id)?;
            if steps.iter().any(|s| s["kind"] == "connector_read") {
                return Err(br("Use the authorized workflow read route"));
            }
            if !allow_delegate_af_handoff && taint == 0 && ceil > 1 && steps.iter().any(|s| jstr(s, "kind") == "delegate_af") {
                return Err(delegate_af_unavailable());
            }
            if has_row(tx, "workflow_runs", "workflow_run_id", &rid)? { return Err(cf("workflow_run_exists", format!("Run {rid} exists"))); }
            let is = serde_json::to_string(&Value::Object(init))?;
            let (ver, sha, ish, sc) = (def["version"].as_i64().unwrap_or(1), jstr(&def, "definitionSha256"), sha256_lower_hex(is.as_bytes()), steps.len() as i64);
            let q = "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,'PENDING',?6,0,0,0,?7,?8,?9,?10,?11,?12,?12)";
            tx.execute(q, params![rid, wf_id, ver, sha, bid, sc, is, ish, taint, ceil, ep, now])?;
            let (rj, pending, fail_code) = execute_steps(tx, files.as_ref(), &rid, &steps, now, allow_delegate_af_handoff)?;
            let llm: i64 = tx.query_row("SELECT COALESCE(SUM(llm_calls),0) FROM workflow_step_executions WHERE workflow_run_id=?1", [&rid], |r| r.get(0))?;
            let ev = json!({ "workflowRunId": rid, "botId": bid, "workflowId": wf_id, "status": rj["status"] });
            append_event_on_conn(tx, None, "workflow.run.created", &ev)?;
            let mut outcome = json!({ "run": rj, "totalLlmCalls": llm });
            if let Some(h) = pending { outcome["pendingHandoff"] = h; }
            if let Some(c) = fail_code { outcome["failureCode"] = Value::String(c); }
            Ok(json!({ "workflowRun": rj, "outcome": outcome }))
        }))
    }

    pub fn complete_workflow_handoff_and_advance(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
    ) -> Result<Value, DbError> {
        let files = self.file_step_scope();
        self.complete_workflow_handoff_with_now(
            run_id,
            handoff_id,
            output,
            files.as_ref(),
            now_millis,
            false,
        )
    }

    pub fn complete_workflow_handoff_and_advance_with_delegate_af(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
    ) -> Result<Value, DbError> {
        let files = self.file_step_scope();
        self.complete_workflow_handoff_with_now(
            run_id,
            handoff_id,
            output,
            files.as_ref(),
            now_millis,
            true,
        )
    }

    fn complete_workflow_handoff_with_now<F: Fn() -> i64>(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
        files: Option<&FileStepScope>,
        now_fn: F,
        allow_delegate_af_handoff: bool,
    ) -> Result<Value, DbError> {
        let Some(approved) = output.get("approved").and_then(Value::as_bool) else {
            return Err(DbError::InvalidInput {
                code: "invalid_workflow_handoff",
                message: "Field `approved` (boolean) is required".into(),
            });
        };
        let expected_gen = match output.get("generation") {
            None | Some(Value::Null) => None,
            Some(v) => {
                Some(
                    v.as_i64()
                        .filter(|&g| g >= 1)
                        .ok_or_else(|| DbError::InvalidInput {
                            code: "invalid_workflow_handoff",
                            message: "Field `generation` must be a positive integer".into(),
                        })?,
                )
            }
        };
        let decision = af_protocol::policy::step_approval_decision(approved);
        let (capped, _, _) = cap_value(output.clone(), MAX_HANDED_INPUT_BYTES);
        let os = serde_json::to_string(&capped)?;
        self.with_conn(|c| with_write_tx(c, |tx| {
            let now = now_fn();
            check_estop(tx)?;
            let q = "SELECT state,step_index,generation,kind,goal_json,deadline_at,created_at FROM workflow_handoffs WHERE handoff_id=?1 AND workflow_run_id=?2 LIMIT 1";
            let row: Option<(String, i64, i64, String, String, i64, i64)> = tx
                .query_row(q, params![handoff_id, run_id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                })
                .optional()?;
            let Some((h_st, s_idx, gen_n, kind, goal_json, deadline_at, h_cr)) = row else {
                return Err(nf(
                    "handoff_not_found",
                    format!("Handoff {handoff_id} not found"),
                ));
            };
            let (run, mut rs) = RunState::load(tx, run_id)?;
            let run_status = jstr(&run, "status");
            if matches!(run_status, "SUCCEEDED" | "FAILED" | "CANCELLED") {
                return Err(cf(
                    "workflow_run_terminal",
                    format!("Run {run_id} terminal"),
                ));
            }
            match h_st.as_str() {
                "queued" | "dispatched" => {}
                "superseded" => {
                    return Err(cf(
                        "handoff_stale_generation",
                        format!("Handoff {handoff_id} is superseded"),
                    ));
                }
                "expired" => {
                    return Err(cf(
                        "handoff_expired",
                        format!("Handoff {handoff_id} is expired"),
                    ));
                }
                _ => {
                    return Err(cf(
                        "handoff_already_completed",
                        format!("Handoff {handoff_id} is {h_st}"),
                    ));
                }
            }
            if !matches!(run_status, "WAITING_HANDOFF" | "RUNNING") {
                return Err(cf(
                    "workflow_run_not_waiting_handoff",
                    format!("Run {run_id} is {run_status}"),
                ));
            }
            if deadline_at <= now {
                return Err(cf(
                    "handoff_expired",
                    format!("Handoff {handoff_id} expired"),
                ));
            }
            if usize::try_from(s_idx).ok() != Some(rs.cur) {
                return Err(cf(
                    "handoff_stale_step",
                    format!(
                        "Handoff {handoff_id} step {s_idx} does not match current step {}",
                        rs.cur
                    ),
                ));
            }
            let latest_gen: i64 = tx.query_row(
                "SELECT COALESCE(MAX(generation),0) FROM workflow_handoffs WHERE workflow_run_id=?1 AND step_index=?2",
                params![run_id, s_idx],
                |r| r.get(0),
            )?;
            if gen_n < latest_gen {
                return Err(cf(
                    "handoff_stale_generation",
                    format!(
                        "Handoff {handoff_id} generation {gen_n} is behind latest generation {latest_gen}"
                    ),
                ));
            }
            if let Some(exp_gen) = expected_gen
                && exp_gen != gen_n
            {
                return Err(cf(
                    "handoff_stale_generation",
                    format!(
                        "Expected generation {exp_gen} does not match handoff generation {gen_n}"
                    ),
                ));
            }
            let bot = get_bot_on_conn(tx, &rs.bot_id)?;
            let bot_state = jstr(&bot, "state");
            if bot_state == "estopped" {
                return Err(DbError::Forbidden {
                    code: "estop_active",
                    message: "Bot is estopped".into(),
                });
            }
            if bot_state == "archived" {
                return Err(cf("bot_archived", format!("Bot {} is archived", rs.bot_id)));
            }
            if bot_state.eq_ignore_ascii_case("paused") {
                return Err(cf("scope_paused", format!("Bot {} is paused", rs.bot_id)));
            }
            let bot_epoch = bot["policyEpoch"].as_i64().unwrap_or(1).max(1);
            let current_epoch = effective_policy_epoch(tx, bot_epoch)?;
            if current_epoch != rs.policy_epoch {
                return Err(cf(
                    "stale_policy_epoch",
                    format!(
                        "Run {run_id} policy epoch {} does not match effective policy epoch {current_epoch}",
                        rs.policy_epoch
                    ),
                ));
            }
            let steps = load_pinned_workflow_steps_on_conn(tx, &run, &rs)?;
            validate_handoff_matches_step(&steps, rs.cur, &kind, &goal_json)?;
            if kind == "delegate_af" && decision.advances() {
                return Err(delegate_af_unavailable());
            }
            let uq = "UPDATE workflow_handoffs SET state='consumed',result_json=?3,updated_at=?4 WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?5 AND generation=?6 AND deadline_at>?4 AND state IN ('queued','dispatched')";
            let updated = tx.execute(uq, params![handoff_id, run_id, os, now, s_idx, gen_n])?;
            if updated != 1 {
                return Err(cf(
                    "handoff_already_completed",
                    format!("Handoff {handoff_id} already consumed"),
                ));
            }
            rs.state.insert("lastHandoffOutput".into(), capped.clone());
            let step_idx = rs.cur;
            if !decision.advances() {
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded',updated_at=?2 WHERE workflow_run_id=?1 AND state IN ('queued','dispatched')",
                    params![run_id, now],
                )?;
                let sname = steps
                    .get(step_idx)
                    .map(|s| jstr(s, "stepName"))
                    .unwrap_or("");
                let okey = steps
                    .get(step_idx)
                    .and_then(|s| s["outputKey"].as_str())
                    .map(str::to_string);
                if let Some(ok) = &okey {
                    rs.state.insert(ok.clone(), capped.clone());
                }
                let out = json!({ "stepName": sname, "outputKey": okey, "approved": false, "result": capped });
                rs.rec(tx, step_idx, &kind, decision.step_status(), &out, (0, h_cr, now))?;
                rs.save(tx, "CANCELLED", rs.comp, rs.cur, now)?;
            } else {
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded',updated_at=?3 WHERE workflow_run_id=?1 AND step_index=?2 AND state IN ('queued','dispatched')",
                    params![run_id, s_idx, now],
                )?;
                let sname = steps.get(rs.cur).map(|s| jstr(s, "stepName")).unwrap_or("");
                let okey = steps.get(rs.cur).and_then(|s| s["outputKey"].as_str()).map(str::to_string);
                if let Some(ok) = &okey { rs.state.insert(ok.clone(), capped.clone()); }
                let out = json!({ "stepName": sname, "outputKey": okey, "result": capped });
                rs.rec(tx, rs.cur, &kind, decision.step_status(), &out, (i64::from(matches!(kind.as_str(), "ai" | "review")), h_cr, now))?;
                let (ni, nc) = (rs.cur + 1, (rs.comp + 1).min(steps.len()));
                let done = ni >= steps.len() && nc == steps.len();
                rs.save(tx, if done { "SUCCEEDED" } else { "RUNNING" }, nc, ni, now)?;
                if !done {
                    execute_steps(tx, files, run_id, &steps, now, allow_delegate_af_handoff)?;
                }
            }
            let ev = json!({
                "workflowRunId": run_id,
                "handoffId": handoff_id,
                "stepIndex": s_idx,
                "generation": gen_n,
                "kind": kind,
                "approved": approved,
                "stepStatus": decision.step_status(),
            });
            append_event_on_conn(tx, None, "workflow.handoff.completed", &ev)?;
            Ok(())
        }))?;
        self.list_workflow_steps(run_id)
    }

    pub fn approve_workflow_af_delegation(
        &self,
        input: &WorkflowAfDelegationInput,
    ) -> Result<WorkflowAfDelegationStarted, DbError> {
        let actor = input.actor.trim();
        if actor.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_workflow_handoff",
                message: "actor is required".into(),
            });
        }
        if input.generation < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_workflow_handoff",
                message: "Field `generation` must be a positive integer".into(),
            });
        }
        let create_run_id = input.create.run_id.trim();
        let create_step_id = input.create.step_id.trim();
        if create_run_id.is_empty()
            || create_step_id.is_empty()
            || create_run_id == input.workflow_run_id.trim()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_af_delegation",
                message:
                    "Delegation requires a dedicated runId and stepId distinct from workflowRunId"
                        .into(),
            });
        }
        if input.create.status.trim() != AF_DELEGATION_STATUS_PENDING
            || input.create.af_run_id.is_some()
            || input.create.taint
        {
            return Err(DbError::InvalidInput {
                code: "invalid_af_delegation",
                message: "Workflow delegation must start PENDING, untainted, and without afRunId"
                    .into(),
            });
        }
        let expected_req_id = af_protocol::af_delegation_request_id(create_run_id, create_step_id);
        if input.create.request_id.trim() != expected_req_id {
            return Err(DbError::InvalidInput {
                code: "invalid_af_delegation_request_id",
                message: "requestId must be the UUIDv5 of runId and stepId".into(),
            });
        }
        let wf_run_id = input.workflow_run_id.trim();
        let handoff_id = input.handoff_id.trim();
        self.with_conn(|c| {
            with_write_tx(c, |tx| {
                let now = now_millis();
                check_estop(tx)?;
                let q = "SELECT state,step_index,generation,kind,goal_json,deadline_at \
                         FROM workflow_handoffs WHERE handoff_id=?1 AND workflow_run_id=?2 LIMIT 1";
                let row: Option<(String, i64, i64, String, String, i64)> = tx
                    .query_row(q, params![handoff_id, wf_run_id], |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    })
                    .optional()?;
                let Some((h_st, s_idx, gen_n, kind, goal_json, deadline_at)) = row else {
                    return Err(nf(
                        "handoff_not_found",
                        format!("Handoff {handoff_id} not found"),
                    ));
                };
                let (run, rs) = RunState::load(tx, wf_run_id)?;
                let run_status = jstr(&run, "status");
                if matches!(run_status, "SUCCEEDED" | "FAILED" | "CANCELLED") {
                    return Err(cf(
                        "workflow_run_terminal",
                        format!("Run {wf_run_id} terminal"),
                    ));
                }
                match h_st.as_str() {
                    "queued" | "dispatched" => {}
                    "superseded" => {
                        return Err(cf(
                            "handoff_stale_generation",
                            format!("Handoff {handoff_id} is superseded"),
                        ));
                    }
                    "expired" => {
                        return Err(cf(
                            "handoff_expired",
                            format!("Handoff {handoff_id} is expired"),
                        ));
                    }
                    _ => {
                        return Err(cf(
                            "handoff_already_completed",
                            format!("Handoff {handoff_id} is {h_st}"),
                        ));
                    }
                }
                if run_status != "WAITING_HANDOFF" {
                    return Err(cf(
                        "workflow_run_not_waiting_handoff",
                        format!("Run {wf_run_id} is {run_status}"),
                    ));
                }
                if deadline_at <= now {
                    return Err(cf(
                        "handoff_expired",
                        format!("Handoff {handoff_id} expired"),
                    ));
                }
                if usize::try_from(s_idx).ok() != Some(rs.cur) {
                    return Err(cf(
                        "handoff_stale_step",
                        format!(
                            "Handoff {handoff_id} step {s_idx} does not match current step {}",
                            rs.cur
                        ),
                    ));
                }
                let latest_gen = latest_handoff_generation_on_conn(tx, wf_run_id, s_idx)?;
                if gen_n < latest_gen || input.generation != gen_n {
                    return Err(cf(
                        "handoff_stale_generation",
                        format!(
                            "Handoff {handoff_id} generation {gen_n} does not match expected {} / latest {latest_gen}",
                            input.generation
                        ),
                    ));
                }
                if kind != "delegate_af" {
                    return Err(DbError::InvalidInput {
                        code: "invalid_workflow_handoff",
                        message: format!("Expected delegate_af handoff, got {kind}"),
                    });
                }
                let bot = get_bot_on_conn(tx, &rs.bot_id)?;
                let bot_state = jstr(&bot, "state");
                if bot_state == "estopped" {
                    return Err(DbError::Forbidden {
                        code: "estop_active",
                        message: "Bot is estopped".into(),
                    });
                }
                if bot_state == "archived" {
                    return Err(cf("bot_archived", format!("Bot {} is archived", rs.bot_id)));
                }
                if bot_state.eq_ignore_ascii_case("paused") {
                    return Err(cf("scope_paused", format!("Bot {} is paused", rs.bot_id)));
                }
                let bot_epoch = bot["policyEpoch"].as_i64().unwrap_or(1).max(1);
                let current_epoch = effective_policy_epoch(tx, bot_epoch)?;
                if current_epoch != rs.policy_epoch {
                    return Err(cf(
                        "stale_policy_epoch",
                        format!(
                            "Run {wf_run_id} policy epoch {} does not match effective policy epoch {current_epoch}",
                            rs.policy_epoch
                        ),
                    ));
                }
                let steps = load_pinned_workflow_steps_on_conn(tx, &run, &rs)?;
                validate_handoff_matches_step(&steps, rs.cur, &kind, &goal_json)?;
                if rs.taint != 0 || rs.ceil <= 1 {
                    return Err(cf(
                        "E_POLICY_ASK_CEILING",
                        "Workflow run authority ceiling forbids coding delegation".into(),
                    ));
                }
                let step = &steps[rs.cur];
                let pinned_repo = step
                    .get("repoId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| cf("handoff_stale_step", "Pinned step missing repoId".into()))?;
                let pinned_task = step
                    .get("taskSummary")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        cf("handoff_stale_step", "Pinned step missing taskSummary".into())
                    })?;
                if input.create.bot_id.trim() != rs.bot_id
                    || input.create.repo_id.trim() != pinned_repo
                    || input.create.task != pinned_task
                {
                    return Err(cf(
                        "handoff_stale_step",
                        "Delegation input does not match pinned workflow step".into(),
                    ));
                }
                let ceiling = AutonomyLevel::from_u8(rs.ceil.clamp(0, 3) as u8);
                let policy = evaluate_af_delegation_policy_on_conn(
                    tx,
                    &rs.bot_id,
                    pinned_repo,
                    false,
                    ceiling,
                )?;
                if matches!(policy.effect, DecisionEffect::Deny) {
                    return Err(DbError::Forbidden {
                        code: "af_delegation_policy_denied",
                        message: "Coding delegation is denied by bot policy".into(),
                    });
                }
                let payload_sha256 = af_delegate_payload_sha256(pinned_repo, pinned_task);
                let created_approval = create_bot_approval_bound_on_tx(
                    tx,
                    &CreateBotApprovalBoundInput {
                        bot_id: &rs.bot_id,
                        run_id: create_run_id,
                        action_id: create_step_id,
                        action_class: "af_delegate",
                        reversible: false,
                        tainted: false,
                        payload_sha256: &payload_sha256,
                        ttl_sec: 600,
                        channel: None,
                    },
                    now,
                )?;
                let approval_id = created_approval["approvalId"]
                    .as_str()
                    .ok_or_else(|| cf("workflow_state_conflict", "Missing approvalId".into()))?
                    .to_string();
                let approval_epoch = created_approval["policyEpoch"].as_i64().unwrap_or(bot_epoch);
                approve_bot_approval_only_on_tx(tx, &rs.bot_id, &approval_id, actor, now)?;
                let consume = AfDelegationApprovalConsume {
                    approval_id,
                    actor: actor.to_string(),
                    payload_sha256,
                    policy_epoch: approval_epoch,
                };
                let delegation = submit_af_delegation_on_conn(
                    tx,
                    &input.create,
                    Some(&input.submit_json),
                    Some(&consume),
                )??;
                let def_sha = jstr(&run, "definitionSha256");
                tx.execute(
                    "INSERT INTO workflow_af_delegations \
                     (workflow_run_id,step_index,generation,definition_sha256,handoff_id,delegation_id,created_at,updated_at) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?7)",
                    params![
                        wf_run_id,
                        s_idx,
                        gen_n,
                        def_sha,
                        handoff_id,
                        delegation.delegation_id,
                        now
                    ],
                )?;
                let result_json = serde_json::to_string(&json!({
                    "approved": true,
                    "delegationId": delegation.delegation_id,
                    "requestId": delegation.request_id,
                }))?;
                let consumed = tx.execute(
                    "UPDATE workflow_handoffs \
                     SET state='consumed', result_json=?3, updated_at=?4 \
                     WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?5 \
                       AND generation=?6 AND deadline_at>?4 AND state IN ('queued','dispatched')",
                    params![handoff_id, wf_run_id, result_json, now, s_idx, gen_n],
                )?;
                if consumed != 1 {
                    return Err(cf(
                        "handoff_already_completed",
                        format!("Handoff {handoff_id} already consumed"),
                    ));
                }
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded', updated_at=?3 \
                     WHERE workflow_run_id=?1 AND step_index=?2 AND state IN ('queued','dispatched')",
                    params![wf_run_id, s_idx, now],
                )?;
                let updated_run = tx.execute(
                    "UPDATE workflow_runs \
                     SET status='RUNNING', state_seq=state_seq+1, updated_at=?2 \
                     WHERE workflow_run_id=?1 AND status='WAITING_HANDOFF' \
                       AND current_step_index=?3 AND completed_steps=?4 \
                       AND state_seq=?5 AND definition_sha256=?6",
                    params![
                        wf_run_id,
                        now,
                        rs.cur as i64,
                        rs.comp as i64,
                        rs.seq,
                        def_sha
                    ],
                )?;
                if updated_run != 1 {
                    return Err(cf(
                        "workflow_state_conflict",
                        format!("Run {wf_run_id} state conflicted during delegation approval"),
                    ));
                }
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.handoff.completed",
                    &json!({
                        "workflowRunId": wf_run_id,
                        "handoffId": handoff_id,
                        "stepIndex": s_idx,
                        "generation": gen_n,
                        "kind": "delegate_af",
                        "approved": true,
                        "delegationId": delegation.delegation_id,
                    }),
                )?;
                let mut wf_run = tx.query_row(
                    "SELECT workflow_run_id, workflow_id, definition_version, definition_sha256, bot_id, \
                     status, step_count, completed_steps, current_step_index, state_seq, state_json, \
                     state_sha256, taint, authority_ceiling, policy_epoch, created_at, updated_at \
                     FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1",
                    [wf_run_id],
                    row_to_workflow_run_json,
                )?;
                attach_workflow_delegation_progress_on_conn(tx, std::slice::from_mut(&mut wf_run))?;
                Ok(WorkflowAfDelegationStarted {
                    delegation,
                    workflow_run: wf_run,
                })
            })
        })
    }

    pub fn resume_workflow_after_verified_delegation(
        &self,
        workflow_run_id: &str,
        expected_state_seq: i64,
    ) -> Result<Value, DbError> {
        let files = self.file_step_scope();
        self.with_conn(|c| {
            with_write_tx(c, |tx| {
                let now = now_millis();
                check_estop(tx)?;
                let (run, rs) = RunState::load(tx, workflow_run_id)?;
                if jstr(&run, "status") != "RUNNING" || rs.seq != expected_state_seq {
                    return Err(cf(
                        "workflow_state_conflict",
                        format!("Workflow run {workflow_run_id} is not awaiting resume at seq {expected_state_seq}"),
                    ));
                }
                if rs.cur == 0 || rs.cur as i64 >= rs.count {
                    return Err(cf(
                        "workflow_state_conflict",
                        format!("Workflow run {workflow_run_id} has no resumable step"),
                    ));
                }
                let prev_step = (rs.cur - 1) as i64;
                let has_verified_prev: bool = tx.query_row(
                    "SELECT EXISTS( \
                        SELECT 1 FROM workflow_af_delegations AS l \
                        JOIN af_delegations AS d ON d.delegation_id = l.delegation_id \
                        JOIN af_run_seals AS s ON s.delegation_id = l.delegation_id \
                        JOIN workflow_step_executions AS e \
                          ON e.workflow_run_id = l.workflow_run_id \
                         AND e.step_index = l.step_index \
                         AND e.kind = 'delegate_af' \
                         AND e.status = 'succeeded' \
                        WHERE l.workflow_run_id = ?1 \
                          AND l.step_index = ?2 \
                          AND d.status = 'DONE_VERIFIED' \
                          AND s.step_id = d.step_id \
                          AND s.repo_id = d.repo_id \
                          AND s.af_run_id = d.af_run_id \
                          AND s.run_done_event_sha256 = d.run_done_event_sha256 \
                          AND s.tamper_verdict_sha256 = d.tamper_verdict_sha256 \
                    )",
                    params![workflow_run_id, prev_step],
                    |r| r.get(0),
                )?;
                if !has_verified_prev {
                    return Err(cf(
                        "workflow_state_conflict",
                        format!("Previous step {prev_step} is not a verified delegation"),
                    ));
                }
                let cur_started: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM workflow_step_executions WHERE workflow_run_id=?1 AND step_index=?2) \
                     OR EXISTS(SELECT 1 FROM workflow_handoffs WHERE workflow_run_id=?1 AND step_index=?2)",
                    params![workflow_run_id, rs.cur as i64],
                    |r| r.get(0),
                )?;
                if cur_started {
                    return Err(cf(
                        "workflow_state_conflict",
                        format!("Current step {} has already started", rs.cur),
                    ));
                }
                let bot = get_bot_on_conn(tx, &rs.bot_id)?;
                let bot_state = jstr(&bot, "state");
                if bot_state == "estopped" {
                    return Err(DbError::Forbidden {
                        code: "estop_active",
                        message: "Bot is estopped".into(),
                    });
                }
                if bot_state != "active" {
                    return Err(cf("bot_not_active", format!("Bot {} is {bot_state}", rs.bot_id)));
                }
                let bot_epoch = bot["policyEpoch"].as_i64().unwrap_or(1).max(1);
                let current_epoch = effective_policy_epoch(tx, bot_epoch)?;
                if current_epoch != rs.policy_epoch {
                    return Err(cf(
                        "stale_policy_epoch",
                        format!(
                            "Run {workflow_run_id} policy epoch {} does not match effective policy epoch {current_epoch}",
                            rs.policy_epoch
                        ),
                    ));
                }
                let steps = load_pinned_workflow_steps_on_conn(tx, &run, &rs)?;
                execute_steps(tx, files.as_ref(), workflow_run_id, &steps, now, true)?;
                Ok(())
            })
        })?;
        self.list_workflow_steps(workflow_run_id)
    }

    pub fn list_workflows_awaiting_verified_step_resume(
        &self,
    ) -> Result<Vec<(String, i64)>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT r.workflow_run_id, r.state_seq \
                 FROM workflow_runs AS r \
                 WHERE r.status = 'RUNNING' \
                   AND r.current_step_index >= 1 \
                   AND r.current_step_index < r.step_count \
                   AND EXISTS ( \
                       SELECT 1 FROM workflow_af_delegations AS l \
                       JOIN af_delegations AS d ON d.delegation_id = l.delegation_id \
                       JOIN af_run_seals AS s ON s.delegation_id = l.delegation_id \
                       JOIN workflow_step_executions AS e \
                         ON e.workflow_run_id = l.workflow_run_id \
                        AND e.step_index = l.step_index \
                        AND e.kind = 'delegate_af' \
                        AND e.status = 'succeeded' \
                       WHERE l.workflow_run_id = r.workflow_run_id \
                         AND l.step_index = r.current_step_index - 1 \
                         AND d.status = 'DONE_VERIFIED' \
                         AND s.step_id = d.step_id \
                         AND s.repo_id = d.repo_id \
                         AND s.af_run_id = d.af_run_id \
                         AND s.run_done_event_sha256 = d.run_done_event_sha256 \
                         AND s.tamper_verdict_sha256 = d.tamper_verdict_sha256 \
                   ) \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM workflow_step_executions AS e2 \
                       WHERE e2.workflow_run_id = r.workflow_run_id \
                         AND e2.step_index = r.current_step_index \
                   ) \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM workflow_handoffs AS h \
                       WHERE h.workflow_run_id = r.workflow_run_id \
                         AND h.step_index = r.current_step_index \
                   ) \
                 ORDER BY r.updated_at ASC, r.workflow_run_id ASC",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

#[cfg(all(test, unix))]
mod exec_file_step_tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn test_run_state(bot_id: &str) -> RunState {
        let mut state = Map::new();
        state.insert("body".into(), Value::String("payload".into()));
        RunState {
            run_id: "wfr_test".into(),
            bot_id: bot_id.into(),
            wf_id: "wf_test".into(),
            count: 1,
            comp: 0,
            cur: 0,
            seq: 0,
            state,
            taint: 0,
            ceil: 3,
            policy_epoch: 1,
        }
    }

    fn descriptor_login_dirs(data_dir: &Path, home: Option<&str>) -> Vec<String> {
        let mut dirs =
            af_protocol::policy::collect_protected_login_dirs_with_env(Some(data_dir), home, &[]);
        dirs.extend(home.map(|home| {
            af_protocol::policy::resolve_path_for_policy(&Path::new(home).join(".synthetic"))
        }));
        dirs
    }

    #[test]
    fn file_step_uses_injected_login_dirs_and_fails_closed_without_them() {
        let root = std::env::temp_dir().join(format!("af-db-login-dirs-{}", new_uuid()));
        let data_dir = root.join("data");
        let bot_id = "bot-login-dirs";
        let workspace = data_dir.join("bots").join(bot_id).join("workspace");
        let home = workspace.join("home");
        fs::create_dir_all(&home).expect("home");
        let scope = FileStepScope {
            data_dir,
            protected_login_dirs: descriptor_login_dirs,
        };
        let write = |scope: Option<&FileStepScope>, rel: &str| {
            let step = json!({
                "mode": "write",
                "relPath": rel,
                "contentFromStateKey": "body",
                "outputKey": "out"
            });
            exec_file_step_with_home(scope, home.to_str(), &step, &mut test_run_state(bot_id))
        };

        let denied = write(Some(&scope), "home/.synthetic/login.json").expect_err("login dir");
        assert_eq!(denied.0, "E_WF_UNSAFE_PATH");
        assert!(!home.join(".synthetic").exists());

        write(Some(&scope), "home/.synthetic-notes/login.json").expect("sibling dir");
        assert!(home.join(".synthetic-notes/login.json").exists());

        let unwired = write(None, "home/notes.txt").expect_err("missing login dirs");
        assert_eq!(unwired.0, "E_WF_WORKSPACE_UNAVAILABLE");
        assert!(!home.join("notes.txt").exists());

        let mut db = DeskDb::open(&root.join("scope.db"), None).expect("open db");
        assert!(db.file_step_scope().is_none());
        db.set_protected_login_dirs(descriptor_login_dirs);
        assert!(db.file_step_scope().is_some());
        drop(db);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn exec_file_step_blocks_nested_symlinks_into_git_and_login_dirs() {
        let root = std::env::temp_dir().join(format!("af-db-p8-file-step-{}", new_uuid()));
        let data_dir = root.join("data");
        let bot_id = "bot-p8";
        let workspace = data_dir.join("bots").join(bot_id).join("workspace");
        let fake_git = root.join("repo").join(".git");
        let fake_home = root.join("home");
        let fake_claude = fake_home.join(".claude");
        fs::create_dir_all(&workspace).expect("workspace");
        fs::create_dir_all(&fake_git).expect("fake git");
        fs::create_dir_all(&fake_claude).expect("fake claude");
        let scope = FileStepScope {
            data_dir,
            protected_login_dirs: descriptor_login_dirs,
        };

        symlink(&fake_git, workspace.join("gl")).expect("symlink gl");
        symlink(&fake_claude, workspace.join("cl")).expect("symlink cl");
        symlink(workspace.join("hop2"), workspace.join("hop1")).expect("symlink hop1");
        symlink(fake_git.join("future"), workspace.join("hop2")).expect("symlink hop2");

        for rel in ["gl/newdir/payload", "cl/settings.json", "hop1/sub/payload"] {
            let mut rs = test_run_state(bot_id);
            let step = json!({
                "mode": "write",
                "relPath": rel,
                "contentFromStateKey": "body",
                "outputKey": "out"
            });
            let err = exec_file_step_with_home(Some(&scope), fake_home.to_str(), &step, &mut rs)
                .expect_err(&format!("expected E_WF_UNSAFE_PATH for {rel}"));
            assert_eq!(err.0, "E_WF_UNSAFE_PATH", "rel={rel}");
        }
        assert!(!fake_git.join("newdir").exists());
        assert!(!fake_claude.join("settings.json").exists());
        assert!(!fake_git.join("future").exists());

        let in_ws_home = workspace.join("subhome");
        let in_ws_claude = in_ws_home.join(".claude");
        fs::create_dir_all(&in_ws_claude).expect("in_ws_claude");
        symlink(&in_ws_claude, workspace.join("cl_in_ws")).expect("symlink cl_in_ws");
        let mut rs_in_ws = test_run_state(bot_id);
        let in_ws_step = json!({
            "mode": "write",
            "relPath": "cl_in_ws/settings.json",
            "contentFromStateKey": "body",
            "outputKey": "out"
        });
        let err_in_ws = exec_file_step_with_home(
            Some(&scope),
            in_ws_home.to_str(),
            &in_ws_step,
            &mut rs_in_ws,
        )
        .expect_err("expected E_WF_UNSAFE_PATH for in-workspace login dir");
        assert_eq!(err_in_ws.0, "E_WF_UNSAFE_PATH");
        assert!(!in_ws_claude.join("settings.json").exists());

        let mut rs = test_run_state(bot_id);
        let ok_step = json!({
            "mode": "write",
            "relPath": "notes/ok.txt",
            "contentFromStateKey": "body",
            "outputKey": "out"
        });
        exec_file_step_with_home(Some(&scope), fake_home.to_str(), &ok_step, &mut rs)
            .expect("normal workspace write should succeed");
        assert_eq!(
            fs::read_to_string(workspace.join("notes/ok.txt")).expect("read ok"),
            "payload"
        );
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod handoff_guard_tests {
    use super::*;

    fn open_test_db(label: &str) -> (PathBuf, DeskDb) {
        let root = std::env::temp_dir().join(format!("af-db-wf-c14-{label}-{}", new_uuid()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let mut db = DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");
        db.set_protected_login_dirs(|data_dir, home| {
            af_protocol::policy::collect_protected_login_dirs_with_env(Some(data_dir), home, &[])
        });
        (root, db)
    }

    fn seed_bot_and_workflow(db: &DeskDb, bot_id: &str, wf_id: &str, rel_path: &str) {
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": "C14 Bot",
            "agentHarness": "claude"
        }))
        .expect("create bot");
        db.create_bot_workflow_definition(
            bot_id,
            &json!({
                "workflowId": wf_id,
                "name": "C14 Guard Workflow",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate-1",
                        "kind": "ask_owner",
                        "question": "Approve gate 1?",
                        "outputKey": "d1"
                    },
                    {
                        "stepName": "write-effect",
                        "kind": "file",
                        "mode": "write",
                        "relPath": rel_path,
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "stepName": "gate-2",
                        "kind": "ask_owner",
                        "question": "Approve gate 2?",
                        "outputKey": "d2"
                    }
                ]
            }),
        )
        .expect("create workflow");
    }

    #[test]
    fn global_estop_toggle_invalidates_pre_estop_handoff_even_when_bot_epoch_exceeds_estop_epoch() {
        let (root, db) = open_test_db("estop-epoch");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-estop-bot")
            .join("workspace")
            .join("estop.txt");
        seed_bot_and_workflow(&db, "c14-estop-bot", "c14-estop-wf", "estop.txt");

        db.with_conn(|c| {
            c.execute(
                "UPDATE bots SET policy_epoch=4 WHERE bot_id='c14-estop-bot'",
                [],
            )?;
            Ok(())
        })
        .expect("set bot policy_epoch=4");

        let started = db
            .start_bot_workflow_run(
                "c14-estop-bot",
                "c14-estop-wf",
                &json!({
                    "workflowRunId": "c14-pre-estop",
                    "initialState": { "payload": "MUST_NOT_WRITE" }
                }),
            )
            .expect("start pre-estop run");
        assert_eq!(started["workflowRun"]["policyEpoch"], 4);
        let hid_pre = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_pre")
            .to_string();

        db.set_estop(true).expect("estop on");
        db.set_estop(false).expect("estop off");
        assert_eq!(db.get_estop_epoch().expect("estop epoch"), 2);

        let err_pre = db
            .complete_workflow_handoff_and_advance(
                "c14-pre-estop",
                &hid_pre,
                &json!({ "approved": true }),
            )
            .expect_err("pre-estop handoff must fail after estop on->off");
        assert!(
            matches!(
                err_pre,
                DbError::Conflict {
                    code: "stale_policy_epoch",
                    ..
                }
            ),
            "unexpected err: {err_pre:?}"
        );
        assert!(!effect_file.exists());

        let post = db
            .start_bot_workflow_run(
                "c14-estop-bot",
                "c14-estop-wf",
                &json!({
                    "workflowRunId": "c14-post-estop",
                    "initialState": { "payload": "POST_ESTOP_OK" }
                }),
            )
            .expect("start post-estop run");
        assert_eq!(post["workflowRun"]["policyEpoch"], 6);
        let hid_post = post["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_post")
            .to_string();
        let done = db
            .complete_workflow_handoff_and_advance(
                "c14-post-estop",
                &hid_post,
                &json!({ "approved": true }),
            )
            .expect("post-estop run must succeed");
        assert_eq!(done["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(done["workflowRun"]["currentStepIndex"], 2);
        assert_eq!(
            fs::read_to_string(&effect_file).expect("read effect"),
            "POST_ESTOP_OK"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn seed_bot_only(db: &DeskDb, bot_id: &str) {
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": "B10 Bot",
            "agentHarness": "claude"
        }))
        .expect("create bot");
    }

    #[test]
    fn handoff_rejects_definition_hash_change() {
        let (root, db) = open_test_db("def-hash");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-sha-bot")
            .join("workspace")
            .join("sha.txt");
        seed_bot_and_workflow(&db, "b10-sha-bot", "b10-sha-wf", "sha.txt");

        let started = db
            .start_bot_workflow_run(
                "b10-sha-bot",
                "b10-sha-wf",
                &json!({ "workflowRunId": "b10-sha-run", "initialState": { "payload": "OK" } }),
            )
            .expect("start");
        let hid = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid")
            .to_string();

        db.update_bot_workflow_definition(
            "b10-sha-bot",
            "b10-sha-wf",
            &json!({ "description": "changed description" }),
        )
        .expect("patch description");

        let err = db
            .complete_workflow_handoff_and_advance(
                "b10-sha-run",
                &hid,
                &json!({ "approved": true }),
            )
            .expect_err("hash change at same version must invalidate handoff");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "handoff_stale_generation",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        assert!(!effect_file.exists());

        let started2 = db
            .start_bot_workflow_run(
                "b10-sha-bot",
                "b10-sha-wf",
                &json!({ "workflowRunId": "b10-sha-run2", "initialState": { "payload": "NOOP" } }),
            )
            .expect("start 2");
        let hid2 = started2["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid2")
            .to_string();
        db.update_bot_workflow_definition(
            "b10-sha-bot",
            "b10-sha-wf",
            &json!({ "description": "changed description" }),
        )
        .expect("identical noop patch");
        let advanced = db
            .complete_workflow_handoff_and_advance(
                "b10-sha-run2",
                &hid2,
                &json!({ "approved": true }),
            )
            .expect("identical patch preserves pending handoff");
        assert_eq!(advanced["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(advanced["workflowRun"]["currentStepIndex"], 2);
        assert_eq!(fs::read_to_string(&effect_file).expect("read"), "NOOP");

        let started3 = db
            .start_bot_workflow_run(
                "b10-sha-bot",
                "b10-sha-wf",
                &json!({ "workflowRunId": "b10-sha-run3", "initialState": { "payload": "NO" } }),
            )
            .expect("start 3");
        let hid3 = started3["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid3")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_definitions SET definition_sha256=?1 WHERE workflow_id='b10-sha-wf'",
                [sha256_lower_hex(b"tampered")],
            )?;
            Ok(())
        })
        .expect("corrupt definition_sha256");
        let err3 = db
            .complete_workflow_handoff_and_advance(
                "b10-sha-run3",
                &hid3,
                &json!({ "approved": true }),
            )
            .expect_err("hash mismatch must fail");
        assert!(
            matches!(
                err3,
                DbError::Conflict {
                    code: "handoff_stale_step",
                    ..
                }
            ),
            "unexpected err: {err3:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn handoff_rejects_corrupt_state_with_matching_hash() {
        let (root, db) = open_test_db("corrupt-state-json");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-cj-bot")
            .join("workspace")
            .join("cj.txt");
        seed_bot_and_workflow(&db, "b10-cj-bot", "b10-cj-wf", "cj.txt");

        for bad_raw in ["{broken", "null", "[1,2]", "\"scalar\""] {
            let rid = format!("b10-cj-{}", bad_raw.len());
            let started = db
                .start_bot_workflow_run(
                    "b10-cj-bot",
                    "b10-cj-wf",
                    &json!({ "workflowRunId": rid, "initialState": { "payload": "NO" } }),
                )
                .expect("start");
            let hid = started["outcome"]["pendingHandoff"]["handoffId"]
                .as_str()
                .expect("hid")
                .to_string();
            let matching_sha = sha256_lower_hex(bad_raw.as_bytes());
            db.with_conn(|c| {
                c.execute(
                    "UPDATE workflow_runs SET state_json=?1,state_sha256=?2 WHERE workflow_run_id=?3",
                    params![bad_raw, matching_sha, rid],
                )?;
                Ok(())
            })
            .expect("inject corrupt state with matching hash");
            let err = db
                .complete_workflow_handoff_and_advance(&rid, &hid, &json!({ "approved": true }))
                .expect_err("corrupt state JSON must be rejected even with matching hash");
            assert!(
                matches!(
                    err,
                    DbError::Conflict {
                        code: "workflow_state_conflict",
                        ..
                    }
                ),
                "bad_raw={bad_raw} err={err:?}"
            );
            let (kept_raw, kept_sha): (String, String) = db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT state_json,state_sha256 FROM workflow_runs WHERE workflow_run_id=?1",
                        [&rid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?)
                })
                .expect("read preserved state");
            assert_eq!(kept_raw, bad_raw);
            assert_eq!(kept_sha, matching_sha);
        }
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn handoff_rejects_valid_state_with_wrong_hash() {
        let (root, db) = open_test_db("wrong-state-hash");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-wh-bot")
            .join("workspace")
            .join("wh.txt");
        seed_bot_and_workflow(&db, "b10-wh-bot", "b10-wh-wf", "wh.txt");

        let started = db
            .start_bot_workflow_run(
                "b10-wh-bot",
                "b10-wh-wf",
                &json!({ "workflowRunId": "b10-wh-run", "initialState": { "payload": "NO" } }),
            )
            .expect("start");
        let hid = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid")
            .to_string();
        let orig_raw = started["workflowRun"]["stateJson"]
            .as_str()
            .expect("stateJson")
            .to_string();
        let wrong_sha = sha256_lower_hex(b"wrong");
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET state_sha256=?1 WHERE workflow_run_id='b10-wh-run'",
                [&wrong_sha],
            )?;
            Ok(())
        })
        .expect("corrupt state_sha256");

        let err = db
            .complete_workflow_handoff_and_advance("b10-wh-run", &hid, &json!({ "approved": true }))
            .expect_err("wrong state_sha256 must fail");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "workflow_state_conflict",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        let (kept_raw, kept_sha): (String, String) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT state_json,state_sha256 FROM workflow_runs WHERE workflow_run_id='b10-wh-run'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .expect("read preserved state");
        assert_eq!(kept_raw, orig_raw);
        assert_eq!(kept_sha, wrong_sha);
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn workflow_state_never_authorizes_bot_run_link() {
        let (root, db) = open_test_db("forged-bot-link");
        seed_bot_only(&db, "b10-lnk-bot");
        db.create_bot_workflow_definition(
            "b10-lnk-bot",
            &json!({
                "workflowId": "b10-lnk-wf",
                "name": "Ask Flow",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate",
                        "kind": "ask_owner",
                        "question": "Approve?",
                        "outputKey": "ans"
                    }
                ]
            }),
        )
        .expect("create wf");

        let err_out = db
            .create_bot_workflow_definition(
                "b10-lnk-bot",
                &json!({
                    "workflowId": "b10-bad-out",
                    "name": "Reserved outputKey",
                    "enabled": true,
                    "steps": [
                        {
                            "stepName": "gate",
                            "kind": "ask_owner",
                            "question": "Approve?",
                            "outputKey": "botRunId"
                        }
                    ]
                }),
            )
            .expect_err("reserved outputKey botRunId must be rejected");
        assert!(matches!(
            err_out,
            DbError::InvalidInput {
                code: "invalid_workflow_definition",
                ..
            }
        ));

        let bot_run = db
            .create_bot_run(
                "b10-lnk-bot",
                &json!({ "domain": "custom", "prompt": "work" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create bot run");
        let bot_run_id = bot_run["runId"].as_str().expect("runId").to_string();

        for bad_val in [json!(bot_run_id), json!(null), json!(42)] {
            let err_start = db
                .start_bot_workflow_run(
                    "b10-lnk-bot",
                    "b10-lnk-wf",
                    &json!({
                        "workflowRunId": "b10-lnk-bad-start",
                        "initialState": { "botRunId": bad_val }
                    }),
                )
                .expect_err("initialState.botRunId must be rejected");
            assert!(matches!(
                err_start,
                DbError::InvalidInput {
                    code: "invalid_workflow_run",
                    ..
                }
            ));
        }

        let err_create = db
            .create_workflow_run(
                "b10-lnk-bot",
                &json!({ "workflowId": "b10-lnk-wf", "state": { "botRunId": bot_run_id } }),
            )
            .expect_err("create_workflow_run state.botRunId must be rejected");
        assert!(matches!(
            err_create,
            DbError::InvalidInput {
                code: "invalid_workflow_run",
                ..
            }
        ));

        let forged_state = serde_json::to_string(&json!({
            "botRunId": bot_run_id,
            "workflowId": "b10-lnk-wf"
        }))
        .expect("forged state");
        let forged_sha = sha256_lower_hex(forged_state.as_bytes());
        let now = now_millis();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) \
                 VALUES ('b10-forged-run','b10-lnk-wf',1,?1,'b10-lnk-bot','WAITING_HANDOFF',1,0,0,1,?2,?3,0,3,1,?4,?4)",
                params![sha256_lower_hex(b"def"), forged_state, forged_sha, now],
            )?;
            Ok(())
        })
        .expect("insert legacy forged run");

        db.finish_bot_run(&bot_run_id, "DONE", None)
            .expect("finish bot run");
        let forged = db.list_workflow_steps("b10-forged-run").expect("forged");
        assert_eq!(forged["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(forged["workflowRun"]["completedSteps"], 0);
        let _ = fs::remove_dir_all(&root);
    }

    fn seed_waiting_delegate_multi_step_run(
        db: &DeskDb,
        bot_id: &str,
        wf_id: &str,
        run_id: &str,
        handoff_id: &str,
        steps: Value,
    ) -> (String, String, String, i64) {
        let def = db
            .create_bot_workflow_definition(
                bot_id,
                &json!({
                    "workflowId": wf_id,
                    "name": "Delegate Flow",
                    "enabled": true,
                    "steps": steps,
                }),
            )
            .expect("create delegate def");
        let ver = def["version"].as_i64().expect("ver");
        let sha = jstr(&def, "definitionSha256").to_string();
        let step0 = def["definition"]["steps"][0].clone();
        let step_count = def["definition"]["steps"].as_array().expect("steps").len() as i64;
        let state_str = r#"{"seed":"ok"}"#.to_string();
        let state_sha = sha256_lower_hex(state_str.as_bytes());
        let now = now_millis();
        let goal = serde_json::to_string(&json!({
            "stepIndex": 0,
            "stepName": step0["stepName"],
            "kind": "delegate_af",
            "outputKey": step0["outputKey"],
            "repoId": step0["repoId"],
            "taskSummary": step0["taskSummary"],
            "handedState": { "seed": "ok" },
        }))
        .expect("goal json");
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) \
                 VALUES (?1,?2,?3,?4,?5,'WAITING_HANDOFF',?6,0,0,1,?7,?8,0,3,1,?9,?9)",
                params![run_id, wf_id, ver, sha, bot_id, step_count, state_str, state_sha, now],
            )?;
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) \
                 VALUES (?1,?2,0,1,'delegate_af',?3,?4,?5,'dispatched',NULL,NULL,?6,?6)",
                params![handoff_id, run_id, sha256_lower_hex(b"tok"), goal, now + 60_000, now],
            )?;
            Ok(())
        })
        .expect("seed waiting delegate run");
        (sha, state_str, state_sha, now)
    }

    fn make_delegation_input(
        wf_run_id: &str,
        handoff_id: &str,
        generation: i64,
        bot_id: &str,
        del_run_id: &str,
        step_id: &str,
        repo_id: &str,
    ) -> WorkflowAfDelegationInput {
        WorkflowAfDelegationInput {
            workflow_run_id: wf_run_id.to_string(),
            handoff_id: handoff_id.to_string(),
            generation,
            actor: "local-human".to_string(),
            create: CreateAfDelegationInput {
                delegation_id: None,
                request_id: af_protocol::af_delegation_request_id(del_run_id, step_id),
                bot_id: bot_id.to_string(),
                run_id: del_run_id.to_string(),
                step_id: step_id.to_string(),
                repo_id: repo_id.to_string(),
                task: "Fix bug".to_string(),
                taint: false,
                af_run_id: None,
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                receipt_json: None,
            },
            submit_json: json!({ "startBody": { "repoId": repo_id } }),
        }
    }

    fn build_valid_evidence(
        delegation_id: &str,
        step_id: &str,
        af_run_id: &str,
        repo_id: &str,
    ) -> crate::af_delegations::WorkflowAfCompletionEvidence {
        let base_commit = "a".repeat(40);
        let head_commit = "b".repeat(40);
        let run_done_line = format!(
            "{{\"schema\":\"af-events/1\",\"name\":\"run.done\",\"attributes\":{{\"agent_flow.run_id\":\"{af_run_id}\",\"agent_flow.seq\":4}}}}"
        );
        let summary_verify_json = r#"[{"name":"test","ok":true}]"#.to_string();
        let tamper_verdict_json = format!(
            "{{\"ruleVersion\":\"2026.12.p1\",\"baseCommit\":\"{base_commit}\",\"headCommit\":\"{head_commit}\",\"passed\":true,\"inspectedFiles\":[\"src/lib.rs\"],\"violations\":[],\"ownerOverride\":null}}"
        );
        let run_done_sha = sha256_lower_hex(run_done_line.as_bytes());
        let tamper_sha = sha256_lower_hex(tamper_verdict_json.as_bytes());
        let scope_sha = sha256_lower_hex(summary_verify_json.as_bytes());
        let composite_sha = sha256_lower_hex(
            json!([af_run_id, head_commit, run_done_sha, scope_sha])
                .to_string()
                .as_bytes(),
        );
        let artifact_sha = sha256_lower_hex(
            json!([
                step_id,
                af_run_id,
                repo_id,
                head_commit,
                run_done_sha,
                tamper_sha,
                scope_sha,
                composite_sha
            ])
            .to_string()
            .as_bytes(),
        );
        let seal = AfRunSeal {
            step_id: step_id.to_string(),
            af_run_id: af_run_id.to_string(),
            repo_id: repo_id.to_string(),
            head_commit_sha: head_commit.clone(),
            run_done_event_sha256: run_done_sha.clone(),
            tamper_verdict_sha256: tamper_sha.clone(),
            scope_exec_output_sha256: scope_sha.clone(),
            composite_artifact_sha256: composite_sha.clone(),
            artifact_sha256: artifact_sha,
        };
        let receipt_json = json!({
            "type": "af_run",
            "delegationId": delegation_id,
            "stepId": step_id,
            "afRunId": af_run_id,
            "repoId": repo_id,
            "headCommitSha": head_commit,
            "runDoneEventSha256": run_done_sha,
            "tamperVerdictSha256": tamper_sha,
            "scopeExecOutputSha256": scope_sha,
            "compositeArtifactSha256": composite_sha,
        });
        crate::af_delegations::WorkflowAfCompletionEvidence {
            completion: crate::af_delegations::AfDelegationCompletion {
                delegation_id: delegation_id.to_string(),
                receipt_json,
                seal,
            },
            run_done_line,
            summary_verify_json,
            tamper_verdict_json,
        }
    }

    fn bind_delegation_running(db: &DeskDb, delegation_id: &str, af_run_id: &str) {
        db.update_af_delegation_status(&crate::af_delegations::UpdateAfDelegationStatusInput {
            delegation_id: delegation_id.to_string(),
            status: crate::af_delegations::AF_DELEGATION_STATUS_RUNNING.to_string(),
            af_run_id: Some(af_run_id.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: None,
        })
        .expect("bind delegation running");
    }

    #[test]
    fn delegate_af_link_failure_rolls_back_approval() {
        let (root, db) = open_test_db("d1-rollback-link");
        seed_bot_only(&db, "d1-rb-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-rb-bot",
            "d1-rb-wf",
            "d1-rb-run",
            "d1-rb-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        db.with_conn(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_wf_del_link BEFORE INSERT ON workflow_af_delegations \
                 BEGIN SELECT RAISE(ABORT, 'forced_link_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install trigger");
        let input = make_delegation_input(
            "d1-rb-run",
            "d1-rb-hoff",
            1,
            "d1-rb-bot",
            "delrun-rb-1",
            "step-rb-1",
            "repo-1",
        );
        assert!(db.approve_workflow_af_delegation(&input).is_err());
        db.with_conn(|c| {
            let dels: i64 = c.query_row("SELECT COUNT(*) FROM af_delegations", [], |r| r.get(0))?;
            let apps: i64 = c.query_row("SELECT COUNT(*) FROM bot_approvals", [], |r| r.get(0))?;
            let wf_st: String = c.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id='d1-rb-run'",
                [],
                |r| r.get(0),
            )?;
            let h_st: String = c.query_row(
                "SELECT state FROM workflow_handoffs WHERE handoff_id='d1-rb-hoff'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(dels, 0);
            assert_eq!(apps, 0);
            assert_eq!(wf_st, "WAITING_HANDOFF");
            assert_eq!(h_st, "dispatched");
            Ok(())
        })
        .expect("verify full rollback");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_current_seal_fails_workflow() {
        let (root, db) = open_test_db("d1-bad-seal");
        seed_bot_only(&db, "d1-bs-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-bs-bot",
            "d1-bs-wf",
            "d1-bs-run",
            "d1-bs-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                "d1-bs-run",
                "d1-bs-hoff",
                1,
                "d1-bs-bot",
                "delrun-bs-1",
                "step-bs-1",
                "repo-1",
            ))
            .expect("approve");
        bind_delegation_running(&db, &started.delegation.delegation_id, "af-bs-1");
        let mut ev = build_valid_evidence(
            &started.delegation.delegation_id,
            "step-bs-1",
            "af-bs-1",
            "repo-1",
        );
        ev.completion.seal.artifact_sha256 = "f".repeat(64);
        let (failed_del, adv) = db
            .complete_workflow_af_delegation_verified(&ev)
            .expect("invalid seal fails workflow");
        assert_eq!(failed_del.status, AF_DELEGATION_STATUS_FAILED);
        assert_eq!(adv, WorkflowDelegationAdvance::Failed);
        assert_eq!(
            db.list_workflow_steps("d1-bs-run").expect("failed")["workflowRun"]["status"],
            "FAILED"
        );
        assert!(
            db.get_af_run_seal(&started.delegation.delegation_id)
                .expect("no seal")
                .is_none()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_state_is_never_rehashed_on_completion() {
        let (root, db) = open_test_db("d1-corrupt-state");
        seed_bot_only(&db, "d1-cs-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-cs-bot",
            "d1-cs-wf",
            "d1-cs-run",
            "d1-cs-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                "d1-cs-run",
                "d1-cs-hoff",
                1,
                "d1-cs-bot",
                "delrun-cs-1",
                "step-cs-1",
                "repo-1",
            ))
            .expect("approve");
        bind_delegation_running(&db, &started.delegation.delegation_id, "af-cs-1");
        let bad_state = "{corrupt";
        let bad_sha = "0".repeat(64);
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET state_json=?1, state_sha256=?2 WHERE workflow_run_id='d1-cs-run'",
                params![bad_state, bad_sha],
            )?;
            Ok(())
        })
        .expect("corrupt state");
        let ev = build_valid_evidence(
            &started.delegation.delegation_id,
            "step-cs-1",
            "af-cs-1",
            "repo-1",
        );
        let (del_after, adv) = db
            .complete_workflow_af_delegation_verified(&ev)
            .expect("corrupt state routes to NEEDS_YOU");
        assert_eq!(adv, WorkflowDelegationAdvance::NeedsYou);
        assert_eq!(
            del_after.status,
            crate::af_delegations::AF_DELEGATION_STATUS_RUNNING
        );
        let after = db.list_workflow_steps("d1-cs-run").expect("read");
        assert_eq!(after["workflowRun"]["status"], "NEEDS_YOU");
        assert_eq!(after["workflowRun"]["stateJson"], bad_state);
        assert_eq!(after["workflowRun"]["stateSha256"], bad_sha);
        assert!(
            db.get_af_run_seal(&started.delegation.delegation_id)
                .expect("no seal")
                .is_none()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn claim_workflow_af_delegation_first_submit_claims_once_and_rejects_stale_or_cancelled() {
        let (root, db) = open_test_db("d1-claim-first");
        seed_bot_only(&db, "d1-cl-bot");
        for (wf, run, hoff, del_run, step_id) in [
            ("cl-wf-1", "cl-run-1", "cl-hoff-1", "cl-dr-1", "cl-st-1"),
            ("cl-wf-2", "cl-run-2", "cl-hoff-2", "cl-dr-2", "cl-st-2"),
            ("cl-wf-3", "cl-run-3", "cl-hoff-3", "cl-dr-3", "cl-st-3"),
        ] {
            seed_waiting_delegate_multi_step_run(
                &db,
                "d1-cl-bot",
                wf,
                run,
                hoff,
                json!([
                    {
                        "stepName": "impl",
                        "kind": "delegate_af",
                        "repoId": "repo-1",
                        "taskSummary": "Fix bug",
                        "outputKey": "af_out"
                    }
                ]),
            );
            db.approve_workflow_af_delegation(&make_delegation_input(
                run,
                hoff,
                1,
                "d1-cl-bot",
                del_run,
                step_id,
                "repo-1",
            ))
            .expect("approve");
        }
        let ids: Vec<String> = db
            .list_recoverable_workflow_af_delegations()
            .expect("list")
            .into_iter()
            .map(|r| r.delegation_id)
            .collect();
        assert_eq!(ids.len(), 3);
        let first = db
            .claim_workflow_af_delegation_first_submit(&ids[0])
            .expect("first claim succeeds");
        assert!(!first.start_attempted);
        let second_err = db
            .claim_workflow_af_delegation_first_submit(&ids[0])
            .expect_err("second claim must fail");
        assert!(matches!(
            second_err,
            DbError::Conflict {
                code: "af_delegation_already_claimed",
                ..
            }
        ));

        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET status='CANCELLED' WHERE workflow_run_id='cl-run-2'",
                [],
            )?;
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) \
                 VALUES ('cl-hoff-3-gen2','cl-run-3',0,2,'delegate_af',?1,'{}',?2,'dispatched',NULL,NULL,?3,?3)",
                params![sha256_lower_hex(b"g2"), now_millis() + 60_000, now_millis()],
            )?;
            Ok(())
        })
        .expect("cancel and supersede");
        for stale_id in [&ids[1], &ids[2]] {
            let err = db
                .claim_workflow_af_delegation_first_submit(stale_id)
                .expect_err("cancelled/stale claim must fail");
            assert!(matches!(
                err,
                DbError::Conflict {
                    code: "workflow_delegation_not_active",
                    ..
                }
            ));
            let state = db
                .get_af_delegation_submit_state(stale_id)
                .expect("submit state");
            assert!(!state.start_attempted);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn decide_rule_cannot_skip_delegate_af() {
        let (root, db) = open_test_db("skip-delegate");
        seed_bot_only(&db, "b10-skip-bot");
        let err = db
            .create_bot_workflow_definition(
                "b10-skip-bot",
                &json!({
                    "workflowId": "b10-skip-wf",
                    "name": "Skip Delegate",
                    "enabled": true,
                    "steps": [
                        {
                            "stepName": "branch",
                            "kind": "decide_rule",
                            "predicate": { "stateKey": "flag", "op": "equals", "expected": true },
                            "thenNextIndex": 2,
                            "elseNextIndex": 1
                        },
                        {
                            "stepName": "impl",
                            "kind": "delegate_af",
                            "repoId": "repo-1",
                            "taskSummary": "Fix",
                            "outputKey": "af_out"
                        },
                        {
                            "stepName": "done",
                            "kind": "ask_owner",
                            "question": "Done?",
                            "outputKey": "ok"
                        }
                    ]
                }),
            )
            .expect_err("decide_rule jumping over delegate_af must be rejected");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "invalid_workflow_definition",
                ..
            }
        ));

        let steps = vec![
            json!({
                "stepName": "branch",
                "kind": "decide_rule",
                "predicate": { "stateKey": "flag", "op": "equals", "expected": true },
                "thenNextIndex": 2,
                "elseNextIndex": 1
            }),
            json!({
                "stepName": "impl",
                "kind": "delegate_af",
                "repoId": "repo-1",
                "taskSummary": "Fix",
                "outputKey": "af_out"
            }),
            json!({
                "stepName": "done",
                "kind": "ask_owner",
                "question": "Done?",
                "outputKey": "ok"
            }),
        ];
        let state_str = r#"{"flag":true}"#;
        let state_sha = sha256_lower_hex(state_str.as_bytes());
        let now = now_millis();
        let (run, _, fail_code) = db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) \
                     VALUES ('b10-skip-run','b10-skip-legacy',1,?1,'b10-skip-bot','PENDING',3,0,0,0,?2,?3,1,1,1,?4,?4)",
                    params![sha256_lower_hex(b"legacy"), state_str, state_sha, now],
                )?;
                execute_steps(c, None, "b10-skip-run", &steps, now, false)
            })
            .expect("execute legacy skip run");
        assert_eq!(run["status"], "FAILED");
        assert_eq!(run["completedSteps"], 0);
        assert_eq!(
            fail_code.as_deref(),
            Some("E_WORKFLOW_CANNOT_SKIP_DELEGATE")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deadline_boundaries_and_paused_bot_toctou_guard_block_with_zero_side_effects() {
        let (root, db) = open_test_db("deadline-paused");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-bnd-bot")
            .join("workspace")
            .join("bnd.txt");
        seed_bot_and_workflow(&db, "c14-bnd-bot", "c14-bnd-wf", "bnd.txt");

        let s_zero = db
            .start_bot_workflow_run(
                "c14-bnd-bot",
                "c14-bnd-wf",
                &json!({ "workflowRunId": "c14-dl-zero", "initialState": { "payload": "NO" } }),
            )
            .expect("start zero");
        let hid_zero = s_zero["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_zero")
            .to_string();
        for bad_dl in [0i64, -10i64] {
            db.with_conn(|c| {
                c.execute(
                    "UPDATE workflow_handoffs SET deadline_at=?1 WHERE handoff_id=?2",
                    params![bad_dl, hid_zero],
                )?;
                Ok(())
            })
            .expect("set bad deadline");
            let err = db
                .complete_workflow_handoff_and_advance(
                    "c14-dl-zero",
                    &hid_zero,
                    &json!({ "approved": true }),
                )
                .expect_err("non-positive deadline must expire");
            assert!(
                matches!(
                    err,
                    DbError::Conflict {
                        code: "handoff_expired",
                        ..
                    }
                ),
                "bad_dl={bad_dl} err={err:?}"
            );
        }
        assert!(!effect_file.exists());

        let exact_dl = 5_000_000_000_000i64;
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_handoffs SET deadline_at=?1 WHERE handoff_id=?2",
                params![exact_dl, hid_zero],
            )?;
            Ok(())
        })
        .expect("set exact deadline");
        let files = db.file_step_scope();
        let err_eq = db
            .complete_workflow_handoff_with_now(
                "c14-dl-zero",
                &hid_zero,
                &json!({ "approved": true }),
                files.as_ref(),
                || exact_dl,
                false,
            )
            .expect_err("deadline_at == now must expire");
        assert!(
            matches!(
                err_eq,
                DbError::Conflict {
                    code: "handoff_expired",
                    ..
                }
            ),
            "unexpected err: {err_eq:?}"
        );
        assert!(!effect_file.exists());

        let s_paused = db
            .start_bot_workflow_run(
                "c14-bnd-bot",
                "c14-bnd-wf",
                &json!({ "workflowRunId": "c14-paused", "initialState": { "payload": "NO" } }),
            )
            .expect("start paused");
        let hid_paused = s_paused["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_paused")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE bots SET state='paused' WHERE bot_id='c14-bnd-bot'",
                [],
            )?;
            Ok(())
        })
        .expect("pause bot without epoch bump");
        let err_paused = db
            .complete_workflow_handoff_and_advance(
                "c14-paused",
                &hid_paused,
                &json!({ "approved": true }),
            )
            .expect_err("paused bot must fail inside write tx");
        assert!(
            matches!(
                err_paused,
                DbError::Conflict {
                    code: "scope_paused",
                    ..
                }
            ),
            "unexpected err: {err_paused:?}"
        );
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delegate_af_preflight_blocks_prior_file_effects() {
        let (root, db) = open_test_db("delegate-preflight");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-pre-bot")
            .join("workspace")
            .join("early.txt");
        seed_bot_only(&db, "b10-pre-bot");
        db.create_bot_workflow_definition(
            "b10-pre-bot",
            &json!({
                "workflowId": "b10-pre-wf",
                "name": "File Then Delegate",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "write-first",
                        "kind": "file",
                        "mode": "write",
                        "relPath": "early.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "stepName": "impl",
                        "kind": "delegate_af",
                        "repoId": "repo-1",
                        "taskSummary": "Ship",
                        "outputKey": "af_out"
                    }
                ]
            }),
        )
        .expect("create workflow");

        let err = db
            .start_bot_workflow_run(
                "b10-pre-bot",
                "b10-pre-wf",
                &json!({
                    "workflowRunId": "b10-pre-run",
                    "taint": 0,
                    "authorityCeiling": 3,
                    "initialState": { "payload": "MUST_NOT_EXIST" }
                }),
            )
            .expect_err("authorized delegate_af workflow must be rejected before step 0");
        assert!(
            matches!(
                err,
                DbError::CapabilityUnavailable {
                    capability: af_protocol::capabilities::CapabilityId::BotsWorkflowHandoffSteps,
                    reason: af_protocol::capabilities::CapabilityUnavailableReason::Disabled,
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        assert!(!effect_file.exists());
        assert!(
            db.list_workflow_runs(Some("b10-pre-bot"))
                .expect("runs")
                .is_empty()
        );

        let tainted = db
            .start_bot_workflow_run(
                "b10-pre-bot",
                "b10-pre-wf",
                &json!({
                    "workflowRunId": "b10-pre-tainted",
                    "taint": 1,
                    "authorityCeiling": 3,
                    "initialState": { "payload": "MUST_NOT_EXIST" }
                }),
            )
            .expect("tainted run keeps policy NEEDS_YOU outcome");
        assert_eq!(tainted["workflowRun"]["status"], "NEEDS_YOU");
        assert_eq!(tainted["workflowRun"]["authorityCeiling"], 1);
        assert_eq!(tainted["outcome"]["failureCode"], "E_POLICY_ASK_CEILING");
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn definition_change_after_submit_requires_owner() {
        let (root, db) = open_test_db("d1-def-change");
        seed_bot_only(&db, "d1-dc-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-dc-bot",
            "d1-dc-wf",
            "d1-dc-run",
            "d1-dc-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                "d1-dc-run",
                "d1-dc-hoff",
                1,
                "d1-dc-bot",
                "delrun-dc-1",
                "step-dc-1",
                "repo-1",
            ))
            .expect("approve");
        bind_delegation_running(&db, &started.delegation.delegation_id, "af-dc-1");
        db.update_bot_workflow_definition(
            "d1-dc-bot",
            "d1-dc-wf",
            &json!({
                "steps": [
                    {
                        "stepName": "impl",
                        "kind": "delegate_af",
                        "repoId": "repo-1",
                        "taskSummary": "Different task",
                        "outputKey": "af_out"
                    }
                ]
            }),
        )
        .expect("change definition");
        let after_change = db.list_workflow_steps("d1-dc-run").expect("needs you");
        assert_eq!(after_change["workflowRun"]["status"], "NEEDS_YOU");
        let ev = build_valid_evidence(
            &started.delegation.delegation_id,
            "step-dc-1",
            "af-dc-1",
            "repo-1",
        );
        let (_, adv) = db
            .complete_workflow_af_delegation_verified(&ev)
            .expect("late done after def change ignored");
        assert_eq!(adv, WorkflowDelegationAdvance::Ignored);
        assert_eq!(
            db.list_workflow_steps("d1-dc-run")
                .expect("still needs you")["workflowRun"]["status"],
            "NEEDS_YOU"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn single_delegate_steps() -> Value {
        json!([
            {
                "stepName": "impl",
                "kind": "delegate_af",
                "repoId": "repo-1",
                "taskSummary": "Fix bug",
                "outputKey": "af_out"
            }
        ])
    }

    fn seed_bound_delegation(db: &DeskDb, bot_id: &str, key: &str) -> (String, String) {
        let run = format!("{key}-run");
        let hoff = format!("{key}-hoff");
        let (sha, ..) = seed_waiting_delegate_multi_step_run(
            db,
            bot_id,
            &format!("{key}-wf"),
            &run,
            &hoff,
            single_delegate_steps(),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                &run,
                &hoff,
                1,
                bot_id,
                &format!("{key}-dr"),
                &format!("{key}-st"),
                "repo-1",
            ))
            .expect("approve delegation");
        let delegation_id = started.delegation.delegation_id;
        bind_delegation_running(db, &delegation_id, &format!("{key}-af"));
        (sha, delegation_id)
    }

    fn mark_observation_lost(db: &DeskDb, delegation_id: &str, af_run_id: &str) {
        db.update_af_delegation_status(&crate::af_delegations::UpdateAfDelegationStatusInput {
            delegation_id: delegation_id.to_string(),
            status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
            af_run_id: Some(af_run_id.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "reason": "observation_unavailable" })),
        })
        .expect("observation lost");
    }

    fn recreate_identical_delegate_definition(db: &DeskDb, bot_id: &str, wf_id: &str) {
        db.delete_bot_workflow_definition(bot_id, wf_id)
            .expect("delete definition");
        db.create_bot_workflow_definition(
            bot_id,
            &json!({
                "workflowId": wf_id,
                "name": "Delegate Flow",
                "enabled": true,
                "steps": single_delegate_steps(),
            }),
        )
        .expect("recreate identical definition");
    }

    #[test]
    fn invalidated_delegation_stays_closed_after_identical_definition_returns() {
        let (root, db) = open_test_db("d1-invalidated-return");
        seed_bot_only(&db, "d1-re-bot");
        for (key, observation_lost, toggle_enabled) in [
            ("re-run-recreate", false, false),
            ("re-run-toggle", false, true),
            ("re-lost-recreate", true, false),
            ("re-lost-toggle", true, true),
        ] {
            let (wf, run) = (format!("{key}-wf"), format!("{key}-run"));
            let (pinned_sha, delegation_id) = seed_bound_delegation(&db, "d1-re-bot", key);
            if observation_lost {
                mark_observation_lost(&db, &delegation_id, &format!("{key}-af"));
            }
            if toggle_enabled {
                for enabled in [false, true] {
                    let patch = json!({ "enabled": enabled });
                    db.update_bot_workflow_definition("d1-re-bot", &wf, &patch)
                        .expect("toggle enabled");
                }
            } else {
                recreate_identical_delegate_definition(&db, "d1-re-bot", &wf);
            }

            let def = db
                .get_bot_workflow_definition("d1-re-bot", &wf)
                .expect("current definition");
            let before = db.list_workflow_steps(&run).expect("before");
            let wf_run = &before["workflowRun"];
            assert_eq!(jstr(&def, "definitionSha256"), pinned_sha, "{key}");
            assert_eq!(wf_run["definitionVersion"], def["version"], "{key}");
            assert_eq!(wf_run["status"], "NEEDS_YOU", "{key}");
            assert_eq!(wf_run["completedSteps"], 0, "{key}");

            let recoverable = db
                .list_recoverable_workflow_af_delegations()
                .expect("recoverable");
            assert!(recoverable.is_empty(), "{key}");

            let record_before = db.get_af_delegation(&delegation_id).expect("record");
            let evidence = build_valid_evidence(
                &delegation_id,
                &format!("{key}-st"),
                &format!("{key}-af"),
                "repo-1",
            );
            let (record, advance) = db
                .complete_workflow_af_delegation_verified(&evidence)
                .expect("late completion ignored");
            assert_eq!(advance, WorkflowDelegationAdvance::Ignored, "{key}");
            assert_eq!(record, record_before, "{key}");
            let seal = db.get_af_run_seal(&delegation_id).expect("read seal");
            assert!(seal.is_none(), "{key}");
            let after = db.list_workflow_steps(&run).expect("after");
            assert_eq!(after, before, "{key}");
            assert_eq!(after["handoffs"][0]["state"], "superseded", "{key}");

            let cancelled = db.cancel_workflow_run(&run).expect("owner cancel");
            assert_eq!(cancelled["status"], "CANCELLED", "{key}");
        }
        let _ = fs::remove_dir_all(&root);
    }
}
