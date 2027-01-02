use std::collections::BTreeSet;

use super::{
    DbError, MAX_WORKFLOW_STEPS, Map, RESERVED_STATE_KEY_BOT_RUN_ID, Value, bd, jstr,
    validate_steps,
};

pub const MAX_OUTPUT_BYTES: usize = 32_768;
pub const MAX_BRANCHES: usize = 4;
pub const MAX_BRANCH_STEPS: usize = 8;

pub fn branches(step: &Value) -> impl Iterator<Item = &[Value]> {
    step["branches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|_| step["kind"] == "parallel")
        .filter_map(|b| b["steps"].as_array().map(Vec::as_slice))
}

pub fn children(step: &Value) -> impl Iterator<Item = &Value> {
    branches(step).flatten()
}

pub fn walk(steps: &[Value]) -> impl Iterator<Item = &Value> {
    steps
        .iter()
        .flat_map(|s| std::iter::once(s).chain(children(s)))
}

pub(super) fn validate(step: &Value) -> Result<(), DbError> {
    let lanes = step["branches"]
        .as_array()
        .ok_or_else(|| bd("parallel.branches"))?;
    if !(2..=MAX_BRANCHES).contains(&lanes.len())
        || step.as_object().is_none_or(|o| {
            o.keys()
                .any(|k| !matches!(k.as_str(), "kind" | "stepName" | "branches"))
        })
    {
        return Err(bd("parallel fields or branch count"));
    }
    for lane in lanes {
        let steps = lane["steps"]
            .as_array()
            .ok_or_else(|| bd("parallel branch steps"))?;
        if lane.as_object().is_none_or(|o| o.len() != 1)
            || !(1..=MAX_BRANCH_STEPS).contains(&steps.len())
            || steps
                .iter()
                .any(|s| !matches!(jstr(s, "kind"), "bot_turn" | "extract" | "tabular_query"))
        {
            return Err(bd("parallel branch size or step kind"));
        }
        validate_steps(steps)?;
    }
    Ok(())
}

pub(super) fn validate_keys(steps: &[Value]) -> Result<(), DbError> {
    if walk(steps).count() > MAX_WORKFLOW_STEPS {
        return Err(bd("parallel step limit"));
    }
    let mut used: BTreeSet<_> = steps
        .iter()
        .filter_map(|s| s["outputKey"].as_str())
        .map(str::trim)
        .collect();
    used.extend([RESERVED_STATE_KEY_BOT_RUN_ID, "lastHandoffOutput"]);
    for child in steps.iter().flat_map(children) {
        let key = jstr(child, "outputKey");
        if key.trim() != key || !used.insert(key) {
            return Err(bd("parallel outputKey collision"));
        }
    }
    Ok(())
}

pub fn check_state(steps: &[Value], state: &Map<String, Value>) -> Result<(), DbError> {
    if steps
        .iter()
        .flat_map(children)
        .any(|s| state.contains_key(jstr(s, "outputKey")))
    {
        return Err(bd("parallel outputKey already exists"));
    }
    Ok(())
}

pub fn join(
    step: &Value,
    output: &Value,
    state: &mut Map<String, Value>,
    taint: &mut i64,
    ceiling: &mut i64,
    model_cap: i64,
) -> Result<i64, DbError> {
    check_state(std::slice::from_ref(step), state)?;
    let patch = output.as_object().ok_or_else(|| bd("parallel result"))?;
    if patch.len() != children(step).count()
        || children(step).any(|s| !patch.contains_key(jstr(s, "outputKey")))
        || serde_json::to_vec(output)?.len() > MAX_OUTPUT_BYTES
    {
        return Err(bd("incomplete or oversized parallel result"));
    }
    let calls = children(step).filter(|s| s["kind"] == "bot_turn").count() as i64;
    *taint = (*taint).max(i64::from(super::step_taints_model_output(step, &[])));
    if calls > 0 {
        *ceiling = (*ceiling).min(1).min(model_cap);
    }
    state.extend(patch.clone());
    Ok(calls)
}
