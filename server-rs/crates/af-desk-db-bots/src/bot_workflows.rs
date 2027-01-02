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
use crate::read_bots::{
    attach_workflow_delegation_progress_on_conn, get_bot_on_conn, row_to_workflow_run_json,
};
use crate::write_bots::{
    CreateBotApprovalBoundInput, approve_bot_approval_only_on_tx, canonical_json_string,
    create_bot_approval_bound_on_tx, estop_epoch_on_conn,
};
use crate::{BotsDb, InvalidatePersonalDefinitionFn};
use af_desk_db_core::{DbError, ProtectedLoginDirs};
use af_desk_db_core::{
    append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx,
};

mod effect_send;
pub mod parallel;
pub use effect_send::{WorkflowSend, approved_send_body, paired_send, send_binding};

pub const MAX_WORKFLOW_STEPS: usize = 64;
pub const PARALLEL_STEP_DEADLINE_MS: i64 = 300_000;
pub const MAX_WORKFLOW_SKILLS: usize = 24;
pub const MAX_TABULAR_INPUT_ROWS: usize = 10_000;
pub const MAX_TABULAR_INPUT_BYTES: usize = 4_194_304;
pub const MAX_TABULAR_OUTPUT_ROWS: usize = 50;
pub const MAX_HANDED_INPUT_BYTES: usize = 8_192;

const DEF_COLS: &str = "workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at";
const BAD_SQL: &str = "insert update delete drop create alter attach detach pragma vacuum reindex replace trigger load_extension recursive with values explain analyze begin commit rollback savepoint release join cross natural left right full inner outer union intersect except over window sqlite_master sqlite_schema";
const GOAL_KEYS: &[&str] = &[
    "goalPrompt",
    "assigneeBotId",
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

pub fn jstr<'a>(v: &'a Value, k: &str) -> &'a str {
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
pub fn cf(c: &'static str, m: String) -> DbError {
    DbError::Conflict {
        code: c,
        message: m,
    }
}

pub fn has_row(c: &Connection, tbl: &str, col: &str, id: &str) -> Result<bool, DbError> {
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
            message: "Nara E-STOP active".into(),
        });
    }
    Ok(())
}

pub fn bot_info(c: &Connection, bot_id: &str) -> Result<(String, i64), DbError> {
    let b = get_bot_on_conn(c, bot_id)?;
    Ok((
        jstr(&b, "botId").into(),
        b["policyEpoch"].as_i64().unwrap_or(1).max(1),
    ))
}

pub fn effective_policy_epoch(c: &Connection, bot_epoch: i64) -> Result<i64, DbError> {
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

pub fn valid_id(raw: &str, l: &str, max: usize, run: bool) -> Result<String, DbError> {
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

pub fn valid_rel_path(raw: &str, l: &str) -> Result<String, DbError> {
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

pub fn valid_trigger(val: &Value) -> Result<Value, DbError> {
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

pub fn validate_skill_ids(v: &Value) -> Result<Vec<Value>, DbError> {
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
    Ok(list)
}

fn is_strict_rfc6901_array_index(token: &str) -> Option<usize> {
    if token == "0" {
        return Some(0);
    }
    let mut bytes = token.bytes();
    let first = bytes.next()?;
    if !(b'1'..=b'9').contains(&first) || !bytes.all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse::<usize>().ok()
}

fn has_truncated_envelope(val: &Value) -> bool {
    match val {
        Value::Object(map) => {
            if map.get("truncated") == Some(&Value::Bool(true)) && map.contains_key("preview") {
                return true;
            }
            map.values().any(has_truncated_envelope)
        }
        Value::Array(arr) => arr.iter().any(has_truncated_envelope),
        _ => false,
    }
}

fn valid_json_pointer(raw: &str) -> Result<Vec<String>, String> {
    if raw.trim() != raw || !raw.starts_with('/') || raw.len() > 256 {
        return Err("E_EXTRACT_POINTER_INVALID".into());
    }
    let mut tokens = Vec::new();
    for part in raw[1..].split('/') {
        let mut decoded = String::with_capacity(part.len());
        let mut chars = part.chars();
        while let Some(ch) = chars.next() {
            if ch == '~' {
                match chars.next() {
                    Some('0') => decoded.push('~'),
                    Some('1') => decoded.push('/'),
                    _ => return Err("E_EXTRACT_POINTER_INVALID".into()),
                }
            } else {
                decoded.push(ch);
            }
        }
        tokens.push(decoded);
    }
    Ok(tokens)
}

fn value_matches_extract_type(value: &Value, expected_type: &str) -> bool {
    match expected_type {
        "string" => value.is_string(),
        "number" => value.as_f64().is_some_and(f64::is_finite),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    }
}

pub fn eval_extract_step(
    step: &Value,
    state: &Map<String, Value>,
) -> Result<(Value, Value), String> {
    let source_key = jstr(step, "sourceStateKey");
    if source_key.is_empty() {
        return Err("E_EXTRACT_SOURCE_MISSING".into());
    }
    let pointer = jstr(step, "pointer");
    let tokens = valid_json_pointer(pointer)?;
    let expected_type = jstr(step, "valueType");
    if !matches!(
        expected_type,
        "string" | "number" | "boolean" | "array" | "object"
    ) {
        return Err("E_EXTRACT_TYPE_INVALID".into());
    }
    let max_bytes = match step.get("maxBytes").filter(|v| !v.is_null()) {
        Some(v) => v
            .as_u64()
            .filter(|&n| (1..=65_536).contains(&n))
            .ok_or_else(|| "E_EXTRACT_MAX_BYTES_INVALID".to_string())? as usize,
        None => MAX_HANDED_INPUT_BYTES,
    };
    let root = state
        .get(source_key)
        .ok_or_else(|| "E_EXTRACT_SOURCE_MISSING".to_string())?;
    if root.as_object().is_some_and(|o| {
        o.get("truncated") == Some(&Value::Bool(true)) && o.contains_key("preview")
    }) {
        return Err("E_EXTRACT_TRUNCATED_ENVELOPE".into());
    }
    let mut cur = root;
    for tok in &tokens {
        cur = match cur {
            Value::Object(map) => map
                .get(tok)
                .ok_or_else(|| "E_EXTRACT_PATH_MISSING".to_string())?,
            Value::Array(arr) => {
                let idx = is_strict_rfc6901_array_index(tok)
                    .ok_or_else(|| "E_EXTRACT_PATH_MISSING".to_string())?;
                arr.get(idx)
                    .ok_or_else(|| "E_EXTRACT_PATH_MISSING".to_string())?
            }
            _ => return Err("E_EXTRACT_PATH_MISSING".to_string()),
        };
        if cur.as_object().is_some_and(|o| {
            o.get("truncated") == Some(&Value::Bool(true)) && o.contains_key("preview")
        }) {
            return Err("E_EXTRACT_TRUNCATED_ENVELOPE".into());
        }
    }
    if has_truncated_envelope(cur) {
        return Err("E_EXTRACT_TRUNCATED_ENVELOPE".into());
    }
    if !value_matches_extract_type(cur, expected_type) {
        return Err("E_EXTRACT_TYPE_MISMATCH".into());
    }
    let bytes = match cur {
        Value::String(s) => s.len(),
        other => jlen(other),
    };
    if bytes > max_bytes {
        return Err("E_EXTRACT_TOO_LARGE".into());
    }
    Ok((
        cur.clone(),
        json!({ "pointer": pointer, "valueType": expected_type, "bytes": bytes }),
    ))
}

pub fn workflow_has_model(steps: &[Value]) -> bool {
    parallel::walk(steps).any(|step| step["kind"] == "bot_turn")
}

pub(crate) fn policy_pin(c: &Connection, id: &str) -> Result<Value, DbError> {
    let bot = get_bot_on_conn(c, id)?;
    if bot["botId"] != id
        || bot["state"] != "active"
        || bot["expiresAt"].as_i64().is_some_and(|n| n <= now_millis())
    {
        return Err(cf(
            "workflow_bot_unavailable",
            "Expected an active bot ID".into(),
        ));
    }
    let epoch = effective_policy_epoch(c, bot["policyEpoch"].as_i64().unwrap_or(1))?;
    let mut policy = Map::new();
    for key in [
        "bindingId",
        "bindingGeneration",
        "providerPreference",
        "toolProfile",
        "writeMode",
        "soulSha256",
        "instructionsMd",
        "role",
        "execTier",
        "execHostId",
    ] {
        policy.insert(key.to_string(), bot[key].clone());
    }
    Ok(
        json!({"policyEpoch":epoch,"projectId":bot["projectId"],"autonomyLevel":bot["autonomyLevel"],"policySha256":sha256_lower_hex(canonical_json_string(&Value::Object(policy)).as_bytes())}),
    )
}

pub(crate) fn workflow_policy_pins(
    c: &Connection,
    owner: &str,
    steps: &[Value],
) -> Result<Value, DbError> {
    if !pinned_steps(steps) {
        return Ok(Value::Null);
    }
    let mut pins = json!({});
    pins[owner] = policy_pin(c, owner)?;
    for step in parallel::walk(steps).filter(|s| s["kind"] == "bot_turn") {
        let id = jstr(step, "assigneeBotId");
        if pins.get(id).is_some() {
            continue;
        }
        let pin = policy_pin(c, id)?;
        if pin["projectId"] != pins[owner]["projectId"] {
            return Err(DbError::Forbidden {
                code: "workflow_bot_project_mismatch",
                message: "Bots must share the same project".into(),
            });
        }
        pins[id] = pin;
    }
    Ok(pins)
}

pub(crate) fn verify_policy_pins(c: &Connection, pins: &Value) -> Result<(), DbError> {
    for (id, pin) in pins
        .as_object()
        .ok_or_else(|| bd("missing bot policy pins"))?
    {
        if policy_pin(c, id)? != *pin {
            return Err(cf(
                "stale_policy_epoch",
                "Workflow bot policy changed".into(),
            ));
        }
    }
    Ok(())
}

pub fn check_run_policy_pins(c: &Connection, rid: &str) -> Result<(), DbError> {
    let raw: Option<String> = c.query_row(
        "SELECT bot_policy_pins_json FROM workflow_runs WHERE workflow_run_id=?1",
        [rid],
        |r| r.get(0),
    )?;
    let pins: Value = serde_json::from_str(&raw.ok_or_else(|| bd("missing policy pins"))?)?;
    verify_policy_pins(c, &pins)
}

pub fn check_repair_launch(
    c: &Connection,
    rid: &str,
    index: i64,
    limit: i64,
) -> Result<(), DbError> {
    check_estop(c)?;
    let updated=c.execute(
        "UPDATE workflow_step_executions SET llm_calls=llm_calls+1
         WHERE workflow_run_id=?1 AND step_index=?2 AND kind='bounded_repair' AND status='waiting_handoff'
           AND ?3 BETWEEN 1 AND 3 AND llm_calls<?3",
        params![rid,index,limit]
    )?;
    if updated != 1 {
        return Err(cf("attempt_limit", "Repair budget exhausted".into()));
    }
    Ok(())
}

pub fn step_taints_model_output(step: &Value, steps: &[Value]) -> bool {
    match jstr(step, "kind") {
        "parallel" => parallel::children(step).any(|s| s["kind"] == "bot_turn"),
        "bot_turn" | "bounded_repair" => true,
        "ai" | "review" => pinned_steps(steps),
        _ => false,
    }
}

pub(crate) fn pinned_steps(steps: &[Value]) -> bool {
    workflow_has_model(steps)
        || steps.iter().any(|step| {
            matches!(
                jstr(step, "kind"),
                "code" | "bounded_repair" | "effect_send" | "parallel"
            )
        })
}

pub(crate) fn server_step(step: &Value) -> bool {
    matches!(
        jstr(step, "kind"),
        "bot_turn" | "code" | "bounded_repair" | "parallel"
    )
}

fn check_link_authority(obj: &Map<String, Value>, steps: &[Value]) -> Result<(), DbError> {
    if obj.get("denyLinkSteps") == Some(&Value::Bool(true))
        && steps.iter().any(|step| {
            matches!(
                jstr(step, "kind"),
                "code" | "bounded_repair" | "effect_send" | "parallel"
            )
        })
    {
        return Err(DbError::Forbidden {
            code: "forbidden",
            message: "This operation requires owner access".into(),
        });
    }
    Ok(())
}

fn validate_link_step(step: &Value, o: &Map<String, Value>) -> Result<(), DbError> {
    let invalid = || {
        DbError::InvalidInput {
        code:"invariant_violation",
        message:"Expected links.check or same_session_retry with both preserve constraints and maxAttempts in 1..=3".into()
    }
    };
    let repair = step["kind"] == "bounded_repair";
    if o.keys().any(|key| !match key.as_str() {
        "stepName" | "kind" | "sourceStateKey" | "outputKey" | "deadlineMs" => true,
        "command" | "scratchSubdir" => !repair,
        "strategy" | "maxAttempts" | "preserve" => repair,
        _ => false,
    }) {
        return Err(invalid());
    }
    if o.contains_key("sourceStateKey") {
        req_str(o, "sourceStateKey", 128)?;
    }
    if o.contains_key("scratchSubdir") {
        valid_rel_path(&req_str(o, "scratchSubdir", 128)?, "scratchSubdir")?;
    }
    if repair {
        if step["strategy"] != "same_session_retry"
            || !matches!(step["maxAttempts"].as_u64(), Some(1..=3))
            || !step["preserve"].as_array().is_some_and(|p| {
                p.len() == 2
                    && p.iter().any(|v| v == "text_outside_href")
                    && p.iter().any(|v| v == "link_count")
            })
        {
            return Err(invalid());
        }
    } else if step["command"] != "links.check" {
        return Err(invalid());
    }
    Ok(())
}

pub fn validate_steps(steps: &[Value]) -> Result<Vec<Value>, DbError> {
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
            "extract" => {
                let ptr = o
                    .get("pointer")
                    .and_then(Value::as_str)
                    .ok_or_else(|| bd("extract.pointer"))?;
                if valid_json_pointer(ptr).is_err() {
                    return Err(bd("extract.pointer"));
                }
                match jstr(step, "valueType") {
                    "string" | "number" | "boolean" | "array" | "object" => {}
                    _ => return Err(bd("extract.valueType")),
                }
                if let Some(mb) = o.get("maxBytes").filter(|v| !v.is_null())
                    && mb.as_u64().filter(|&n| (1..=65_536).contains(&n)).is_none()
                {
                    return Err(bd("extract.maxBytes"));
                }
                &["sourceStateKey", "outputKey"]
            }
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
                    || steps[idx + 1..ti.max(ei)].iter().any(|s| {
                        matches!(
                            jstr(s, "kind"),
                            "check"
                                | "delegate_af"
                                | "code"
                                | "bounded_repair"
                                | "effect_send"
                                | "parallel"
                        )
                    })
                {
                    return Err(bd("decide_rule jump"));
                }
                &[]
            }
            "code" | "bounded_repair" => {
                validate_link_step(step, o)?;
                &["outputKey"]
            }
            "parallel" => {
                parallel::validate(step)?;
                &[]
            }
            "bot_turn" => {
                let id = req_str(o, "assigneeBotId", 128)?;
                valid_id(&id, "assigneeBotId", 128, false)?;
                if step["assigneeBotId"] != id
                    || o.keys().any(|k| {
                        !matches!(
                            k.as_str(),
                            "kind"
                                | "stepName"
                                | "goalPrompt"
                                | "assigneeBotId"
                                | "inputStateKeys"
                                | "outputKey"
                                | "outputSchema"
                                | "deadlineMs"
                        )
                    })
                {
                    return Err(bd("invalid bot_turn fields"));
                }
                if let Some(keys) = o.get("inputStateKeys") {
                    let keys = keys.as_array().ok_or_else(|| bd("inputStateKeys"))?;
                    if keys.iter().any(|k| {
                        k.as_str().is_none_or(|x| {
                            x.trim().is_empty() || x == RESERVED_STATE_KEY_BOT_RUN_ID
                        })
                    }) {
                        return Err(bd("inputStateKeys"));
                    }
                }
                if let Some(schema) = o.get("outputSchema") {
                    if schema["type"] != "object"
                        || schema.as_object().is_none_or(|v| {
                            v.keys().any(|k| !matches!(k.as_str(), "type" | "required"))
                        })
                        || schema.get("required").is_some_and(|v| {
                            v.as_array().is_none_or(|a| {
                                a.iter().any(|k| k.as_str().is_none_or(str::is_empty))
                            })
                        })
                    {
                        return Err(bd("outputSchema"));
                    }
                }
                &["goalPrompt", "outputKey"]
            }
            "ai" | "review" => &["goalPrompt", "outputKey"],
            "ask_owner" => &["question", "outputKey"],
            "effect_send" => {
                effect_send::validate(steps, idx)?;
                &[
                    "contentStateKey",
                    "connectionId",
                    "approvalStateKey",
                    "outputKey",
                ]
            }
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
    parallel::validate_keys(steps)?;
    Ok(steps.to_vec())
}

pub fn compute_behavior_sha256(def_val: &Value) -> String {
    let steps = def_val.get("steps").cloned().unwrap_or_else(|| json!([]));
    let mut skill_ids: Vec<String> = def_val
        .get("skillIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    skill_ids.sort();
    let trigger_type = def_val
        .get("trigger")
        .and_then(|t| t.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("manual");
    let payload = json!({
        "steps": steps,
        "skillIds": skill_ids,
        "triggerType": trigger_type,
    });
    sha256_lower_hex(canonical_json_string(&payload).as_bytes())
}

pub fn select_step_input_state(step: &Value, state: &Map<String, Value>) -> Map<String, Value> {
    let mut selected = Map::new();
    if matches!(jstr(step, "kind"), "code" | "bounded_repair") {
        let key = step["sourceStateKey"].as_str().unwrap_or("input");
        if let Some(val) = state.get(key) {
            selected.insert(key.into(), val.clone());
        }
        return selected;
    }
    if let Some(keys) = step.get("inputStateKeys").and_then(Value::as_array) {
        for key in keys.iter().filter_map(Value::as_str) {
            if let Some(val) = state.get(key) {
                selected.insert(key.to_string(), val.clone());
            }
        }
        return selected;
    }
    if step["kind"] == "bot_turn" {
        return selected;
    }
    for field in ["sourceStateKey", "contentFromStateKey"] {
        if let Some(key) = step
            .get(field)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if let Some(val) = state.get(key) {
                selected.insert(key.to_string(), val.clone());
            }
            return selected;
        }
    }
    if let Some(key) = step
        .pointer("/predicate/stateKey")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        if let Some(val) = state.get(key) {
            selected.insert(key.to_string(), val.clone());
        }
        return selected;
    }
    state.clone()
}

pub fn handed_input(step: &Value, state: &Map<String, Value>) -> Value {
    if matches!(jstr(step, "kind"), "code" | "bounded_repair") {
        let key = step["sourceStateKey"].as_str().unwrap_or("input");
        return match state.get(key).and_then(Value::as_str) {
            Some(body) if body.len() <= MAX_HANDED_INPUT_BYTES => json!({(key):body}),
            _ => Value::Null,
        };
    }
    let input = if server_step(step) {
        select_step_input_state(step, state)
    } else {
        state.clone()
    };
    cap_value(Value::Object(input), MAX_HANDED_INPUT_BYTES).0
}

pub fn compute_step_input_sha256(
    step_index: usize,
    kind: &str,
    step: &Value,
    state: &Map<String, Value>,
) -> String {
    let payload = json!({
        "stepIndex": step_index,
        "kind": kind,
        "step": step,
        "state": if matches!(kind, "bot_turn" | "ai") {
            handed_input(step, state)
        } else {
            Value::Object(select_step_input_state(step, state))
        },
    });
    sha256_lower_hex(canonical_json_string(&payload).as_bytes())
}

pub fn compute_handoff_input_sha256(payload: &Value) -> String {
    sha256_lower_hex(canonical_json_string(payload).as_bytes())
}

pub fn compute_goal_json_input_sha256(goal_json: &str) -> String {
    match serde_json::from_str::<Value>(goal_json) {
        Ok(val) => compute_handoff_input_sha256(&val),
        Err(_) => sha256_lower_hex(goal_json.as_bytes()),
    }
}

pub(crate) fn load_handoff_goal_input_sha256_on_conn(
    tx: &Connection,
    run_id: &str,
    step_index: i64,
    generation: i64,
) -> Option<String> {
    let raw: Option<String> = tx
        .query_row(
            "SELECT goal_json FROM workflow_handoffs \
             WHERE workflow_run_id=?1 AND step_index=?2 AND generation=?3 LIMIT 1",
            params![run_id, step_index, generation],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    raw.map(|s| compute_goal_json_input_sha256(&s))
}

pub fn next_workflow_run_number_on_conn(tx: &Connection, wf_id: &str) -> Result<i64, DbError> {
    let next: i64 = tx.query_row(
        "SELECT COALESCE(MAX(run_number), 0) + 1 FROM workflow_runs WHERE workflow_id = ?1",
        [wf_id],
        |r| r.get(0),
    )?;
    Ok(next)
}

pub fn record_workflow_definition_version_on_conn(
    tx: &Connection,
    wf_id: &str,
    bot_id: &str,
    version: i64,
    def_sha256: &str,
    def_val: &Value,
    def_json: &str,
    created_at: i64,
) -> Result<String, DbError> {
    let behavior_sha256 = compute_behavior_sha256(def_val);
    tx.execute(
        "INSERT OR IGNORE INTO workflow_definition_versions \
         (workflow_id, definition_sha256, version, bot_id, definition_json, behavior_sha256, receipt_id, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7)",
        params![
            wf_id,
            def_sha256,
            version,
            bot_id,
            def_json,
            behavior_sha256,
            created_at
        ],
    )?;
    Ok(behavior_sha256)
}

pub fn backfill_workflow_definition_versions_on_conn(conn: &Connection) -> Result<usize, DbError> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='workflow_definition_versions')",
            [],
            |r| r.get(0),
        )?;
    if !has_table {
        return Ok(0);
    }
    let mut stmt = conn.prepare(
        "SELECT d.workflow_id, d.definition_sha256, d.version, d.bot_id, d.definition_json, d.updated_at \
         FROM workflow_definitions AS d \
         LEFT JOIN workflow_definition_versions AS v \
           ON v.workflow_id = d.workflow_id AND v.definition_sha256 = d.definition_sha256 \
         WHERE v.workflow_id IS NULL",
    )?;
    let missing = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut inserted = 0usize;
    for (wf_id, def_sha, version, bot_id, def_json, created_at) in missing {
        if let Ok(def_val) = serde_json::from_str::<Value>(&def_json) {
            let _ = record_workflow_definition_version_on_conn(
                conn,
                &wf_id,
                &bot_id,
                version,
                &def_sha,
                &def_val,
                &def_json,
                created_at.max(0),
            )?;
            inserted += 1;
        }
    }
    Ok(inserted)
}

pub(crate) fn get_definition_version_on_conn(
    conn: &Connection,
    wf_id: &str,
    def_sha256: &str,
) -> Result<Option<(i64, String, Value)>, DbError> {
    let row: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT version, behavior_sha256, definition_json \
             FROM workflow_definition_versions \
             WHERE workflow_id = ?1 AND definition_sha256 = ?2 LIMIT 1",
            params![wf_id, def_sha256],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((version, behavior_sha256, def_json)) = row else {
        return Ok(None);
    };
    let parsed: Value = serde_json::from_str(&def_json)?;
    Ok(Some((version, behavior_sha256, parsed)))
}

fn def_row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let p = |i, fb: Value| {
        r.get::<_, String>(i)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(fb)
    };
    let def_val = p(9, json!({}));
    let behavior_sha256 = compute_behavior_sha256(&def_val);
    Ok(json!({
        "workflowId": r.get::<_, String>(0)?, "botId": r.get::<_, String>(1)?, "version": r.get::<_, i64>(2)?,
        "definitionSha256": r.get::<_, String>(3)?, "behaviorSha256": behavior_sha256,
        "name": r.get::<_, String>(4)?, "description": r.get::<_, String>(5)?,
        "enabled": r.get::<_, i64>(6)? != 0, "trigger": p(7, json!({ "type": "manual" })), "skillIds": p(8, json!([])),
        "definition": def_val, "createdAt": r.get::<_, i64>(10)?, "updatedAt": r.get::<_, i64>(11)?
    }))
}

pub fn get_def_json(c: &Connection, bot_id: &str, wf_id: &str) -> Result<Value, DbError> {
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
) -> Result<(Value, String, Vec<Value>), DbError> {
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
    Ok((def, raw_def, validated))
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
    let bot_turn = step["kind"] == "bot_turn";
    let queue_kind = if server_step(step) {
        "ai"
    } else {
        jstr(step, "kind")
    };
    if queue_kind != kind {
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
    if server_step(step)
        && !bot_turn
        && (goal["operation"] != *step || goal["kind"] != step["kind"])
    {
        return Err(stale("Pinned link operation mismatch"));
    }
    if bot_turn
        && (goal["kind"] != "bot_turn"
            || ["assigneeBotId", "goalPrompt", "outputSchema"]
                .iter()
                .any(|k| goal[*k] != step[*k]))
    {
        return Err(stale("Bot turn goal mismatch"));
    }
    if let Some(goal_kind) = goal_obj.get("kind")
        && goal_kind.as_str() != step["kind"].as_str()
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
    input_sha256: &str,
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
        params![workflow_run_id, step_index, att, kind, status, input_sha256, oh, os, now],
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
    let fail_input_sha = load_handoff_goal_input_sha256_on_conn(
        tx,
        &link.workflow_run_id,
        link.step_index,
        link.generation,
    )
    .unwrap_or_else(|| {
        compute_handoff_input_sha256(&json!({
            "stepIndex": link.step_index,
            "generation": link.generation,
            "kind": "delegate_af",
        }))
    });
    record_workflow_step_raw_on_conn(
        tx,
        &link.workflow_run_id,
        link.step_index,
        "delegate_af",
        "failed",
        &fail_input_sha,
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
    let verified_input_sha = load_handoff_goal_input_sha256_on_conn(
        tx,
        &link.workflow_run_id,
        link.step_index,
        link.generation,
    )
    .unwrap_or_else(|| compute_step_input_sha256(rs.cur, "delegate_af", step, &rs.state));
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
        &verified_input_sha,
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
pub enum PredicateError {
    InvalidDefinition,
    MissingStateKey,
    NonNumericState,
}

impl PredicateError {
    pub fn code(self) -> &'static str {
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

pub fn eval_pred(state: &Map<String, Value>, pred: &Value) -> Result<bool, PredicateError> {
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

pub fn execute_tabular_query(
    step: &Value,
    state: &Map<String, Value>,
) -> Result<(Value, Value), String> {
    execute_tabular_query_with_deadline(step, state, None)
}

pub fn execute_tabular_query_with_deadline(
    step: &Value,
    state: &Map<String, Value>,
    deadline: Option<std::time::Instant>,
) -> Result<(Value, Value), String> {
    let (sql, table) = check_tabular_sql(jstr(step, "sql")).map_err(str::to_string)?;
    let (cols, rows) = parse_tabular_rows(step, state)?;
    if rows.len() > MAX_TABULAR_INPUT_ROWS {
        return Err("E_TABULAR_INPUT_TOO_MANY_ROWS".into());
    }
    let sq = |e: rusqlite::Error| format!("E_TABULAR_SQLITE:{e}");
    let mem = Connection::open_in_memory().map_err(sq)?;
    if let Some(dl) = deadline {
        mem.progress_handler(1_000, Some(move || std::time::Instant::now() >= dl))
            .map_err(sq)?;
    }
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

pub fn cap_value(value: Value, max_bytes: usize) -> (Value, usize, bool) {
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

pub struct FileStepScope {
    pub data_dir: PathBuf,
    pub protected_login_dirs: ProtectedLoginDirs,
}

fn exec_file_step(
    scope: Option<&FileStepScope>,
    step: &Value,
    rs: &mut RunState,
) -> Result<Value, (String, &'static str)> {
    let home = std::env::var("HOME").ok();
    exec_file_step_with_home(scope, home.as_deref(), step, rs)
}

pub fn exec_file_step_with_home(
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

pub struct RunState {
    pub run_id: String,
    pub bot_id: String,
    pub wf_id: String,
    pub count: i64,
    pub comp: usize,
    pub cur: usize,
    pub seq: i64,
    pub state: Map<String, Value>,
    pub taint: i64,
    pub ceil: i64,
    pub policy_epoch: i64,
}

impl RunState {
    pub fn load(c: &Connection, rid: &str) -> Result<(Value, Self), DbError> {
        let q = "SELECT workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at,run_number FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1";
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

    pub fn rec(
        &self,
        c: &Connection,
        idx: usize,
        k: &str,
        st: &str,
        input_sha256: &str,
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
        c.execute(
            iq,
            params![r, i, att, k, st, input_sha256, oh, os, llm, s, e],
        )?;
        Ok(())
    }

    pub(crate) fn restrict_model_output(&mut self, owner: &Value) {
        self.taint = 1;
        self.ceil = self
            .ceil
            .min(1)
            .min(owner["autonomyLevel"].as_i64().unwrap_or(0));
    }

    pub fn save(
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

    fn handoff(&self, c: &Connection, steps: &[Value], now: i64) -> Result<Value, DbError> {
        let step = &steps[self.cur];
        let (k, sn, ok) = (
            jstr(step, "kind"),
            jstr(step, "stepName"),
            step.get("outputKey").and_then(Value::as_str),
        );
        let capped = handed_input(step, &self.state);
        let mut goal = json!({ "stepIndex": self.cur, "stepName": sn, "kind": k, "outputKey": ok, "handedState": capped });
        if let Some(i) = paired_send(steps, self.cur) {
            goal["send"] = send_binding(&steps[i], i, &self.state).unwrap_or(Value::Null);
        }
        if matches!(k, "code" | "bounded_repair" | "parallel") {
            goal["operation"] = step.clone();
        }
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
            "parallel" => PARALLEL_STEP_DEADLINE_MS,
            _ => 300_000,
        };
        let dl = now
            + step["deadlineMs"]
                .as_i64()
                .unwrap_or(def_dl)
                .clamp(1_000, 86_400_000);
        let gs = serde_json::to_string(&goal)?;
        let iq = "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'dispatched',NULL,NULL,?9,?9)";
        c.execute(
            iq,
            params![
                hid,
                r,
                ci,
                gn,
                if server_step(step) { "ai" } else { k },
                sh,
                gs,
                dl,
                now
            ],
        )?;
        let handoff_input_sha = compute_handoff_input_sha256(&goal);
        let out = json!({ "stepName": sn, "outputKey": ok, "handoffId": hid, "generation": gn });
        self.rec(
            c,
            self.cur,
            k,
            "waiting_handoff",
            &handoff_input_sha,
            &out,
            (0, now, now),
        )?;
        Ok(json!({ "handoffId": hid, "generation": gn, "kind": k }))
    }
}

pub fn execute_steps(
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
        if rs.cur == 0 {
            parallel::check_state(steps, &rs.state)?;
        }
        if pinned_steps(steps) {
            if rs.seq == 0 {
                let pins = workflow_policy_pins(c, &rs.bot_id, steps)?;
                c.execute(
                    "UPDATE workflow_runs SET bot_policy_pins_json=?2 WHERE workflow_run_id=?1 AND bot_policy_pins_json IS NULL",
                    params![rid, pins.to_string()],
                )?;
            }
            check_run_policy_pins(c, rid)?;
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
        if matches!(
            kind,
            "ai" | "bot_turn"
                | "parallel"
                | "bounded_repair"
                | "review"
                | "ask_owner"
                | "delegate_af"
                | "code"
        ) && !(matches!(kind, "delegate_af" | "code" | "bounded_repair")
            && (rs.taint == 1 || rs.ceil <= 1))
        {
            let pending = rs.handoff(c, steps, now)?;
            rs.save(c, "WAITING_HANDOFF", rs.comp, rs.cur, now)?;
            return Ok((RunState::load(c, rid)?.0, Some(pending), None));
        }
        let step_input_sha = compute_step_input_sha256(rs.cur, kind, step, &rs.state);
        let (mut next_i, mut skip) = (rs.cur + 1, 0usize);
        let mut predicate_error = None;
        let res: Result<Value, (String, &'static str)> = match kind {
            "effect_send" if rs.taint == 1 || rs.ceil <= 1 => {
                Err(("E_POLICY_ASK_CEILING".into(), "NEEDS_YOU"))
            }
            "effect_send" => {
                if effect_send::prepare(c, &rs, step, &step_input_sha, now)? {
                    rs.save(c, "NEEDS_YOU", rs.comp, rs.cur, now)?;
                    return Ok((RunState::load(c, rid)?.0, None, None));
                }
                Err(("E_SEND_REAPPROVAL_REQUIRED".into(), "NEEDS_YOU"))
            }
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
                        () if steps[rs.cur + 1..tgt].iter().any(|s| {
                            matches!(
                                jstr(s, "kind"),
                                "check" | "code" | "bounded_repair" | "effect_send" | "parallel"
                            )
                        }) =>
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
            "extract" => match eval_extract_step(step, &rs.state) {
                Ok((val, sum)) => {
                    if let Some(k) = &okey {
                        rs.state.insert(k.clone(), val);
                    }
                    Ok(sum)
                }
                Err(c) => Err(sf(c)),
            },
            "file" => exec_file_step(files, step, &mut rs),
            "connector_read" => Err(sf("E_WF_CONNECTOR_CONTEXT_REQUIRED")),
            "code" | "bounded_repair" if rs.taint == 1 || rs.ceil <= 1 => {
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
                rs.rec(
                    c,
                    rs.cur,
                    kind,
                    "failed",
                    &step_input_sha,
                    &out,
                    (0, now, now),
                )?;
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
                let skip_kind = jstr(sk, "kind");
                let skip_input_sha = compute_step_input_sha256(si, skip_kind, sk, &rs.state);
                rs.rec(
                    c,
                    si,
                    skip_kind,
                    "skipped",
                    &skip_input_sha,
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
        rs.rec(
            c,
            rs.cur,
            kind,
            "succeeded",
            &step_input_sha,
            &out_v,
            (0, now, now),
        )?;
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

fn parse_expected_version(val: Option<&Value>) -> Result<Option<i64>, DbError> {
    let Some(v) = val.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    v.as_i64()
        .filter(|&n| n >= 1)
        .map(Some)
        .ok_or_else(|| bd("expectedVersion must be a positive integer"))
}

fn parse_expected_sha256(val: Option<&Value>) -> Result<Option<&str>, DbError> {
    let Some(v) = val.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    v.as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .map(Some)
        .ok_or_else(|| bd("expectedSha256 must be 64 lowercase hex characters"))
}

pub(crate) fn upsert_def_on_tx(
    tx: &Connection,
    bot_id: &str,
    wf_opt: Option<&str>,
    val: &Value,
    create: bool,
    now: i64,
    invalidate_personal_definition: InvalidatePersonalDefinitionFn,
) -> Result<Value, DbError> {
    let obj = val.as_object().ok_or_else(|| bd("Body must be object"))?;
    let (expected_ver, expected_sha) = if create {
        (None, None)
    } else {
        (
            parse_expected_version(obj.get("expectedVersion"))?,
            parse_expected_sha256(obj.get("expectedSha256"))?,
        )
    };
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
    let (bid, _) = bot_info(tx, bot_id)?;
    let (prev_ver, prev_sha, mut d): (Option<i64>, Option<String>, Map<String, Value>) = if create {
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
        if expected_ver.is_some_and(|v| v != pv) || expected_sha.is_some_and(|s| s != ps.as_str()) {
            return Err(cf(
                "workflow_definition_conflict",
                format!(
                    "Workflow {wf_id} definition changed (currentVersion={pv}, currentSha256={ps}). Reload and try again."
                ),
            ));
        }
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
        d.insert("skillIds".into(), Value::Array(validate_skill_ids(v)?));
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
    check_link_authority(obj, d["steps"].as_array().ok_or_else(|| bd("steps"))?)?;
    let ver = if create {
        1
    } else {
        d["version"].as_i64().unwrap_or(1) + i64::from(bump)
    };
    d.insert("version".into(), json!(ver));
    let def_v = Value::Object(d);
    workflow_policy_pins(
        tx,
        &bid,
        def_v["steps"]
            .as_array()
            .ok_or_else(|| bd("missing steps"))?,
    )?;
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
    record_workflow_definition_version_on_conn(tx, &wf_id, &bid, ver, &sh, &def_v, &ds, now)?;
    if !create && (prev_ver != Some(ver) || prev_sha.as_deref() != Some(sh.as_str())) {
        invalidate_pending_handoffs_on_def_change(tx, &bid, &wf_id, now)?;
    }
    invalidate_personal_definition(tx, &bid, &wf_id, Some(&sh))?;
    let ev_n = if create {
        "workflow.definition.created"
    } else {
        "workflow.definition.updated"
    };
    let ev = json!({ "workflowId": wf_id, "botId": bid, "version": ver, "definitionSha256": sh });
    append_event_on_conn(tx, None, ev_n, &ev)?;
    get_def_json(tx, &bid, &wf_id)
}

fn upsert_def_tx(
    conn: &Connection,
    bot_id: &str,
    wf_opt: Option<&str>,
    val: &Value,
    create: bool,
    invalidate_personal_definition: InvalidatePersonalDefinitionFn,
) -> Result<Value, DbError> {
    let now = now_millis();
    with_write_tx(conn, |tx| {
        upsert_def_on_tx(
            tx,
            bot_id,
            wf_opt,
            val,
            create,
            now,
            invalidate_personal_definition,
        )
    })
}

impl BotsDb<'_> {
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
        let invalidate = self.deps.invalidate_personal_definition;
        self.with_conn(|c| upsert_def_tx(c, bot_id, None, body, true, invalidate))
    }
    pub fn update_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        let invalidate = self.deps.invalidate_personal_definition;
        self.with_conn(|c| upsert_def_tx(c, bot_id, Some(wf_id), patch, false, invalidate))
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
                (self.deps.invalidate_personal_definition)(tx, &bid, wf_id, None)?;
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

    pub fn file_step_scope(&self) -> Option<FileStepScope> {
        Some(FileStepScope {
            data_dir: self.data_dir()?.to_path_buf(),
            protected_login_dirs: self.deps.protected_login_dirs?,
        })
    }

    pub fn start_bot_workflow_run_with_delegate_af(
        &self,
        bot_id: &str,
        wf_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.start_bot_workflow_run_inner(bot_id, wf_id, body, true)
    }

    pub fn start_bot_workflow_run_inner(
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
            let (def, raw_def, steps) = load_validated_def_on_conn(tx, &bid, wf_id)?;
            check_link_authority(obj,&steps)?;
            parallel::check_state(&steps,&init)?;
            let nonmanual_send=def["definition"]["trigger"]["type"]!="manual"
                && steps.iter().any(|s|s["kind"]=="effect_send");
            let taint=taint.max(i64::from(nonmanual_send));
            let ceil=if taint==1 {ceil.min(1)} else {ceil};
            if steps.iter().any(|s| s["kind"] == "connector_read") {
                return Err(br("Use the authorized workflow read route"));
            }
            if !allow_delegate_af_handoff && taint == 0 && ceil > 1 && steps.iter().any(|s| jstr(s, "kind") == "delegate_af") {
                return Err(delegate_af_unavailable());
            }
            if has_row(tx, "workflow_runs", "workflow_run_id", &rid)? { return Err(cf("workflow_run_exists", format!("Run {rid} exists"))); }
            let is = serde_json::to_string(&Value::Object(init))?;
            let (ver, sha, ish, sc) = (def["version"].as_i64().unwrap_or(1), jstr(&def, "definitionSha256"), sha256_lower_hex(is.as_bytes()), steps.len() as i64);
            let _ = record_workflow_definition_version_on_conn(tx, wf_id, &bid, ver, sha, &def["definition"], &raw_def, now)?;
            let run_number = next_workflow_run_number_on_conn(tx, wf_id)?;
            let q = "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at,run_number) VALUES (?1,?2,?3,?4,?5,'PENDING',?6,0,0,0,?7,?8,?9,?10,?11,?12,?12,?13)";
            tx.execute(q, params![rid, wf_id, ver, sha, bid, sc, is, ish, taint, ceil, ep, now, run_number])?;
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

    pub fn complete_workflow_handoff_with_now<F: Fn() -> i64>(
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
            if pinned_steps(&steps) {
                check_run_policy_pins(tx, run_id)?;
            }
            if server_step(&steps[rs.cur]) && decision.advances() {
                return Err(cf("workflow_model_required", "This step requires a server claim".into()));
            }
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
            if decision.advances() && paired_send(&steps,rs.cur).is_some(){
                effect_send::reserve(tx,&rs,handoff_id,&goal_json,&capped,now)?;
            }
            let handoff_input_sha = compute_goal_json_input_sha256(&goal_json);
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
                rs.rec(tx, step_idx, jstr(&steps[step_idx], "kind"), decision.step_status(), &handoff_input_sha, &out, (0, h_cr, now))?;
                rs.save(tx, "CANCELLED", rs.comp, rs.cur, now)?;
            } else {
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded',updated_at=?3 WHERE workflow_run_id=?1 AND step_index=?2 AND state IN ('queued','dispatched')",
                    params![run_id, s_idx, now],
                )?;
                let sname = steps.get(rs.cur).map(|s| jstr(s, "stepName")).unwrap_or("");
                let okey = steps.get(rs.cur).and_then(|s| s["outputKey"].as_str()).map(str::to_string);
                if let Some(ok) = &okey { rs.state.insert(ok.clone(), capped.clone()); }
                if step_taints_model_output(&steps[rs.cur], &steps) {
                    rs.restrict_model_output(&bot);
                }
                let out = json!({ "stepName": sname, "outputKey": okey, "result": capped });
                rs.rec(tx, rs.cur, &kind, decision.step_status(), &handoff_input_sha, &out, (i64::from(matches!(kind.as_str(), "ai" | "review")), h_cr, now))?;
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
                if pinned_steps(&steps) {
                    check_run_policy_pins(tx, &rs.run_id)?;
                }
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
                let policy = (self.deps.evaluate_af_delegation_policy)(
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
                approve_bot_approval_only_on_tx(tx, &rs.bot_id, &approval_id, actor, now, false)?;
                let consume = AfDelegationApprovalConsume {
                    approval_id,
                    actor: actor.to_string(),
                    payload_sha256,
                    policy_epoch: approval_epoch,
                    allow_pending_improvement: false,
                    expected_head_sha: None,
                };
                let delegation = submit_af_delegation_on_conn(
                    tx,
                    &input.create,
                    Some(&input.submit_json),
                    Some(&consume),
                    self.deps.reject_personal_action,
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
                     state_sha256, taint, authority_ceiling, policy_epoch, created_at, updated_at, run_number \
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
