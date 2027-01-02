use std::collections::{BTreeMap, BTreeSet};

use af_desk_db::bot_workflows::{MAX_WORKFLOW_STEPS, parallel, workflow_has_model};
use af_desk_db::workflow_trials::{
    MODEL_CALL_LIMIT, MODEL_WALL_TIMEOUT_MS, compute_canonical_sha256, trial_wall_cap,
};
use serde_json::{Map, Value, from_value, json};

use crate::workflow_trial::effects::TrialOverlayFs;
use crate::workflow_trial::tools::{
    EffectClass, is_known_tool_id, required_tool_for_step, tool_effect_class,
};

const ALLOWED_LOCKED_SPEC_KEYS: &[&str] = &[
    "schema",
    "allowedToolIds",
    "scope",
    "forbiddenEffects",
    "acceptance",
    "mustReach",
    "approvalBefore",
    "protectedSteps",
    "preserve",
    "triggerProfile",
    "limits",
    "intentText",
    "inputs",
];

const ALLOWED_SCOPE_KEYS: &[&str] = &["projectId", "readPaths", "writePaths", "delegateRepoIds"];
const ALLOWED_LIMITS_KEYS: &[&str] = &["maxAttempts", "maxModelCalls", "wallMs", "maxTokens"];
const ALLOWED_PROTECTED_STEP_KEYS: &[&str] = &["stepSha256", "kind", "beforeEffectClasses"];

pub const KNOWN_STEP_KINDS: &[&str] = &[
    "check",
    "decide_rule",
    "tabular_query",
    "extract",
    "file",
    "connector_read",
    "code",
    "ai",
    "review",
    "ask_owner",
    "delegate_af",
    "bot_turn",
    "bounded_repair",
    "effect_send",
    "parallel",
];

pub fn is_reserved_target(target: &str) -> bool {
    is_known_tool_id(target) || KNOWN_STEP_KINDS.contains(&target)
}

#[derive(Debug, Clone, Default)]
pub struct ReachedTargets {
    pub tools: BTreeSet<String>,
    pub kinds: BTreeSet<String>,
    pub names: BTreeSet<String>,
}

impl ReachedTargets {
    pub fn record(&mut self, tool: Option<&str>, kind: &str, name: &str) {
        if let Some(t) = tool {
            self.tools.insert(t.to_string());
        }
        self.kinds.insert(kind.to_string());
        if !is_reserved_target(name) {
            self.names.insert(name.to_string());
        }
    }

    pub fn matches(&self, target: &str) -> bool {
        if is_known_tool_id(target) {
            self.tools.contains(target)
        } else if KNOWN_STEP_KINDS.contains(&target) {
            self.kinds.contains(target)
        } else {
            self.names.contains(target)
        }
    }
}

#[derive(Debug, Clone)]
pub struct FenceViolation {
    pub code: &'static str,
    pub message: String,
}

impl FenceViolation {
    fn invariant(msg: impl Into<String>) -> Self {
        Self {
            code: "invariant_violation",
            message: msg.into(),
        }
    }
}

pub(super) fn skip_rules(steps: &[Value], pos: usize) -> impl Iterator<Item = (usize, &Value)> {
    steps.iter().enumerate().take(pos).filter(move |(_, step)| {
        step["kind"] == "decide_rule"
            && ["thenNextIndex", "elseNextIndex"].iter().any(|key| {
                step[*key]
                    .as_u64()
                    .is_some_and(|target| target > pos as u64)
            })
    })
}

pub fn skips_check(steps: &[Value]) -> bool {
    steps.len() <= MAX_WORKFLOW_STEPS
        && steps
            .iter()
            .enumerate()
            .any(|(pos, step)| step["kind"] == "check" && skip_rules(steps, pos).next().is_some())
}

fn conditional_approval(steps: &[Value], pos: usize) -> bool {
    matches!(steps[pos]["kind"].as_str(), Some("ask_owner" | "review"))
        && skip_rules(steps, pos).next().is_some()
}

fn effect_counts(steps: &[Value], pos: usize, model_trial: bool) -> BTreeMap<EffectClass, usize> {
    let mut counts = BTreeMap::new();
    for class in parallel::walk(&steps[..pos]).filter_map(|s| tool_effect_class(s, model_trial)) {
        *counts.entry(class).or_default() += 1;
    }
    counts
}

fn later_classes(steps: &[Value], pos: usize, model_trial: bool) -> BTreeSet<EffectClass> {
    let prior = effect_counts(steps, pos, model_trial);
    parallel::walk(&steps[pos + 1..])
        .filter_map(|s| tool_effect_class(s, model_trial))
        .filter(|class| !prior.contains_key(class))
        .collect()
}

fn validate_stored_order(
    stored: &[Value],
    draft: &[Value],
    protections: &[Protection<'_>],
) -> Result<(), FenceViolation> {
    let mut used = BTreeSet::new();
    let model_trial = workflow_has_model(draft);
    for (pos, step) in stored.iter().enumerate() {
        if !matches!(
            step["kind"].as_str(),
            Some("ask_owner" | "review" | "check" | "code" | "bounded_repair")
        ) {
            continue;
        }
        let current = if conditional_approval(stored, pos) {
            if draft.get(pos) != Some(step) || !skip_rules(stored, pos).eq(skip_rules(draft, pos)) {
                return Err(FenceViolation::invariant(
                    "Stored conditional approval or its branch changed",
                ));
            }
            pos
        } else {
            protections
                .iter()
                .map(|p| p.position)
                .filter(|idx| !used.contains(idx) && draft[*idx] == *step)
                .min()
                .ok_or_else(|| FenceViolation::invariant("Stored protected step missing"))?
        };
        used.insert(current);
        let prior = effect_counts(stored, pos, model_trial);
        if effect_counts(draft, current, model_trial)
            .iter()
            .any(|(class, count)| *count > prior.get(class).copied().unwrap_or_default())
        {
            return Err(FenceViolation::invariant(
                "More effects precede a protected step",
            ));
        }
    }
    Ok(())
}

pub fn default_locked_spec(
    steps: &[Value],
    trigger_profile: &str,
    project_id: Option<&str>,
    stored: Option<&[Value]>,
) -> Value {
    let wall_cap = trial_wall_cap(steps);
    let model_trial = workflow_has_model(steps);
    let from_workflow = stored.is_some();
    let steps = stored.unwrap_or(steps);
    let mut allowed = BTreeSet::new();
    let mut protected = Vec::new();
    for (idx, step) in steps.iter().enumerate() {
        for tool in parallel::walk(std::slice::from_ref(step)).filter_map(required_tool_for_step) {
            allowed.insert(tool.to_string());
        }
        let kind = step.get("kind").and_then(Value::as_str).unwrap_or("");
        if matches!(
            kind,
            "check" | "ask_owner" | "review" | "code" | "bounded_repair"
        ) && !(from_workflow && conditional_approval(steps, idx))
        {
            protected.push(json!({
                "stepSha256": compute_canonical_sha256(step),
                "kind": kind,
                "beforeEffectClasses": later_classes(steps, idx, model_trial),
            }));
        }
    }
    if from_workflow {
        if model_trial && allowed.contains("model.text") {
            allowed.insert("model.bot_turn".to_string());
        }
        allowed.extend(["data.compute", "owner.ask", "model.review"].map(str::to_string));
    }
    if allowed.is_empty() {
        allowed.insert("data.compute".to_string());
    }
    json!({
        "schema": 1,
        "allowedToolIds": allowed.into_iter().collect::<Vec<_>>(),
        "scope": {
            "projectId": project_id,
        },
        "forbiddenEffects": ["financial", "destructive", "credential_fill"],
        "acceptance": [],
        "mustReach": [],
        "approvalBefore": [],
        "protectedSteps": protected,
        "preserve": [],
        "triggerProfile": trigger_profile,
        "limits": {
            "maxAttempts": 3,
            "maxModelCalls": if model_trial { MODEL_CALL_LIMIT } else { 0 },
            "wallMs": wall_cap,
        },
    })
}

fn require_string_array(
    obj: &Map<String, Value>,
    key: &str,
    required: bool,
) -> Result<Option<BTreeSet<String>>, FenceViolation> {
    let Some(val) = obj.get(key) else {
        if required {
            return Err(FenceViolation::invariant(format!(
                "lockedSpec.{key} is required"
            )));
        }
        return Ok(None);
    };
    let arr = val
        .as_array()
        .ok_or_else(|| FenceViolation::invariant(format!("lockedSpec.{key} must be an array")))?;
    let mut out = BTreeSet::new();
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            FenceViolation::invariant(format!("lockedSpec.{key} entries must be strings"))
        })?;
        out.insert(s.to_string());
    }
    Ok(Some(out))
}

fn require_array(obj: &Map<String, Value>, key: &str) -> Result<Vec<Value>, FenceViolation> {
    let Some(val) = obj.get(key) else {
        return Ok(Vec::new());
    };
    val.as_array()
        .cloned()
        .ok_or_else(|| FenceViolation::invariant(format!("lockedSpec.{key} must be an array")))
}

fn validate_scope_object(
    obj: &Map<String, Value>,
    expected_project_id: Option<&str>,
) -> Result<(), FenceViolation> {
    let Some(scope_val) = obj.get("scope") else {
        return Ok(());
    };
    let scope = scope_val
        .as_object()
        .ok_or_else(|| FenceViolation::invariant("lockedSpec.scope must be an object"))?;
    for key in scope.keys() {
        if !ALLOWED_SCOPE_KEYS.contains(&key.as_str()) {
            return Err(FenceViolation::invariant(format!(
                "Unknown lockedSpec.scope field '{key}'"
            )));
        }
    }
    for arr_key in ["readPaths", "writePaths", "delegateRepoIds"] {
        let _ = require_string_array(scope, arr_key, false)?;
    }
    if let Some(pid_val) = scope.get("projectId") {
        if pid_val.is_null() {
            if expected_project_id.is_some() {
                return Err(FenceViolation::invariant(
                    "lockedSpec.scope.projectId cannot clear bot project binding",
                ));
            }
        } else {
            let pid = pid_val.as_str().ok_or_else(|| {
                FenceViolation::invariant("lockedSpec.scope.projectId must be string or null")
            })?;
            if pid.is_empty() || pid.trim() != pid {
                return Err(FenceViolation::invariant(
                    "Invalid lockedSpec.scope.projectId",
                ));
            }
            if let Some(exp) = expected_project_id
                && pid != exp
            {
                return Err(FenceViolation::invariant(
                    "lockedSpec.scope.projectId does not match bot/request projectId",
                ));
            }
        }
    }
    Ok(())
}

fn validate_limits_object(obj: &Map<String, Value>, cap: i64) -> Result<i64, FenceViolation> {
    let Some(limits_val) = obj.get("limits") else {
        return Ok(cap);
    };
    let limits = limits_val
        .as_object()
        .ok_or_else(|| FenceViolation::invariant("lockedSpec.limits must be an object"))?;
    for key in limits.keys() {
        if !ALLOWED_LIMITS_KEYS.contains(&key.as_str()) {
            return Err(FenceViolation::invariant(format!(
                "Unknown lockedSpec.limits field '{key}'"
            )));
        }
    }
    if let Some(ma) = limits.get("maxAttempts")
        && ma.as_i64().filter(|&n| (1..=3).contains(&n)).is_none()
    {
        return Err(FenceViolation::invariant(
            "lockedSpec.limits.maxAttempts must be in 1..=3",
        ));
    }
    if let Some(mc) = limits.get("maxModelCalls")
        && mc.as_i64().filter(|&n| (0..=24).contains(&n)).is_none()
    {
        return Err(FenceViolation::invariant(
            "lockedSpec.limits.maxModelCalls must be in 0..=24",
        ));
    }
    if let Some(mt) = limits.get("maxTokens")
        && mt.as_u64().is_none()
    {
        return Err(FenceViolation::invariant(
            "lockedSpec.limits.maxTokens must be a non-negative integer",
        ));
    }
    let wall_ms = match limits.get("wallMs") {
        Some(w) => w
            .as_i64()
            .filter(|&n| (1..=cap).contains(&n))
            .ok_or_else(|| {
                FenceViolation::invariant("lockedSpec.limits.wallMs exceeds stage timeout")
            })?,
        None => cap,
    };
    Ok(wall_ms)
}

enum ProtectedStepOrder {
    AllEffects,
    EffectClasses(BTreeSet<EffectClass>),
}

impl ProtectedStepOrder {
    fn covers(&self, base: &Self) -> bool {
        match (self, base) {
            (Self::AllEffects, _) => true,
            (Self::EffectClasses(_), Self::AllEffects) => false,
            (Self::EffectClasses(current), Self::EffectClasses(required)) => {
                required.is_subset(current)
            }
        }
    }

    fn permits(&self, steps: &[Value], pos: usize) -> bool {
        let model_trial = workflow_has_model(steps);
        !parallel::walk(&steps[..pos])
            .filter_map(|s| tool_effect_class(s, model_trial))
            .any(|class| match self {
                Self::AllEffects => true,
                Self::EffectClasses(classes) => classes.contains(&class),
            })
    }
}

struct ProtectedStep<'a> {
    sha: Option<&'a str>,
    kind: Option<&'a str>,
    order: ProtectedStepOrder,
}

impl<'a> ProtectedStep<'a> {
    fn parse(entry: &'a Value) -> Result<Self, FenceViolation> {
        let obj = entry
            .as_object()
            .ok_or_else(|| FenceViolation::invariant("protectedSteps entry must be an object"))?;
        if obj
            .keys()
            .any(|key| !ALLOWED_PROTECTED_STEP_KEYS.contains(&key.as_str()))
        {
            return Err(FenceViolation::invariant("Unknown protectedSteps field"));
        }
        let field = |key: &str| {
            obj.get(key)
                .map(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| FenceViolation::invariant("Invalid protected step selector"))
                })
                .transpose()
        };
        let sha = field("stepSha256")?;
        let kind = field("kind")?;
        if sha.is_none() && kind.is_none() || kind.is_some_and(|k| !KNOWN_STEP_KINDS.contains(&k)) {
            return Err(FenceViolation::invariant("Invalid protected step selector"));
        }
        let order = match obj.get("beforeEffectClasses") {
            None => ProtectedStepOrder::AllEffects,
            Some(value)
                if value
                    .as_array()
                    .is_some_and(|classes| classes.iter().all(Value::is_string)) =>
            {
                ProtectedStepOrder::EffectClasses(
                    from_value(value.clone())
                        .map_err(|_| FenceViolation::invariant("Invalid beforeEffectClasses"))?,
                )
            }
            Some(_) => return Err(FenceViolation::invariant("Invalid beforeEffectClasses")),
        };
        Ok(Self { sha, kind, order })
    }

    fn covers(&self, base: &Self) -> bool {
        base.sha.is_none_or(|sha| self.sha == Some(sha))
            && base.kind.is_none_or(|kind| self.kind == Some(kind))
            && self.order.covers(&base.order)
    }
}

struct Protection<'a> {
    position: usize,
    guard: ProtectedStep<'a>,
}

fn protected_positions<'a>(
    steps: &'a [Value],
    spec: &'a Value,
) -> Result<Vec<Protection<'a>>, FenceViolation> {
    let Some(entries) = spec.get("protectedSteps") else {
        return Ok(Vec::new());
    };
    let entries = entries
        .as_array()
        .filter(|a| a.len() <= steps.len())
        .ok_or_else(|| FenceViolation::invariant("Invalid protectedSteps array"))?;
    let shas: Vec<_> = steps.iter().map(compute_canonical_sha256).collect();
    let mut used = BTreeSet::new();
    let mut protections = Vec::new();
    for entry in entries {
        let mut guard = ProtectedStep::parse(entry)?;
        let position = (0..steps.len())
            .find(|&pos| {
                !used.contains(&pos)
                    && skip_rules(steps, pos).next().is_none()
                    && match guard.sha {
                        Some(sha) => shas[pos] == sha,
                        None => steps[pos]["kind"].as_str() == guard.kind,
                    }
            })
            .ok_or_else(|| FenceViolation::invariant("Protected step is missing or modified"))?;
        let actual_kind = steps[position]["kind"].as_str();
        if guard.kind.is_some() && guard.kind != actual_kind {
            return Err(FenceViolation::invariant(
                "Protected step kind does not match its SHA",
            ));
        }
        guard.kind = guard.kind.or(actual_kind);
        if !guard.order.permits(steps, position) {
            return Err(FenceViolation::invariant("Protected step is out of order"));
        }
        used.insert(position);
        protections.push(Protection { position, guard });
    }
    Ok(protections)
}

pub(super) fn protected_steps_ran(
    steps: &[Value],
    spec: &Value,
    executed: &BTreeSet<usize>,
) -> bool {
    protected_positions(steps, spec)
        .is_ok_and(|guards| guards.iter().all(|g| executed.contains(&g.position)))
}

pub fn locked_spec_wall_ms(locked_spec: &Value, steps: &[Value]) -> i64 {
    let cap = trial_wall_cap(steps);
    locked_spec
        .pointer("/limits/wallMs")
        .and_then(Value::as_i64)
        .filter(|&n| (1..=cap).contains(&n))
        .unwrap_or(cap)
}

pub fn locked_spec_scope_paths(locked_spec: &Value, key: &str) -> Option<BTreeSet<String>> {
    locked_spec
        .pointer(&format!("/scope/{key}"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
}

fn check_against_base_locked_spec(
    base: &Value,
    cur_obj: &Map<String, Value>,
    allowed_tools: &BTreeSet<String>,
    forbidden_effects: &BTreeSet<String>,
    must_reach: &BTreeSet<String>,
    approval_before: &BTreeSet<String>,
    preserve: &BTreeSet<String>,
    cur_protected: &[Protection<'_>],
    cur_acceptance: &[Value],
    wall_cap: i64,
) -> Result<(), FenceViolation> {
    let base_obj = base
        .as_object()
        .ok_or_else(|| FenceViolation::invariant("baseLockedSpec must be an object"))?;
    if base_obj
        .keys()
        .any(|key| !ALLOWED_LOCKED_SPEC_KEYS.contains(&key.as_str()))
    {
        return Err(FenceViolation::invariant("Unknown baseLockedSpec field"));
    }
    validate_scope_object(base_obj, None)?;
    validate_limits_object(base_obj, wall_cap.max(MODEL_WALL_TIMEOUT_MS))?;
    let base_allowed = require_string_array(base_obj, "allowedToolIds", false)?.unwrap_or_default();
    if base_obj.contains_key("allowedToolIds") && !allowed_tools.is_subset(&base_allowed) {
        return Err(FenceViolation::invariant(
            "allowedToolIds cannot be widened beyond baseLockedSpec",
        ));
    }
    let base_preserve = require_string_array(base_obj, "preserve", false)?.unwrap_or_default();
    if !base_preserve.is_subset(preserve) {
        return Err(FenceViolation::invariant(
            "preserve invariants cannot be removed from lockedSpec",
        ));
    }
    let base_forbidden =
        require_string_array(base_obj, "forbiddenEffects", false)?.unwrap_or_default();
    if !base_forbidden.is_subset(forbidden_effects) {
        return Err(FenceViolation::invariant(
            "forbiddenEffects cannot be relaxed from lockedSpec",
        ));
    }
    let base_must = require_string_array(base_obj, "mustReach", false)?.unwrap_or_default();
    if !base_must.is_subset(must_reach) {
        return Err(FenceViolation::invariant(
            "mustReach invariants cannot be removed from lockedSpec",
        ));
    }
    let base_approval =
        require_string_array(base_obj, "approvalBefore", false)?.unwrap_or_default();
    if !base_approval.is_subset(approval_before) {
        return Err(FenceViolation::invariant(
            "approvalBefore invariants cannot be removed from lockedSpec",
        ));
    }
    let mut matched = BTreeSet::new();
    for entry in &require_array(base_obj, "protectedSteps")? {
        let base_guard = ProtectedStep::parse(entry)?;
        let current = cur_protected
            .iter()
            .find(|p| !matched.contains(&p.position) && p.guard.covers(&base_guard))
            .ok_or_else(|| FenceViolation::invariant("Protected step or order weakened"))?;
        matched.insert(current.position);
    }
    let base_acc = require_array(base_obj, "acceptance")?;
    let cur_acc_shas: BTreeSet<String> = cur_acceptance
        .iter()
        .map(compute_canonical_sha256)
        .collect();
    for ba in &base_acc {
        if !cur_acc_shas.contains(&compute_canonical_sha256(ba)) {
            return Err(FenceViolation::invariant(
                "acceptance criteria cannot be removed or weakened from lockedSpec",
            ));
        }
    }
    if let Some(base_scope) = base_obj.get("scope").and_then(Value::as_object) {
        let cur_scope = cur_obj.get("scope").and_then(Value::as_object);
        for key in ["readPaths", "writePaths", "delegateRepoIds"] {
            if let Some(base_set) = require_string_array(base_scope, key, false)? {
                let Some(cur_s) = cur_scope else {
                    return Err(FenceViolation::invariant(format!(
                        "lockedSpec.scope.{key} cannot be removed"
                    )));
                };
                let Some(cur_set) = require_string_array(cur_s, key, false)? else {
                    return Err(FenceViolation::invariant(format!(
                        "lockedSpec.scope.{key} cannot be removed"
                    )));
                };
                if !cur_set.is_subset(&base_set) {
                    return Err(FenceViolation::invariant(format!(
                        "lockedSpec.scope.{key} cannot be widened beyond baseLockedSpec"
                    )));
                }
            }
        }
        if let Some(bpid) = base_scope.get("projectId").and_then(Value::as_str)
            && cur_scope
                .and_then(|s| s.get("projectId"))
                .and_then(Value::as_str)
                != Some(bpid)
        {
            return Err(FenceViolation::invariant(
                "lockedSpec.scope.projectId cannot be changed from baseLockedSpec",
            ));
        }
    }
    if let Some(base_limits) = base_obj.get("limits").and_then(Value::as_object) {
        let cur_limits = cur_obj.get("limits").and_then(Value::as_object);
        for key in ["maxAttempts", "maxModelCalls", "wallMs", "maxTokens"] {
            if let Some(bval) = base_limits.get(key).and_then(Value::as_u64) {
                let Some(cval) = cur_limits.and_then(|l| l.get(key)).and_then(Value::as_u64) else {
                    return Err(FenceViolation::invariant(format!(
                        "lockedSpec.limits.{key} cannot be removed"
                    )));
                };
                if cval > bval {
                    return Err(FenceViolation::invariant(format!(
                        "lockedSpec.limits.{key} cannot exceed baseLockedSpec"
                    )));
                }
            }
        }
    }
    Ok(())
}

pub fn validate_locked_spec_and_steps(
    steps: &[Value],
    locked_spec: &Value,
    claimed_locked_sha256: Option<&str>,
    expected_trigger_profile: &str,
    expected_project_id: Option<&str>,
    stored_steps: Option<&[Value]>,
    base_locked_specs: &[&Value],
    wall_cap: i64,
    allow_empty_draft: bool,
) -> Result<String, FenceViolation> {
    let obj = locked_spec
        .as_object()
        .ok_or_else(|| FenceViolation::invariant("lockedSpec must be an object"))?;
    for key in obj.keys() {
        if !ALLOWED_LOCKED_SPEC_KEYS.contains(&key.as_str()) {
            return Err(FenceViolation::invariant(format!(
                "Unknown lockedSpec field '{key}'"
            )));
        }
    }
    if obj.get("schema").and_then(Value::as_i64) != Some(1) {
        return Err(FenceViolation::invariant("lockedSpec.schema must be 1"));
    }
    if let Some(tp_val) = obj.get("triggerProfile") {
        let tp = tp_val.as_str().ok_or_else(|| {
            FenceViolation::invariant("lockedSpec.triggerProfile must be a string")
        })?;
        if tp != expected_trigger_profile {
            return Err(FenceViolation::invariant(
                "lockedSpec.triggerProfile does not match request triggerProfile",
            ));
        }
    }
    validate_scope_object(obj, expected_project_id)?;
    validate_limits_object(obj, wall_cap)?;

    let computed_sha = compute_canonical_sha256(locked_spec);
    if let Some(claimed) = claimed_locked_sha256
        && claimed != computed_sha
    {
        return Err(FenceViolation::invariant(
            "lockedSpecSha256 does not match canonical lockedSpec",
        ));
    }

    let allowed_tools = require_string_array(obj, "allowedToolIds", true)?.unwrap_or_default();
    for tool_id in &allowed_tools {
        if !is_known_tool_id(tool_id) {
            return Err(FenceViolation {
                code: "workflow_tool_not_allowed",
                message: format!("Unknown toolId '{tool_id}'"),
            });
        }
    }
    let forbidden_effects =
        require_string_array(obj, "forbiddenEffects", false)?.unwrap_or_default();
    let must_reach = require_string_array(obj, "mustReach", false)?.unwrap_or_default();
    let approval_before = require_string_array(obj, "approvalBefore", false)?.unwrap_or_default();
    let preserve = require_string_array(obj, "preserve", false)?.unwrap_or_default();
    if approval_before.iter().any(|id| !is_reserved_target(id)) {
        return Err(FenceViolation::invariant("Unknown approvalBefore target"));
    }
    if preserve
        .iter()
        .any(|key| !matches!(key.as_str(), "link_count" | "text_outside_href"))
    {
        return Err(FenceViolation::invariant("Unknown preserve invariant"));
    }
    let parsed_protected = protected_positions(steps, locked_spec)?;
    if let Some(stored) = stored_steps {
        validate_stored_order(stored, steps, &parsed_protected)?;
    }
    let acceptance_arr = require_array(obj, "acceptance")?;

    for base in base_locked_specs {
        check_against_base_locked_spec(
            base,
            obj,
            &allowed_tools,
            &forbidden_effects,
            &must_reach,
            &approval_before,
            &preserve,
            &parsed_protected,
            &acceptance_arr,
            wall_cap,
        )?;
    }

    let read_scope = locked_spec_scope_paths(locked_spec, "readPaths");
    let write_scope = locked_spec_scope_paths(locked_spec, "writePaths");
    let delegate_scope = locked_spec_scope_paths(locked_spec, "delegateRepoIds");

    let mut reached = ReachedTargets::default();
    let mut first_approval_idx: Option<usize> = None;

    for (idx, step) in steps
        .iter()
        .enumerate()
        .flat_map(|(i, s)| parallel::walk(std::slice::from_ref(s)).map(move |child| (i, child)))
    {
        let kind = step.get("kind").and_then(Value::as_str).unwrap_or("");
        let name = step.get("stepName").and_then(Value::as_str).unwrap_or("");
        let req_tool = required_tool_for_step(step);
        reached.record(req_tool, kind, name);

        if matches!(kind, "ask_owner" | "review") && first_approval_idx.is_none() {
            first_approval_idx = Some(idx);
        }

        if kind == "file" {
            let rel = step.get("relPath").and_then(Value::as_str).unwrap_or("");
            match step.get("mode").and_then(Value::as_str) {
                Some("read") if read_scope.as_ref().is_some_and(|s| !s.contains(rel)) => {
                    return Err(FenceViolation::invariant(format!(
                        "Read path '{rel}' is outside lockedSpec.scope.readPaths"
                    )));
                }
                Some("write") if write_scope.as_ref().is_some_and(|s| !s.contains(rel)) => {
                    return Err(FenceViolation::invariant(format!(
                        "Write path '{rel}' is outside lockedSpec.scope.writePaths"
                    )));
                }
                _ => {}
            }
        }
        if kind == "delegate_af" {
            let repo_id = step.get("repoId").and_then(Value::as_str).unwrap_or("");
            if delegate_scope
                .as_ref()
                .is_some_and(|s| !s.contains(repo_id))
            {
                return Err(FenceViolation::invariant(format!(
                    "repoId '{repo_id}' is outside lockedSpec.scope.delegateRepoIds"
                )));
            }
        }

        if let Some(tool) = req_tool {
            if !allowed_tools.contains(tool) {
                return Err(FenceViolation::invariant(format!(
                    "Step '{name}' requires tool '{tool}' outside allowedToolIds"
                )));
            }
            if approval_before.contains(tool) && !first_approval_idx.is_some_and(|ai| ai < idx) {
                return Err(FenceViolation::invariant(format!(
                    "Step '{name}' requires approvalBefore '{tool}' before execution"
                )));
            }
        }
        if approval_before.contains(kind) && !first_approval_idx.is_some_and(|ai| ai < idx) {
            return Err(FenceViolation::invariant(format!(
                "Step '{name}' requires approvalBefore '{kind}' before execution"
            )));
        }

        if let Some(eff_class) =
            tool_effect_class(step, workflow_has_model(steps)).map(EffectClass::action)
            && forbidden_effects.contains(eff_class)
        {
            return Err(FenceViolation::invariant(format!(
                "Step '{name}' triggers forbidden effect '{eff_class}'"
            )));
        }

        if preserve.contains("link_count") || preserve.contains("text_outside_href") {
            let mutates_links = step
                .get("preserveViolation")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || step
                    .get("dropAllLinks")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                || matches!(
                    step.get("command").and_then(Value::as_str),
                    Some("links.strip" | "links.delete_all")
                );
            if mutates_links {
                return Err(FenceViolation::invariant(
                    "Step violates preserve invariant for links",
                ));
            }
        }
    }

    if !approval_before.is_empty() && (0..steps.len()).any(|pos| conditional_approval(steps, pos)) {
        return Err(FenceViolation::invariant(
            "decide_rule branch cannot skip an approval barrier",
        ));
    }

    for target in must_reach
        .iter()
        .filter(|_| !allow_empty_draft || !steps.is_empty())
    {
        if !reached.matches(target) {
            return Err(FenceViolation::invariant(format!(
                "mustReach target '{target}' is absent from steps"
            )));
        }
    }

    Ok(computed_sha)
}

pub fn check_acceptance_vacuous(
    acceptance: &[Value],
    initial_state: &Map<String, Value>,
    empty_overlay: &TrialOverlayFs,
) -> bool {
    let checkable: Vec<&Value> = acceptance
        .iter()
        .filter(|a| a.get("kind").and_then(Value::as_str) != Some("human_judgement"))
        .collect();
    if checkable.is_empty() {
        return false;
    }
    let empty_reached = ReachedTargets::default();
    checkable.iter().all(|cond| {
        evaluate_single_acceptance(cond, initial_state, empty_overlay, &empty_reached).0
    })
}

pub fn evaluate_acceptance(
    acceptance: &[Value],
    final_state: &Map<String, Value>,
    overlay: &TrialOverlayFs,
    reached: &ReachedTargets,
) -> (bool, bool, Vec<Value>) {
    let mut all_passed = true;
    let mut needs_human = false;
    let mut results = Vec::with_capacity(acceptance.len());
    for cond in acceptance {
        let id = cond.get("id").and_then(Value::as_str).unwrap_or("");
        let kind = cond.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind == "human_judgement" {
            needs_human = true;
            results.push(json!({
                "id": id,
                "kind": kind,
                "passed": false,
                "reason": "needs_human_review",
            }));
            continue;
        }
        let (ok, reason) = evaluate_single_acceptance(cond, final_state, overlay, reached);
        if !ok {
            all_passed = false;
        }
        results.push(json!({
            "id": id,
            "kind": kind,
            "passed": ok,
            "reason": reason,
        }));
    }
    (all_passed, needs_human, results)
}

fn evaluate_single_acceptance(
    cond: &Value,
    state: &Map<String, Value>,
    overlay: &TrialOverlayFs,
    reached: &ReachedTargets,
) -> (bool, Option<&'static str>) {
    match cond.get("kind").and_then(Value::as_str).unwrap_or("") {
        "overlay_file_exists" => {
            let path = cond.get("path").and_then(Value::as_str).unwrap_or("");
            if overlay.has_overlay_file(path) {
                (true, None)
            } else {
                (false, Some("overlay_file_missing"))
            }
        }
        "overlay_file_bytes" => {
            let path = cond.get("path").and_then(Value::as_str).unwrap_or("");
            let min = cond.get("min").and_then(Value::as_u64).unwrap_or(0) as usize;
            let max = cond.get("max").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
            match overlay.overlay_file_bytes(path) {
                Some(len) if len >= min && len <= max => (true, None),
                Some(_) => (false, Some("overlay_file_bytes_out_of_range")),
                None => (false, Some("overlay_file_missing")),
            }
        }
        "overlay_file_contains_state" => {
            let path = cond.get("path").and_then(Value::as_str).unwrap_or("");
            let key = cond.get("stateKey").and_then(Value::as_str).unwrap_or("");
            let field = cond.get("field").and_then(Value::as_str);
            let Some(text) = overlay.overlay_file_text(path) else {
                return (false, Some("overlay_file_missing"));
            };
            let Some(val) = state.get(key) else {
                return (false, Some("state_key_missing"));
            };
            let needle = if let Some(f) = field {
                val.get("rows")
                    .and_then(Value::as_array)
                    .and_then(|rows| rows.first())
                    .and_then(|row| row.get(f))
                    .and_then(Value::as_str)
                    .or_else(|| val.get(f).and_then(Value::as_str))
            } else {
                val.as_str()
            };
            match needle {
                Some(n) if !n.is_empty() && text.contains(n) => (true, None),
                _ => (false, Some("overlay_content_mismatch")),
            }
        }
        "state_equals" => {
            let key = cond.get("stateKey").and_then(Value::as_str).unwrap_or("");
            let expected = cond.get("expected");
            if state.get(key) == expected && expected.is_some() {
                (true, None)
            } else {
                (false, Some("state_not_equal"))
            }
        }
        "state_number_range" => {
            let key = cond.get("stateKey").and_then(Value::as_str).unwrap_or("");
            let min = cond.get("min").and_then(Value::as_f64).unwrap_or(f64::MIN);
            let max = cond.get("max").and_then(Value::as_f64).unwrap_or(f64::MAX);
            match state.get(key).and_then(Value::as_f64) {
                Some(v) if v.is_finite() && v >= min && v <= max => (true, None),
                _ => (false, Some("state_number_out_of_range")),
            }
        }
        "state_row_count" => {
            let key = cond.get("stateKey").and_then(Value::as_str).unwrap_or("");
            let min = cond.get("min").and_then(Value::as_u64).unwrap_or(0) as usize;
            let max = cond.get("max").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
            let count = state.get(key).and_then(|v| {
                v.get("rowCount")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .or_else(|| v.get("rows").and_then(Value::as_array).map(Vec::len))
                    .or_else(|| v.as_array().map(Vec::len))
            });
            match count {
                Some(n) if n >= min && n <= max => (true, None),
                _ => (false, Some("state_row_count_mismatch")),
            }
        }
        "step_reached" => {
            let target = cond
                .get("target")
                .or_else(|| cond.get("toolId"))
                .or_else(|| cond.get("stepName"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if reached.matches(target) {
                (true, None)
            } else {
                (false, Some("step_not_reached"))
            }
        }
        _ => (false, Some("unknown_acceptance_kind")),
    }
}

pub fn string_set(val: Option<&Value>) -> BTreeSet<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}
