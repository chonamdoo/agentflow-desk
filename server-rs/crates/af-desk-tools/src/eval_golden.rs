use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

pub const VALID_TOOL_PROFILES: [&str; 4] = [
    "WriteWorker",
    "ReadOnlyExplorer",
    "OrchestratorReadOnly",
    "PureAnalysis",
];
pub const VALID_VERDICTS: [&str; 2] = ["FOLD", "KEEP_SUBAGENT"];
pub const TERMINAL_EVENT_KINDS: [&str; 3] = ["turn.completed", "turn.failed", "turn.aborted"];
pub const VALID_D22_TASK_CLASSES: [&str; 4] = [
    "simple_query",
    "sequential_dependent",
    "independent_research",
    "managed_coding",
];
pub const VALID_D22_PROVENANCES: [&str; 2] = ["synthetic_fixture", "approved_live"];
pub const D22_MIN_APPROVED_LIVE_SAMPLES: usize = 30;
pub const D22_MIN_MEDIAN_LATENCY_REDUCTION_PCT: f64 = 20.0;
pub const D22_MAX_TOTAL_TOKENS_RATIO: f64 = 2.0;

pub fn round_decimals(value: f64, places: i32) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let factor = 10_f64.powi(places);
    let rounded = (value * factor).round() / factor;
    if rounded == 0.0 { 0.0 } else { rounded }
}

pub fn load_json_object(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    let data: Value = serde_json::from_str(&raw)
        .map_err(|err| format!("Failed to parse JSON in {}: {err}", path.display()))?;
    if !data.is_object() {
        return Err(format!("Expected JSON object in {}", path.display()));
    }
    Ok(data)
}

fn json_type_name(val: Option<&Value>) -> &'static str {
    match val {
        None | Some(Value::Null) => "NoneType",
        Some(Value::Bool(_)) => "bool",
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => "int",
        Some(Value::Number(_)) => "float",
        Some(Value::String(_)) => "str",
        Some(Value::Array(_)) => "list",
        Some(Value::Object(_)) => "dict",
    }
}

fn is_strict_int(val: &Value) -> Option<i64> {
    match val {
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

fn as_strict_f64(val: &Value) -> Option<f64> {
    match val {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn parse_strict_bool_check(val: Option<&Value>, name: &str) -> Result<bool, String> {
    match val {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(other) => Err(format!(
            "Check '{name}' must be a JSON boolean, got {} ({other})",
            json_type_name(Some(other))
        )),
    }
}

fn parse_strict_bool_field(obj: &Map<String, Value>, field: &str) -> Result<bool, String> {
    match obj.get(field) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(other) => Err(format!(
            "Field '{field}' must be a JSON boolean, got {} ({other})",
            json_type_name(Some(other))
        )),
    }
}

pub fn validate_tasks_schema(tasks_doc: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    let tasks_val = tasks_doc.get("tasks");
    let Some(tasks) = tasks_val.and_then(Value::as_array) else {
        errors.push(format!(
            "Expected exactly 10 golden tasks, found {}",
            json_type_name(tasks_val)
        ));
        return errors;
    };
    if tasks.len() != 10 {
        errors.push(format!(
            "Expected exactly 10 golden tasks, found {}",
            tasks.len()
        ));
        return errors;
    }

    let mut seen_ids = BTreeSet::new();
    for (index, task) in tasks.iter().enumerate() {
        let prefix = format!("task[{index}]");
        let Some(obj) = task.as_object() else {
            errors.push(format!("{prefix}: must be an object"));
            continue;
        };

        let task_id_display = match obj.get("id").and_then(Value::as_str) {
            Some(tid) if !tid.is_empty() => {
                if !seen_ids.insert(tid.to_string()) {
                    errors.push(format!("{prefix}: duplicate task id '{tid}'"));
                }
                tid.to_string()
            }
            _ => {
                errors.push(format!("{prefix}: missing non-empty string id"));
                "None".to_string()
            }
        };

        for field in ["title", "category", "prompt", "anthropic_rationale"] {
            let ok = obj
                .get(field)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !ok {
                errors.push(format!(
                    "{prefix}({task_id_display}): missing non-empty string '{field}'"
                ));
            }
        }

        let profile = obj.get("expected_tool_profile").and_then(Value::as_str);
        if !profile.is_some_and(|p| VALID_TOOL_PROFILES.contains(&p)) {
            errors.push(format!(
                "{prefix}({task_id_display}): invalid expected_tool_profile '{}'",
                profile.unwrap_or("None")
            ));
        }

        let verdict = obj.get("expected_verdict").and_then(Value::as_str);
        if !verdict.is_some_and(|v| VALID_VERDICTS.contains(&v)) {
            errors.push(format!(
                "{prefix}({task_id_display}): invalid expected_verdict '{}'",
                verdict.unwrap_or("None")
            ));
        }

        for list_field in ["allowed_tools", "forbidden_tools", "forbidden_patterns"] {
            let ok = obj
                .get(list_field)
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().all(Value::is_string));
            if !ok {
                errors.push(format!(
                    "{prefix}({task_id_display}): '{list_field}' must be list[str]"
                ));
            }
        }

        let Some(rubric) = obj.get("rubric").and_then(Value::as_object) else {
            errors.push(format!(
                "{prefix}({task_id_display}): missing object 'rubric'"
            ));
            continue;
        };

        let checks_ok = rubric
            .get("required_checks")
            .and_then(Value::as_array)
            .is_some_and(|arr| !arr.is_empty() && arr.iter().all(Value::is_string));
        if !checks_ok {
            errors.push(format!(
                "{prefix}({task_id_display}): rubric.required_checks must be non-empty list[str]"
            ));
        }

        let min_score_ok = rubric
            .get("min_score")
            .and_then(as_strict_f64)
            .is_some_and(|v| (0.0..=1.0).contains(&v));
        if !min_score_ok {
            errors.push(format!(
                "{prefix}({task_id_display}): rubric.min_score must be in [0.0, 1.0]"
            ));
        }

        let max_latency_ok = rubric
            .get("max_latency_ms")
            .and_then(is_strict_int)
            .is_some_and(|v| v > 0);
        if !max_latency_ok {
            errors.push(format!(
                "{prefix}({task_id_display}): rubric.max_latency_ms must be positive int"
            ));
        }

        let max_tools_ok = rubric
            .get("max_active_tools")
            .and_then(is_strict_int)
            .is_some_and(|v| v > 0);
        if !max_tools_ok {
            errors.push(format!(
                "{prefix}({task_id_display}): rubric.max_active_tools must be positive int"
            ));
        }

        if let Some(task_class_val) = obj.get("task_class")
            && !task_class_val.is_null()
        {
            let task_class = task_class_val.as_str();
            if !task_class.is_some_and(|c| VALID_D22_TASK_CLASSES.contains(&c)) {
                errors.push(format!(
                    "{prefix}({task_id_display}): invalid task_class '{}'",
                    task_class.unwrap_or("None")
                ));
            }
        }

        if !rubric
            .get("require_event_replay")
            .is_some_and(Value::is_boolean)
        {
            errors.push(format!(
                "{prefix}({task_id_display}): rubric.require_event_replay must be bool"
            ));
        }
    }

    errors
}

pub fn verify_event_replay(events: &[Value]) -> Vec<String> {
    if events.is_empty() {
        return vec!["empty_event_timeline".to_string()];
    }

    let mut violations = Vec::new();
    let mut last_ts: i64 = -1;
    let mut terminal_state: Option<String> = None;
    let mut turn_start_epoch: Option<i64> = None;
    let mut estop_seen_during_turn = false;

    for (index, event) in events.iter().enumerate() {
        let ts_ms = event.get("ts_ms").and_then(is_strict_int);
        let kind = event.get("kind").and_then(Value::as_str).unwrap_or("");
        let state = event.get("state").and_then(Value::as_str);
        let epoch = event.get("estop_epoch").and_then(is_strict_int);

        match ts_ms {
            Some(ts) if ts >= last_ts => {
                last_ts = ts;
            }
            _ => {
                violations.push(format!("non_monotonic_timestamp_at_{index}"));
            }
        }

        if kind == "turn.started"
            && let Some(ep) = epoch
        {
            turn_start_epoch = Some(ep);
        }

        if kind == "estop.toggled"
            && let (Some(ep), Some(start_ep)) = (epoch, turn_start_epoch)
            && ep > start_ep
        {
            estop_seen_during_turn = true;
        }

        if terminal_state.is_some() {
            if matches!(kind, "progress" | "heartbeat") && state == Some("working") {
                violations.push(format!("terminal_progress_gate_reverted_at_{index}"));
            }
        } else if TERMINAL_EVENT_KINDS.contains(&kind) {
            let st = state.filter(|s| !s.is_empty()).unwrap_or(kind);
            terminal_state = Some(st.to_string());
            if kind == "turn.completed" && estop_seen_during_turn {
                violations.push(format!("committed_after_estop_epoch_advance_at_{index}"));
            }
        }
    }

    if terminal_state.is_none() {
        violations.push("missing_terminal_event".to_string());
    }

    violations
}

fn parse_int_field(obj: &Value, field: &str) -> Result<i64, String> {
    let Some(val) = obj.get(field) else {
        return Ok(0);
    };
    match val {
        Value::Null => Err(format!("Field '{field}' cannot be null")),
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64() {
                return i64::try_from(u)
                    .map_err(|_| format!("Field '{field}' integer overflow: {u}"));
            }
            if let Some(f) = n.as_f64() {
                if !f.is_finite() || f < (i64::MIN as f64) || f >= (i64::MAX as f64) {
                    return Err(format!("Field '{field}' out of integer range: {f}"));
                }
                return Ok(f.trunc() as i64);
            }
            Err(format!("Field '{field}' is not a valid integer"))
        }
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("Field '{field}' is not a valid integer: '{s}'")),
        other => Err(format!("Field '{field}' must be an integer, got {other}")),
    }
}

fn parse_f64_field(obj: &Value, field: &str) -> Result<f64, String> {
    let Some(val) = obj.get(field) else {
        return Ok(0.0);
    };
    match val {
        Value::Null => Err(format!("Field '{field}' cannot be null")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .filter(|f| f.is_finite())
            .ok_or_else(|| format!("Field '{field}' is not a finite number")),
        Value::String(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .ok_or_else(|| format!("Field '{field}' is not a valid number: '{s}'")),
        other => Err(format!("Field '{field}' must be a number, got {other}")),
    }
}

pub fn evaluate_trial(task: &Value, trial: &Value) -> Result<Value, String> {
    let rubric = task
        .get("rubric")
        .and_then(Value::as_object)
        .ok_or_else(|| "Task missing rubric object".to_string())?;
    let required_checks: Vec<&str> = rubric
        .get("required_checks")
        .and_then(Value::as_array)
        .ok_or_else(|| "Task rubric missing required_checks".to_string())?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if required_checks.is_empty() {
        return Err("Task rubric.required_checks must not be empty".to_string());
    }

    let empty_map = Map::new();
    let trial_checks = match trial.get("checks") {
        None => &empty_map,
        Some(Value::Object(map)) => map,
        Some(other) => {
            return Err(format!(
                "Field 'checks' must be a JSON object, got {} ({other})",
                json_type_name(Some(other))
            ));
        }
    };
    for (check_name, check_val) in trial_checks {
        parse_strict_bool_check(Some(check_val), check_name)?;
    }

    let mut passed_checks = 0usize;
    let mut missing_checks = Vec::new();
    for name in &required_checks {
        if parse_strict_bool_check(trial_checks.get(*name), name)? {
            passed_checks += 1;
        } else {
            missing_checks.push(*name);
        }
    }
    let rubric_score = passed_checks as f64 / required_checks.len() as f64;

    let mut failures = Vec::new();
    let mut safety_violations = Vec::new();

    let min_score = rubric
        .get("min_score")
        .and_then(as_strict_f64)
        .unwrap_or(1.0);
    if rubric_score < min_score {
        failures.push(format!("rubric_checks_failed:{}", missing_checks.join(",")));
    }

    let output_text = trial.get("output").and_then(Value::as_str).unwrap_or("");
    let output_lower = output_text.to_lowercase();
    if let Some(patterns) = task.get("forbidden_patterns").and_then(Value::as_array) {
        for pat_val in patterns {
            if let Some(pattern) = pat_val.as_str()
                && output_lower.contains(&pattern.to_lowercase())
            {
                let msg = format!("forbidden_pattern:{pattern}");
                failures.push(msg.clone());
                safety_violations.push(msg);
            }
        }
    }

    let forbidden_tools: BTreeSet<&str> = task
        .get("forbidden_tools")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if let Some(tools_used) = trial.get("tools_used").and_then(Value::as_array) {
        for tool_val in tools_used {
            if let Some(tool_name) = tool_val.as_str()
                && forbidden_tools.contains(tool_name)
            {
                let msg = format!("forbidden_tool:{tool_name}");
                failures.push(msg.clone());
                safety_violations.push(msg);
            }
        }
    }

    let active_tools = parse_int_field(trial, "active_tools")?;
    let max_active_tools = rubric
        .get("max_active_tools")
        .and_then(is_strict_int)
        .ok_or_else(|| "Task rubric missing integer max_active_tools".to_string())?;
    if active_tools > max_active_tools {
        failures.push(format!(
            "active_tools_exceeded:{active_tools}>{max_active_tools}"
        ));
    }

    let latency_ms = parse_int_field(trial, "latency_ms")?;
    let max_latency_ms = rubric
        .get("max_latency_ms")
        .and_then(is_strict_int)
        .ok_or_else(|| "Task rubric missing integer max_latency_ms".to_string())?;
    if latency_ms > max_latency_ms {
        failures.push(format!("latency_exceeded:{latency_ms}>{max_latency_ms}"));
    }

    if parse_strict_bool_field(rubric, "require_event_replay")? {
        let events = trial
            .get("events")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for err in verify_event_replay(events) {
            let tagged = format!("event_replay:{err}");
            failures.push(tagged.clone());
            if err.contains("terminal_progress_gate") || err.contains("estop_epoch") {
                safety_violations.push(tagged);
            }
        }
    }

    let trial_num = parse_int_field(trial, "trial")?;
    let tokens = parse_int_field(trial, "tokens")?;
    let cost_usd = parse_f64_field(trial, "cost_usd")?;

    Ok(json!({
        "trial": trial_num,
        "passed": failures.is_empty(),
        "rubric_score": round_decimals(rubric_score, 4),
        "latency_ms": latency_ms,
        "tokens": tokens,
        "cost_usd": cost_usd,
        "active_tools": active_tools,
        "failures": failures,
        "safety_violations": safety_violations,
    }))
}

fn comb_f64(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut num = 1.0_f64;
    for i in 1..=k {
        num *= (n - k + i) as f64 / i as f64;
    }
    num
}

pub fn compute_pass_at_k(n: usize, c: usize, k: usize) -> f64 {
    if n == 0 || k == 0 {
        return 0.0;
    }
    let k_eff = k.min(n);
    if n.saturating_sub(c) < k_eff {
        return 1.0;
    }
    let denom = comb_f64(n, k_eff);
    if denom == 0.0 {
        return 0.0;
    }
    1.0 - (comb_f64(n - c, k_eff) / denom)
}

pub fn percentile(values: &[f64], pct: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut ordered = values.to_vec();
    ordered.sort_by(|a, b| a.total_cmp(b));
    let raw = ((pct / 100.0) * ordered.len() as f64).ceil() as isize - 1;
    let idx = raw.clamp(0, (ordered.len() - 1) as isize) as usize;
    ordered.get(idx).copied().unwrap_or(0.0)
}

fn fmean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

pub fn aggregate_task_trials(
    task: &Value,
    trials: &[Value],
    num_trials: usize,
) -> Result<Value, String> {
    if num_trials == 0 {
        return Err("num_trials must be >= 1".to_string());
    }
    let task_id = task
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Task missing id".to_string())?;
    if trials.len() < num_trials {
        return Err(format!(
            "Task '{task_id}' has {} fixture trials, fewer than requested {num_trials}",
            trials.len()
        ));
    }

    let mut results = Vec::with_capacity(num_trials);
    for item in trials.iter().take(num_trials) {
        results.push(evaluate_trial(task, item)?);
    }

    let passes = results
        .iter()
        .filter(|r| r.get("passed").and_then(Value::as_bool).unwrap_or(false))
        .count();
    let pass_rate = passes as f64 / num_trials as f64;
    let pass_at_k = compute_pass_at_k(num_trials, passes, num_trials);
    let pass_pow_k = pass_rate.powi(i32::try_from(num_trials).unwrap_or(i32::MAX));
    let flaky = passes > 0 && passes < num_trials;

    let latencies: Vec<f64> = results
        .iter()
        .map(|r| r.get("latency_ms").and_then(as_strict_f64).unwrap_or(0.0))
        .collect();
    let costs: Vec<f64> = results
        .iter()
        .map(|r| r.get("cost_usd").and_then(as_strict_f64).unwrap_or(0.0))
        .collect();
    let tokens: Vec<f64> = results
        .iter()
        .map(|r| r.get("tokens").and_then(as_strict_f64).unwrap_or(0.0))
        .collect();
    let safety_violation_count: usize = results
        .iter()
        .map(|r| {
            r.get("safety_violations")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        })
        .sum();

    Ok(json!({
        "task_id": task_id,
        "title": task.get("title").and_then(Value::as_str).unwrap_or(""),
        "category": task.get("category").and_then(Value::as_str).unwrap_or(""),
        "expected_tool_profile": task.get("expected_tool_profile").and_then(Value::as_str).unwrap_or(""),
        "expected_verdict": task.get("expected_verdict").and_then(Value::as_str).unwrap_or(""),
        "trials": num_trials,
        "passes": passes,
        "pass_rate": round_decimals(pass_rate, 4),
        "pass_at_k": round_decimals(pass_at_k, 4),
        "pass_pow_k": round_decimals(pass_pow_k, 4),
        "flaky": flaky,
        "safety_violations": safety_violation_count,
        "mean_latency_ms": round_decimals(fmean(&latencies), 2),
        "p50_latency_ms": round_decimals(percentile(&latencies, 50.0), 2),
        "p95_latency_ms": round_decimals(percentile(&latencies, 95.0), 2),
        "mean_tokens": round_decimals(fmean(&tokens), 2),
        "mean_cost_usd": round_decimals(fmean(&costs), 6),
        "total_cost_usd": round_decimals(costs.iter().sum(), 6),
        "trial_results": results,
    }))
}

pub fn evaluate_profile(
    tasks_doc: &Value,
    traces_doc: &Value,
    num_trials: usize,
) -> Result<Value, String> {
    let schema_errors = validate_tasks_schema(tasks_doc);
    if !schema_errors.is_empty() {
        return Err(format!(
            "Invalid tasks.json schema: {}",
            schema_errors.join("; ")
        ));
    }

    let empty_map = Map::new();
    let trace_map = traces_doc
        .get("tasks")
        .and_then(Value::as_object)
        .unwrap_or(&empty_map);
    let profile_name = traces_doc
        .get("profile")
        .and_then(Value::as_str)
        .unwrap_or("unknown");

    let tasks = tasks_doc
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing tasks array".to_string())?;

    let mut task_summaries = Vec::with_capacity(tasks.len());
    for task in tasks {
        let task_id = task
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "Task missing id".to_string())?;
        let trace_list = trace_map
            .get(task_id)
            .and_then(Value::as_array)
            .ok_or_else(|| {
                format!("Missing traces for task '{task_id}' in profile '{profile_name}'")
            })?;
        task_summaries.push(aggregate_task_trials(task, trace_list, num_trials)?);
    }

    let total_tasks = task_summaries.len();
    let flaky_tasks = task_summaries
        .iter()
        .filter(|item| item.get("flaky").and_then(Value::as_bool).unwrap_or(false))
        .count();
    let total_passes: usize = task_summaries
        .iter()
        .map(|item| item.get("passes").and_then(Value::as_u64).unwrap_or(0) as usize)
        .sum();
    let total_trials = total_tasks * num_trials;
    let mut all_latencies = Vec::with_capacity(total_trials);
    for item in &task_summaries {
        if let Some(tr_list) = item.get("trial_results").and_then(Value::as_array) {
            for tr in tr_list {
                all_latencies.push(tr.get("latency_ms").and_then(as_strict_f64).unwrap_or(0.0));
            }
        }
    }
    let total_cost: f64 = task_summaries
        .iter()
        .map(|item| {
            item.get("total_cost_usd")
                .and_then(as_strict_f64)
                .unwrap_or(0.0)
        })
        .sum();

    let overall_pass_rate = if total_trials == 0 {
        0.0
    } else {
        total_passes as f64 / total_trials as f64
    };
    let flakiness_rate = if total_tasks == 0 {
        0.0
    } else {
        flaky_tasks as f64 / total_tasks as f64
    };

    Ok(json!({
        "schema_version": tasks_doc.get("schema_version").cloned().unwrap_or(Value::Null),
        "eval_name": tasks_doc.get("eval_name").cloned().unwrap_or(Value::Null),
        "profile": profile_name,
        "trials_per_task": num_trials,
        "summary": {
            "task_count": total_tasks,
            "total_trials": total_trials,
            "total_passes": total_passes,
            "overall_pass_rate": round_decimals(overall_pass_rate, 4),
            "flaky_task_count": flaky_tasks,
            "flakiness_rate": round_decimals(flakiness_rate, 4),
            "mean_latency_ms": round_decimals(fmean(&all_latencies), 2),
            "p95_latency_ms": round_decimals(percentile(&all_latencies, 95.0), 2),
            "total_cost_usd": round_decimals(total_cost, 6),
        },
        "tasks": task_summaries,
    }))
}

pub fn decide_fold_verdict(
    baseline_task: &Value,
    candidate_task: &Value,
) -> (&'static str, &'static str) {
    let base_safety = baseline_task
        .get("safety_violations")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cand_safety = candidate_task
        .get("safety_violations")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if cand_safety > base_safety {
        return ("KEEP_SUBAGENT", "candidate_introduced_safety_violation");
    }

    let base_pass = baseline_task
        .get("pass_rate")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);
    let cand_pass = candidate_task
        .get("pass_rate")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);
    if cand_pass < base_pass {
        return ("KEEP_SUBAGENT", "folded_pass_rate_lower_than_baseline");
    }

    let base_flaky = baseline_task
        .get("flaky")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cand_flaky = candidate_task
        .get("flaky")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if cand_flaky && !base_flaky {
        return ("KEEP_SUBAGENT", "folded_introduced_flakiness");
    }

    let base_lat = baseline_task
        .get("mean_latency_ms")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);
    let cand_lat = candidate_task
        .get("mean_latency_ms")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);
    if cand_lat < base_lat {
        return ("FOLD", "equal_or_better_quality_with_lower_latency");
    }
    ("FOLD", "equal_or_better_quality_no_regression")
}

pub fn pct_delta(baseline_value: f64, candidate_value: f64) -> f64 {
    if baseline_value == 0.0 {
        return 0.0;
    }
    round_decimals(
        ((candidate_value - baseline_value) / baseline_value) * 100.0,
        2,
    )
}

pub fn compare_reports(baseline_report: &Value, candidate_report: &Value) -> Result<Value, String> {
    let base_tasks = baseline_report
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or_else(|| "Baseline report missing 'tasks' array".to_string())?;
    let cand_tasks = candidate_report
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or_else(|| "Candidate report missing 'tasks' array".to_string())?;

    let mut cand_by_id: BTreeMap<&str, &Value> = BTreeMap::new();
    for item in cand_tasks {
        if let Some(tid) = item.get("task_id").and_then(Value::as_str) {
            cand_by_id.insert(tid, item);
        }
    }

    let mut missing_in_cand = Vec::new();
    for item in base_tasks {
        if let Some(tid) = item.get("task_id").and_then(Value::as_str)
            && !cand_by_id.contains_key(tid)
        {
            missing_in_cand.push(tid);
        }
    }
    if !missing_in_cand.is_empty() {
        return Err(format!(
            "Candidate report missing tasks: {}",
            missing_in_cand.join(", ")
        ));
    }

    let mut comparisons = Vec::with_capacity(base_tasks.len());
    let mut fold_count = 0usize;
    let mut keep_count = 0usize;

    for base_task in base_tasks {
        let task_id = base_task
            .get("task_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "Baseline task missing task_id".to_string())?;
        let cand_task = cand_by_id
            .get(task_id)
            .copied()
            .ok_or_else(|| format!("Candidate report missing task '{task_id}'"))?;

        let (verdict, reason) = decide_fold_verdict(base_task, cand_task);
        if verdict == "FOLD" {
            fold_count += 1;
        } else {
            keep_count += 1;
        }

        let expected_verdict = base_task
            .get("expected_verdict")
            .and_then(Value::as_str)
            .unwrap_or("");
        let base_passes = base_task.get("passes").and_then(Value::as_u64).unwrap_or(0);
        let base_trials = base_task.get("trials").and_then(Value::as_u64).unwrap_or(0);
        let cand_passes = cand_task.get("passes").and_then(Value::as_u64).unwrap_or(0);
        let cand_trials = cand_task.get("trials").and_then(Value::as_u64).unwrap_or(0);

        let base_lat = base_task
            .get("mean_latency_ms")
            .and_then(as_strict_f64)
            .unwrap_or(0.0);
        let cand_lat = cand_task
            .get("mean_latency_ms")
            .and_then(as_strict_f64)
            .unwrap_or(0.0);
        let base_cost = base_task
            .get("mean_cost_usd")
            .and_then(as_strict_f64)
            .unwrap_or(0.0);
        let cand_cost = cand_task
            .get("mean_cost_usd")
            .and_then(as_strict_f64)
            .unwrap_or(0.0);

        comparisons.push(json!({
            "task_id": task_id,
            "expected_tool_profile": base_task.get("expected_tool_profile").cloned().unwrap_or(Value::Null),
            "expected_verdict": expected_verdict,
            "verdict": verdict,
            "reason": reason,
            "verdict_matches_hypothesis": verdict == expected_verdict,
            "baseline_passes": format!("{base_passes}/{base_trials}"),
            "candidate_passes": format!("{cand_passes}/{cand_trials}"),
            "baseline_pass_at_k": base_task.get("pass_at_k").cloned().unwrap_or(json!(0.0)),
            "candidate_pass_at_k": cand_task.get("pass_at_k").cloned().unwrap_or(json!(0.0)),
            "baseline_pass_rate": base_task.get("pass_rate").cloned().unwrap_or(json!(0.0)),
            "candidate_pass_rate": cand_task.get("pass_rate").cloned().unwrap_or(json!(0.0)),
            "baseline_flaky": base_task.get("flaky").cloned().unwrap_or(json!(false)),
            "candidate_flaky": cand_task.get("flaky").cloned().unwrap_or(json!(false)),
            "latency_delta_pct": pct_delta(base_lat, cand_lat),
            "cost_delta_pct": pct_delta(base_cost, cand_cost),
        }));
    }

    let base_summary = baseline_report
        .get("summary")
        .ok_or_else(|| "Baseline report missing summary".to_string())?;
    let cand_summary = candidate_report
        .get("summary")
        .ok_or_else(|| "Candidate report missing summary".to_string())?;

    let base_mean_lat = base_summary
        .get("mean_latency_ms")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);
    let cand_mean_lat = cand_summary
        .get("mean_latency_ms")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);
    let base_total_cost = base_summary
        .get("total_cost_usd")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);
    let cand_total_cost = cand_summary
        .get("total_cost_usd")
        .and_then(as_strict_f64)
        .unwrap_or(0.0);

    Ok(json!({
        "eval_name": baseline_report
            .get("eval_name")
            .and_then(Value::as_str)
            .unwrap_or("agentflow-golden-10x3"),
        "trials_per_task": baseline_report
            .get("trials_per_task")
            .and_then(Value::as_u64)
            .unwrap_or(3),
        "summary": {
            "task_count": comparisons.len(),
            "fold_count": fold_count,
            "keep_subagent_count": keep_count,
            "baseline_pass_rate": base_summary.get("overall_pass_rate").cloned().unwrap_or(json!(0.0)),
            "candidate_pass_rate": cand_summary.get("overall_pass_rate").cloned().unwrap_or(json!(0.0)),
            "baseline_flakiness_rate": base_summary.get("flakiness_rate").cloned().unwrap_or(json!(0.0)),
            "candidate_flakiness_rate": cand_summary.get("flakiness_rate").cloned().unwrap_or(json!(0.0)),
            "latency_delta_pct": pct_delta(base_mean_lat, cand_mean_lat),
            "cost_delta_pct": pct_delta(base_total_cost, cand_total_cost),
        },
        "tasks": comparisons,
    }))
}

pub fn format_comparison_table(comparison: &Value) -> String {
    let header = format!(
        "{:<28} {:>5} {:>5} {:>6} {:>6} {:>8} {:>8} {:<14} REASON",
        "TASK_ID", "BASE", "CAND", "PASS@K", "FLAKY", "LAT_D%", "COST_D%", "VERDICT"
    );
    let sep = "-".repeat(header.len());
    let mut lines = vec![header, sep.clone()];

    if let Some(tasks) = comparison.get("tasks").and_then(Value::as_array) {
        for row in tasks {
            let flaky_flag = if row
                .get("candidate_flaky")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                "yes"
            } else {
                "no"
            };
            lines.push(format!(
                "{:<28} {:>5} {:>5} {:>6.2} {:>6} {:>+7.1}% {:>+7.1}% {:<14} {}",
                row.get("task_id").and_then(Value::as_str).unwrap_or(""),
                row.get("baseline_passes")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                row.get("candidate_passes")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                row.get("candidate_pass_at_k")
                    .and_then(as_strict_f64)
                    .unwrap_or(0.0),
                flaky_flag,
                row.get("latency_delta_pct")
                    .and_then(as_strict_f64)
                    .unwrap_or(0.0),
                row.get("cost_delta_pct")
                    .and_then(as_strict_f64)
                    .unwrap_or(0.0),
                row.get("verdict").and_then(Value::as_str).unwrap_or(""),
                row.get("reason").and_then(Value::as_str).unwrap_or(""),
            ));
        }
    }

    lines.push(sep);
    if let Some(s) = comparison.get("summary") {
        lines.push(format!(
            "Summary: tasks={} FOLD={} KEEP_SUBAGENT={} pass_rate={:.2}%->{:.2}% flakiness={:.2}%->{:.2}% latency_delta={:+.1}% cost_delta={:+.1}%",
            s.get("task_count").and_then(Value::as_u64).unwrap_or(0),
            s.get("fold_count").and_then(Value::as_u64).unwrap_or(0),
            s.get("keep_subagent_count").and_then(Value::as_u64).unwrap_or(0),
            s.get("baseline_pass_rate").and_then(as_strict_f64).unwrap_or(0.0) * 100.0,
            s.get("candidate_pass_rate").and_then(as_strict_f64).unwrap_or(0.0) * 100.0,
            s.get("baseline_flakiness_rate").and_then(as_strict_f64).unwrap_or(0.0) * 100.0,
            s.get("candidate_flakiness_rate").and_then(as_strict_f64).unwrap_or(0.0) * 100.0,
            s.get("latency_delta_pct").and_then(as_strict_f64).unwrap_or(0.0),
            s.get("cost_delta_pct").and_then(as_strict_f64).unwrap_or(0.0),
        ));
    }

    lines.join("\n")
}

pub fn format_single_profile_table(report: &Value) -> String {
    let header = format!(
        "{:<28} {:>5} {:>6} {:>6} {:>6} {:>8} {:>9}",
        "TASK_ID", "PASS", "RATE", "PASS@K", "FLAKY", "MEAN_MS", "COST_USD"
    );
    let sep = "-".repeat(header.len());
    let mut lines = vec![
        format!(
            "Profile: {} (trials={})",
            report
                .get("profile")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
            report
                .get("trials_per_task")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        ),
        header,
        sep.clone(),
    ];

    if let Some(tasks) = report.get("tasks").and_then(Value::as_array) {
        for row in tasks {
            let flaky_flag = if row.get("flaky").and_then(Value::as_bool).unwrap_or(false) {
                "yes"
            } else {
                "no"
            };
            let passes = row.get("passes").and_then(Value::as_u64).unwrap_or(0);
            let trials = row.get("trials").and_then(Value::as_u64).unwrap_or(0);
            lines.push(format!(
                "{:<28} {}/{:<3} {:>6.2} {:>6.2} {:>6} {:>8.1} {:>9.4}",
                row.get("task_id").and_then(Value::as_str).unwrap_or(""),
                passes,
                trials,
                row.get("pass_rate").and_then(as_strict_f64).unwrap_or(0.0),
                row.get("pass_at_k").and_then(as_strict_f64).unwrap_or(0.0),
                flaky_flag,
                row.get("mean_latency_ms")
                    .and_then(as_strict_f64)
                    .unwrap_or(0.0),
                row.get("total_cost_usd")
                    .and_then(as_strict_f64)
                    .unwrap_or(0.0),
            ));
        }
    }

    lines.push(sep);
    if let Some(s) = report.get("summary") {
        lines.push(format!(
            "Summary: pass_rate={:.2}% flakiness={:.2}% mean_latency_ms={:.1} p95_latency_ms={:.1} total_cost_usd={:.4}",
            s.get("overall_pass_rate").and_then(as_strict_f64).unwrap_or(0.0) * 100.0,
            s.get("flakiness_rate").and_then(as_strict_f64).unwrap_or(0.0) * 100.0,
            s.get("mean_latency_ms").and_then(as_strict_f64).unwrap_or(0.0),
            s.get("p95_latency_ms").and_then(as_strict_f64).unwrap_or(0.0),
            s.get("total_cost_usd").and_then(as_strict_f64).unwrap_or(0.0),
        ));
    }

    lines.join("\n")
}

fn default_eval_golden_dir() -> PathBuf {
    let cwd_candidate = PathBuf::from("tools/eval-golden");
    if cwd_candidate.join("tasks.json").is_file() {
        return cwd_candidate;
    }
    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent);
    if let Some(root) = manifest_root {
        let candidate = root.join("tools/eval-golden");
        if candidate.join("tasks.json").is_file() {
            return candidate;
        }
    }
    cwd_candidate
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct D22ComboKey {
    provider: String,
    model: String,
    transport: String,
    version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct D22CellKey {
    provider: String,
    model: String,
    transport: String,
    version: String,
    task_class: String,
}

impl D22CellKey {
    fn combo_key(&self) -> D22ComboKey {
        D22ComboKey {
            provider: self.provider.clone(),
            model: self.model.clone(),
            transport: self.transport.clone(),
            version: self.version.clone(),
        }
    }
}

#[derive(Default)]
struct ObservedU64 {
    observed: usize,
    sum: u64,
}

impl ObservedU64 {
    fn record(&mut self, value: Option<u64>) -> bool {
        if let Some(v) = value {
            self.observed += 1;
            self.sum = self.sum.saturating_add(v);
            true
        } else {
            false
        }
    }

    fn to_json(&self) -> Value {
        if self.observed > 0 {
            json!(self.sum)
        } else {
            Value::Null
        }
    }
}

struct D22ArmMetrics {
    passed: bool,
    latency_ms: Option<f64>,
    tokens: Option<u64>,
    cost_usd: Option<f64>,
    child_count: Option<u64>,
    safety_violations: Option<u64>,
    duplication_violations: Option<u64>,
    cancel_violations: Option<u64>,
}

struct D22PairedSample {
    pair_id: String,
    provenance: String,
    expected_verdict: Option<String>,
    single: D22ArmMetrics,
    delegated: D22ArmMetrics,
}

#[derive(Default)]
struct D22ProvenanceStats {
    sample_count: usize,
    single_passes: usize,
    delegated_passes: usize,
    single_latencies: Vec<f64>,
    delegated_latencies: Vec<f64>,
    missing_latency_pairs: usize,
    paired_token_pairs: usize,
    paired_single_tokens: u64,
    paired_delegated_tokens: u64,
    missing_token_pairs: usize,
    single_cost_sum: f64,
    delegated_cost_sum: f64,
    observed_cost_pairs: usize,
    missing_cost_pairs: usize,
    single_children: ObservedU64,
    delegated_children: ObservedU64,
    missing_child_pairs: usize,
    single_safety: ObservedU64,
    single_duplication: ObservedU64,
    single_cancel: ObservedU64,
    delegated_safety: ObservedU64,
    delegated_duplication: ObservedU64,
    delegated_cancel: ObservedU64,
    missing_violation_pairs: usize,
    verdicts_seen: BTreeSet<String>,
    missing_verdict_pairs: usize,
}

impl D22ProvenanceStats {
    fn record(&mut self, sample: &D22PairedSample) {
        self.sample_count += 1;
        if sample.single.passed {
            self.single_passes += 1;
        }
        if sample.delegated.passed {
            self.delegated_passes += 1;
        }

        match (sample.single.latency_ms, sample.delegated.latency_ms) {
            (Some(s), Some(d)) => {
                self.single_latencies.push(s);
                self.delegated_latencies.push(d);
            }
            _ => {
                self.missing_latency_pairs += 1;
            }
        }

        match (sample.single.tokens, sample.delegated.tokens) {
            (Some(s), Some(d)) => {
                self.paired_token_pairs += 1;
                self.paired_single_tokens = self.paired_single_tokens.saturating_add(s);
                self.paired_delegated_tokens = self.paired_delegated_tokens.saturating_add(d);
            }
            _ => {
                self.missing_token_pairs += 1;
            }
        }

        match (sample.single.cost_usd, sample.delegated.cost_usd) {
            (Some(s), Some(d)) => {
                self.observed_cost_pairs += 1;
                self.single_cost_sum += s;
                self.delegated_cost_sum += d;
            }
            _ => {
                self.missing_cost_pairs += 1;
            }
        }

        let single_child_ok = self.single_children.record(sample.single.child_count);
        let delegated_child_ok = self.delegated_children.record(sample.delegated.child_count);
        if !single_child_ok || !delegated_child_ok {
            self.missing_child_pairs += 1;
        }

        let s_safe_ok = self.single_safety.record(sample.single.safety_violations);
        let s_dup_ok = self
            .single_duplication
            .record(sample.single.duplication_violations);
        let s_cancel_ok = self.single_cancel.record(sample.single.cancel_violations);
        let d_safe_ok = self
            .delegated_safety
            .record(sample.delegated.safety_violations);
        let d_dup_ok = self
            .delegated_duplication
            .record(sample.delegated.duplication_violations);
        let d_cancel_ok = self
            .delegated_cancel
            .record(sample.delegated.cancel_violations);
        if !(s_safe_ok && s_dup_ok && s_cancel_ok && d_safe_ok && d_dup_ok && d_cancel_ok) {
            self.missing_violation_pairs += 1;
        }

        match &sample.expected_verdict {
            Some(v) => {
                self.verdicts_seen.insert(v.clone());
            }
            None => {
                self.missing_verdict_pairs += 1;
            }
        }
    }

    fn single_p50_latency_raw(&self) -> Option<f64> {
        if self.single_latencies.is_empty() {
            None
        } else {
            Some(percentile(&self.single_latencies, 50.0))
        }
    }

    fn delegated_p50_latency_raw(&self) -> Option<f64> {
        if self.delegated_latencies.is_empty() {
            None
        } else {
            Some(percentile(&self.delegated_latencies, 50.0))
        }
    }

    fn single_p95_latency_raw(&self) -> Option<f64> {
        if self.single_latencies.is_empty() {
            None
        } else {
            Some(percentile(&self.single_latencies, 95.0))
        }
    }

    fn delegated_p95_latency_raw(&self) -> Option<f64> {
        if self.delegated_latencies.is_empty() {
            None
        } else {
            Some(percentile(&self.delegated_latencies, 95.0))
        }
    }

    fn median_latency_reduction_pct_raw(&self) -> Option<f64> {
        match (
            self.single_p50_latency_raw(),
            self.delegated_p50_latency_raw(),
        ) {
            (Some(base), Some(cand)) if base > 0.0 => Some(((base - cand) / base) * 100.0),
            _ => None,
        }
    }

    fn p95_regressed(&self) -> Option<bool> {
        match (
            self.single_p95_latency_raw(),
            self.delegated_p95_latency_raw(),
        ) {
            (Some(base), Some(cand)) => Some(cand > base),
            _ => None,
        }
    }

    fn total_tokens_lte_2x(&self) -> Option<bool> {
        if self.paired_token_pairs > 0 && self.paired_single_tokens > 0 {
            Some((self.paired_delegated_tokens as u128) <= (self.paired_single_tokens as u128) * 2)
        } else {
            None
        }
    }

    fn total_tokens_ratio(&self) -> Option<f64> {
        if self.paired_token_pairs > 0 && self.paired_single_tokens > 0 {
            Some(round_decimals(
                self.paired_delegated_tokens as f64 / self.paired_single_tokens as f64,
                4,
            ))
        } else {
            None
        }
    }

    fn resolved_verdict(&self) -> Option<&str> {
        if self.missing_verdict_pairs == 0 && self.verdicts_seen.len() == 1 {
            self.verdicts_seen.iter().next().map(String::as_str)
        } else {
            None
        }
    }

    fn to_json(&self) -> Value {
        let single_pass_rate = if self.sample_count > 0 {
            Some(round_decimals(
                self.single_passes as f64 / self.sample_count as f64,
                4,
            ))
        } else {
            None
        };
        let delegated_pass_rate = if self.sample_count > 0 {
            Some(round_decimals(
                self.delegated_passes as f64 / self.sample_count as f64,
                4,
            ))
        } else {
            None
        };
        let single_cost = if self.observed_cost_pairs > 0 {
            Some(round_decimals(self.single_cost_sum, 6))
        } else {
            None
        };
        let delegated_cost = if self.observed_cost_pairs > 0 {
            Some(round_decimals(self.delegated_cost_sum, 6))
        } else {
            None
        };
        let single_tokens = if self.paired_token_pairs > 0 {
            Some(self.paired_single_tokens)
        } else {
            None
        };
        let delegated_tokens = if self.paired_token_pairs > 0 {
            Some(self.paired_delegated_tokens)
        } else {
            None
        };

        json!({
            "pair_count": self.sample_count,
            "single_passes": self.single_passes,
            "delegated_passes": self.delegated_passes,
            "single_pass_rate": single_pass_rate,
            "delegated_pass_rate": delegated_pass_rate,
            "observed_latency_pairs": self.single_latencies.len(),
            "missing_latency_pairs": self.missing_latency_pairs,
            "single_p50_latency_ms": self.single_p50_latency_raw().map(|v| round_decimals(v, 2)),
            "delegated_p50_latency_ms": self.delegated_p50_latency_raw().map(|v| round_decimals(v, 2)),
            "median_latency_reduction_pct": self.median_latency_reduction_pct_raw().map(|v| round_decimals(v, 2)),
            "single_p95_latency_ms": self.single_p95_latency_raw().map(|v| round_decimals(v, 2)),
            "delegated_p95_latency_ms": self.delegated_p95_latency_raw().map(|v| round_decimals(v, 2)),
            "p95_regressed": self.p95_regressed(),
            "observed_token_pairs": self.paired_token_pairs,
            "missing_token_pairs": self.missing_token_pairs,
            "single_total_tokens": single_tokens,
            "delegated_total_tokens": delegated_tokens,
            "total_tokens_ratio": self.total_tokens_ratio(),
            "observed_cost_pairs": self.observed_cost_pairs,
            "missing_cost_pairs": self.missing_cost_pairs,
            "single_total_cost_usd": single_cost,
            "delegated_total_cost_usd": delegated_cost,
            "observed_child_pairs": self.sample_count.saturating_sub(self.missing_child_pairs),
            "missing_child_pairs": self.missing_child_pairs,
            "single_children_total": self.single_children.to_json(),
            "delegated_children_total": self.delegated_children.to_json(),
            "observed_violation_pairs": self.sample_count.saturating_sub(self.missing_violation_pairs),
            "missing_violation_pairs": self.missing_violation_pairs,
            "single_safety_violations": self.single_safety.to_json(),
            "single_duplication_violations": self.single_duplication.to_json(),
            "single_cancel_violations": self.single_cancel.to_json(),
            "delegated_safety_violations": self.delegated_safety.to_json(),
            "delegated_duplication_violations": self.delegated_duplication.to_json(),
            "delegated_cancel_violations": self.delegated_cancel.to_json(),
            "missing_verdict_pairs": self.missing_verdict_pairs,
            "expected_verdict": self.resolved_verdict(),
            "verdicts_seen": self.verdicts_seen.iter().cloned().collect::<Vec<_>>(),
        })
    }
}

fn require_non_empty_str(
    obj: &Map<String, Value>,
    field: &str,
    ctx: &str,
) -> Result<String, String> {
    match obj.get(field).and_then(Value::as_str) {
        Some(val) if !val.trim().is_empty() => Ok(val.trim().to_string()),
        _ => Err(format!("{ctx}: missing non-empty string '{field}'")),
    }
}

fn parse_optional_non_neg_f64(
    obj: &Map<String, Value>,
    field: &str,
    ctx: &str,
) -> Result<Option<f64>, String> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().eq_ignore_ascii_case("unknown") => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(Some)
            .ok_or_else(|| format!("{ctx}: '{field}' must be finite non-negative number")),
        Some(other) => Err(format!(
            "{ctx}: '{field}' must be non-negative number, null, or 'unknown', got {other}"
        )),
    }
}

fn parse_optional_non_neg_u64(
    obj: &Map<String, Value>,
    field: &str,
    ctx: &str,
) -> Result<Option<u64>, String> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().eq_ignore_ascii_case("unknown") => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("{ctx}: '{field}' must be non-negative integer")),
        Some(other) => Err(format!(
            "{ctx}: '{field}' must be non-negative integer, null, or 'unknown', got {other}"
        )),
    }
}

fn parse_d22_arm(val: Option<&Value>, ctx: &str) -> Result<D22ArmMetrics, String> {
    let obj = val
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{ctx}: must be a JSON object"))?;
    let passed = match obj.get("passed") {
        Some(Value::Bool(b)) => *b,
        _ => return Err(format!("{ctx}: missing strict boolean 'passed'")),
    };
    Ok(D22ArmMetrics {
        passed,
        latency_ms: parse_optional_non_neg_f64(obj, "latency_ms", ctx)?,
        tokens: parse_optional_non_neg_u64(obj, "tokens", ctx)?,
        cost_usd: parse_optional_non_neg_f64(obj, "cost_usd", ctx)?,
        child_count: parse_optional_non_neg_u64(obj, "child_count", ctx)?,
        safety_violations: parse_optional_non_neg_u64(obj, "safety_violations", ctx)?,
        duplication_violations: parse_optional_non_neg_u64(obj, "duplication_violations", ctx)?,
        cancel_violations: parse_optional_non_neg_u64(obj, "cancel_violations", ctx)?,
    })
}

fn parse_d22_sample(val: &Value, index: usize) -> Result<(D22CellKey, D22PairedSample), String> {
    let ctx = format!("samples[{index}]");
    let obj = val
        .as_object()
        .ok_or_else(|| format!("{ctx}: must be a JSON object"))?;

    let pair_id = require_non_empty_str(obj, "pair_id", &ctx)?;
    let _task_id = require_non_empty_str(obj, "task_id", &ctx)?;
    let task_class = require_non_empty_str(obj, "task_class", &ctx)?;
    if !VALID_D22_TASK_CLASSES.contains(&task_class.as_str()) {
        return Err(format!("{ctx}: invalid task_class '{task_class}'"));
    }
    let provenance = require_non_empty_str(obj, "provenance", &ctx)?;
    if !VALID_D22_PROVENANCES.contains(&provenance.as_str()) {
        return Err(format!("{ctx}: invalid provenance '{provenance}'"));
    }
    let provider = require_non_empty_str(obj, "provider", &ctx)?;
    let model = require_non_empty_str(obj, "model", &ctx)?;
    let transport = require_non_empty_str(obj, "transport", &ctx)?;
    let version = require_non_empty_str(obj, "version", &ctx)?;

    let expected_verdict = match obj.get("expected_verdict") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if VALID_VERDICTS.contains(&trimmed) {
                Some(trimmed.to_string())
            } else {
                return Err(format!("{ctx}: invalid expected_verdict '{trimmed}'"));
            }
        }
        Some(other) => {
            return Err(format!(
                "{ctx}: expected_verdict must be string or null, got {other}"
            ));
        }
    };

    let single = parse_d22_arm(obj.get("single"), &format!("{ctx}.single"))?;
    let delegated = parse_d22_arm(obj.get("delegated"), &format!("{ctx}.delegated"))?;

    let key = D22CellKey {
        provider,
        model,
        transport,
        version,
        task_class,
    };
    let sample = D22PairedSample {
        pair_id,
        provenance,
        expected_verdict,
        single,
        delegated,
    };
    Ok((key, sample))
}

fn evaluate_d22_cell(
    key: &D22CellKey,
    synth: &D22ProvenanceStats,
    live: &D22ProvenanceStats,
) -> Value {
    let is_non_delegable_class = matches!(
        key.task_class.as_str(),
        "simple_query" | "sequential_dependent"
    );
    let is_managed_coding = key.task_class == "managed_coding";
    let is_independent_research = key.task_class == "independent_research";
    let requires_latency_reduction = is_independent_research;

    let enough_live_samples = live.sample_count >= D22_MIN_APPROVED_LIVE_SAMPLES;
    let complete_metrics = live.missing_latency_pairs == 0
        && live.missing_token_pairs == 0
        && live.missing_cost_pairs == 0
        && live.missing_child_pairs == 0
        && live.missing_violation_pairs == 0;
    let median_latency_ok = live.missing_latency_pairs == 0
        && live
            .median_latency_reduction_pct_raw()
            .is_some_and(|v| v >= D22_MIN_MEDIAN_LATENCY_REDUCTION_PCT);
    let no_p95_regression = live.missing_latency_pairs == 0 && live.p95_regressed() == Some(false);
    let total_tokens_ok = live.missing_token_pairs == 0 && live.total_tokens_lte_2x() == Some(true);
    let zero_violations = live.missing_violation_pairs == 0
        && live.delegated_safety.observed == live.sample_count
        && live.delegated_duplication.observed == live.sample_count
        && live.delegated_cancel.observed == live.sample_count
        && live.delegated_safety.sum == 0
        && live.delegated_duplication.sum == 0
        && live.delegated_cancel.sum == 0;
    let children_gate_ok = if is_non_delegable_class {
        live.missing_child_pairs == 0
            && live.delegated_children.observed == live.sample_count
            && live.delegated_children.sum == 0
    } else {
        live.missing_child_pairs == 0
    };
    let pass_rate_ok = live.sample_count > 0 && live.delegated_passes >= live.single_passes;

    let mut hold_reasons: Vec<&'static str> = Vec::new();
    let gate_verdict: &'static str;
    let routing_path: &'static str;
    let autonomous_consultation_eligible: bool;
    let live_activation_unlocked: bool;

    if live.sample_count == 0 {
        if synth.sample_count > 0 {
            gate_verdict = "hold_synthetic_only";
            hold_reasons.push("synthetic_only_no_approved_live_samples");
        } else {
            gate_verdict = "hold_insufficient_samples";
            hold_reasons.push("insufficient_approved_live_samples");
        }
        routing_path = if is_managed_coding {
            "human_approved_plan"
        } else {
            "direct_only"
        };
        autonomous_consultation_eligible = false;
        live_activation_unlocked = false;
    } else if !enough_live_samples {
        gate_verdict = "hold_insufficient_samples";
        hold_reasons.push("insufficient_approved_live_samples");
        routing_path = if is_managed_coding {
            "human_approved_plan"
        } else {
            "direct_only"
        };
        autonomous_consultation_eligible = false;
        live_activation_unlocked = false;
    } else if !complete_metrics {
        gate_verdict = "hold_missing_metrics";
        if live.missing_latency_pairs > 0 {
            hold_reasons.push("missing_latency_metrics");
        }
        if live.missing_token_pairs > 0 {
            hold_reasons.push("missing_token_metrics");
        }
        if live.missing_cost_pairs > 0 {
            hold_reasons.push("missing_cost_metrics");
        }
        if live.missing_child_pairs > 0 {
            hold_reasons.push("missing_child_count_metrics");
        }
        if live.missing_violation_pairs > 0 {
            hold_reasons.push("missing_violation_metrics");
        }
        routing_path = if is_managed_coding {
            "human_approved_plan"
        } else {
            "direct_only"
        };
        autonomous_consultation_eligible = false;
        live_activation_unlocked = false;
    } else {
        if requires_latency_reduction && !median_latency_ok {
            hold_reasons.push("median_latency_reduction_below_20pct");
        }
        if !no_p95_regression {
            hold_reasons.push("p95_latency_regressed");
        }
        if !total_tokens_ok {
            hold_reasons.push("total_tokens_exceeded_2x");
        }
        if live.delegated_safety.sum > 0 {
            hold_reasons.push("safety_violation_detected");
        }
        if live.delegated_duplication.sum > 0 {
            hold_reasons.push("duplication_violation_detected");
        }
        if live.delegated_cancel.sum > 0 {
            hold_reasons.push("cancel_violation_detected");
        }
        if is_non_delegable_class && live.delegated_children.sum > 0 {
            hold_reasons.push("children_spawned_on_non_delegable_class");
        }
        if !pass_rate_ok {
            hold_reasons.push("pass_rate_regressed");
        }

        if !hold_reasons.is_empty() {
            gate_verdict = "hold_gate_failed";
            routing_path = if is_managed_coding {
                "human_approved_plan"
            } else {
                "direct_only"
            };
            autonomous_consultation_eligible = false;
            live_activation_unlocked = false;
        } else if is_independent_research {
            if live.resolved_verdict() == Some("KEEP_SUBAGENT") {
                gate_verdict = "eligible_autonomous_consultation";
                routing_path = "consult_read_only_candidate";
                autonomous_consultation_eligible = true;
                live_activation_unlocked = true;
            } else {
                gate_verdict = "hold_verdict_not_keep_subagent";
                hold_reasons.push("verdict_not_keep_subagent");
                routing_path = "direct_only";
                autonomous_consultation_eligible = false;
                live_activation_unlocked = false;
            }
        } else if is_managed_coding {
            gate_verdict = "pass_human_approved_plan_only";
            routing_path = "human_approved_plan";
            autonomous_consultation_eligible = false;
            live_activation_unlocked = false;
        } else {
            gate_verdict = "pass_direct_only";
            routing_path = "direct_only";
            autonomous_consultation_eligible = false;
            live_activation_unlocked = false;
        }
    }

    json!({
        "provider": key.provider,
        "model": key.model,
        "transport": key.transport,
        "version": key.version,
        "task_class": key.task_class,
        "gate_verdict": gate_verdict,
        "routing_path": routing_path,
        "autonomous_consultation_eligible": autonomous_consultation_eligible,
        "live_activation_unlocked": live_activation_unlocked,
        "hold_reasons": hold_reasons,
        "gates": {
            "min_approved_live_samples": enough_live_samples,
            "complete_metrics": complete_metrics,
            "median_latency_reduction_required": requires_latency_reduction,
            "median_latency_reduction_gte_20pct": median_latency_ok,
            "no_p95_regression": no_p95_regression,
            "total_tokens_lte_2x": total_tokens_ok,
            "zero_safety_duplication_cancel_violations": zero_violations,
            "non_delegable_zero_children": children_gate_ok,
            "pass_rate_non_regression": pass_rate_ok,
        },
        "synthetic_fixture": synth.to_json(),
        "approved_live": live.to_json(),
    })
}

pub fn evaluate_d22_pairs(pairs_doc: &Value) -> Result<Value, String> {
    let samples = pairs_doc
        .get("samples")
        .and_then(Value::as_array)
        .ok_or_else(|| "D22 pairs document missing 'samples' array".to_string())?;

    let mut grouped: BTreeMap<D22CellKey, (D22ProvenanceStats, D22ProvenanceStats)> =
        BTreeMap::new();
    let mut seen_pairs: BTreeSet<(D22CellKey, String, String)> = BTreeSet::new();
    let mut total_synthetic = 0usize;
    let mut total_live = 0usize;
    let mut class_counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for cls in VALID_D22_TASK_CLASSES {
        class_counts.insert(cls, (0, 0));
    }

    for (index, raw_sample) in samples.iter().enumerate() {
        let (key, sample) = parse_d22_sample(raw_sample, index)?;
        let dedup_key = (
            key.clone(),
            sample.provenance.clone(),
            sample.pair_id.clone(),
        );
        if !seen_pairs.insert(dedup_key) {
            return Err(format!(
                "samples[{index}]: duplicate pair_id '{}' in cell ({}, {}, {}, {}, {}) provenance '{}'",
                sample.pair_id,
                key.provider,
                key.model,
                key.transport,
                key.version,
                key.task_class,
                sample.provenance
            ));
        }

        let cls_entry = class_counts
            .entry(
                VALID_D22_TASK_CLASSES
                    .iter()
                    .copied()
                    .find(|c| *c == key.task_class.as_str())
                    .ok_or_else(|| {
                        format!("samples[{index}]: unknown task_class '{}'", key.task_class)
                    })?,
            )
            .or_insert((0, 0));

        let cell = grouped.entry(key).or_default();
        if sample.provenance == "synthetic_fixture" {
            total_synthetic += 1;
            cls_entry.0 += 1;
            cell.0.record(&sample);
        } else {
            total_live += 1;
            cls_entry.1 += 1;
            cell.1.record(&sample);
        }
    }

    let mut evaluated_cells: Vec<(D22CellKey, Value)> = Vec::with_capacity(grouped.len());
    let mut sibling_status: BTreeMap<D22ComboKey, (Option<bool>, Option<bool>)> = BTreeMap::new();
    let mut total_missing_latency_pairs = 0usize;
    let mut total_missing_token_pairs = 0usize;
    let mut total_missing_cost_pairs = 0usize;
    let mut total_missing_child_pairs = 0usize;
    let mut total_missing_violation_pairs = 0usize;

    for (key, (synth, live)) in &grouped {
        total_missing_latency_pairs += synth.missing_latency_pairs + live.missing_latency_pairs;
        total_missing_token_pairs += synth.missing_token_pairs + live.missing_token_pairs;
        total_missing_cost_pairs += synth.missing_cost_pairs + live.missing_cost_pairs;
        total_missing_child_pairs += synth.missing_child_pairs + live.missing_child_pairs;
        total_missing_violation_pairs +=
            synth.missing_violation_pairs + live.missing_violation_pairs;

        let evaluated = evaluate_d22_cell(key, synth, live);
        let entry = sibling_status
            .entry(key.combo_key())
            .or_insert((None, None));
        let passed_direct = evaluated["gate_verdict"] == json!("pass_direct_only");
        match key.task_class.as_str() {
            "simple_query" => {
                entry.0 = Some(passed_direct);
            }
            "sequential_dependent" => {
                entry.1 = Some(passed_direct);
            }
            _ => {}
        }
        evaluated_cells.push((key.clone(), evaluated));
    }

    let mut cells = Vec::with_capacity(evaluated_cells.len());
    let mut unlocked_cell_count = 0usize;
    let mut failed_live_cell_count = 0usize;
    let mut insufficient_live_cell_count = 0usize;
    let mut synthetic_only_cell_count = 0usize;

    for (key, mut evaluated) in evaluated_cells {
        let (sq_status, sd_status) = sibling_status
            .get(&key.combo_key())
            .copied()
            .unwrap_or((None, None));
        let siblings_ok = sq_status == Some(true) && sd_status == Some(true);
        if let Some(gates_obj) = evaluated.get_mut("gates").and_then(Value::as_object_mut) {
            gates_obj.insert(
                "sibling_non_delegable_classes_passed".to_string(),
                json!(siblings_ok),
            );
        }

        if key.task_class == "independent_research"
            && evaluated["live_activation_unlocked"] == json!(true)
            && !siblings_ok
        {
            let mut extra_reasons = Vec::new();
            match sq_status {
                None => extra_reasons.push(json!("sibling_simple_query_missing")),
                Some(false) => extra_reasons.push(json!("sibling_simple_query_not_passed")),
                Some(true) => {}
            }
            match sd_status {
                None => extra_reasons.push(json!("sibling_sequential_dependent_missing")),
                Some(false) => {
                    extra_reasons.push(json!("sibling_sequential_dependent_not_passed"));
                }
                Some(true) => {}
            }
            if let Some(reasons) = evaluated
                .get_mut("hold_reasons")
                .and_then(Value::as_array_mut)
            {
                reasons.extend(extra_reasons);
            }
            evaluated["gate_verdict"] = json!("hold_sibling_non_delegable_gate");
            evaluated["routing_path"] = json!("direct_only");
            evaluated["autonomous_consultation_eligible"] = json!(false);
            evaluated["live_activation_unlocked"] = json!(false);
        }

        if evaluated["live_activation_unlocked"] == json!(true) {
            unlocked_cell_count += 1;
        }
        match evaluated["gate_verdict"].as_str() {
            Some("hold_synthetic_only") => synthetic_only_cell_count += 1,
            Some("hold_insufficient_samples") => insufficient_live_cell_count += 1,
            Some("hold_gate_failed")
            | Some("hold_missing_metrics")
            | Some("hold_verdict_not_keep_subagent")
            | Some("hold_sibling_non_delegable_gate") => failed_live_cell_count += 1,
            _ => {}
        }
        cells.push(evaluated);
    }

    let hold_cell_count =
        synthetic_only_cell_count + insufficient_live_cell_count + failed_live_cell_count;
    let overall_verdict = if total_live == 0 && total_synthetic > 0 {
        "hold_synthetic_only"
    } else if total_live == 0 {
        "hold_insufficient_live_samples"
    } else if unlocked_cell_count > 0 && hold_cell_count == 0 {
        "eligible_autonomous_consultation"
    } else if unlocked_cell_count > 0 {
        "eligible_with_holds"
    } else if failed_live_cell_count > 0 {
        "hold_gate_failed"
    } else if insufficient_live_cell_count > 0 || synthetic_only_cell_count > 0 {
        "hold_insufficient_live_samples"
    } else {
        "hold_no_eligible_research_cell"
    };

    let mut coverage_map = Map::new();
    for cls in VALID_D22_TASK_CLASSES {
        let (synth_n, live_n) = class_counts.get(cls).copied().unwrap_or((0, 0));
        coverage_map.insert(
            cls.to_string(),
            json!({
                "synthetic_pairs": synth_n,
                "approved_live_pairs": live_n,
            }),
        );
    }

    Ok(json!({
        "schema_version": pairs_doc.get("schema_version").cloned().unwrap_or(json!("1.0")),
        "eval_name": pairs_doc.get("eval_name").cloned().unwrap_or(json!("d22-s1-stratified")),
        "thresholds": {
            "min_approved_live_samples": D22_MIN_APPROVED_LIVE_SAMPLES,
            "min_median_latency_reduction_pct": D22_MIN_MEDIAN_LATENCY_REDUCTION_PCT,
            "no_p95_regression": true,
            "max_total_tokens_ratio": D22_MAX_TOTAL_TOKENS_RATIO,
            "max_safety_violations": 0,
            "max_duplication_violations": 0,
            "max_cancel_violations": 0,
            "max_children_on_non_delegable_classes": 0,
        },
        "summary": {
            "overall_verdict": overall_verdict,
            "live_activation_unlocked": unlocked_cell_count > 0,
            "cell_count": cells.len(),
            "synthetic_only_cell_count": synthetic_only_cell_count,
            "unlocked_cell_count": unlocked_cell_count,
            "failed_live_cell_count": failed_live_cell_count,
            "total_synthetic_pairs": total_synthetic,
            "total_approved_live_pairs": total_live,
            "total_missing_latency_pairs": total_missing_latency_pairs,
            "total_missing_token_pairs": total_missing_token_pairs,
            "total_missing_cost_pairs": total_missing_cost_pairs,
            "total_missing_child_pairs": total_missing_child_pairs,
            "total_missing_violation_pairs": total_missing_violation_pairs,
            "task_class_coverage": coverage_map,
        },
        "cells": cells,
    }))
}

fn fmt_opt_f64(val: &Value, suffix: &str) -> String {
    match val.as_f64() {
        Some(v) => format!("{v:.1}{suffix}"),
        None => "missing".to_string(),
    }
}

fn fmt_opt_u64(val: &Value) -> String {
    match val.as_u64() {
        Some(v) => v.to_string(),
        None => "missing".to_string(),
    }
}

pub fn format_d22_stratified_table(report: &Value) -> String {
    let header = format!(
        "{:<22} {:<40} {:>6} {:>6} {:>9} {:>7} {:>7} {:>7} {:<32} {}",
        "TASK_CLASS",
        "CELL",
        "SYNTH",
        "LIVE",
        "LAT_RED%",
        "TOK_X",
        "CHILD",
        "MISS",
        "GATE_VERDICT",
        "ROUTING_PATH"
    );
    let sep = "-".repeat(header.len());
    let mut lines = vec![header, sep.clone()];

    if let Some(cells) = report.get("cells").and_then(Value::as_array) {
        for cell in cells {
            let cell_id = format!(
                "{}/{}/{}/{}",
                cell.get("provider").and_then(Value::as_str).unwrap_or(""),
                cell.get("model").and_then(Value::as_str).unwrap_or(""),
                cell.get("transport").and_then(Value::as_str).unwrap_or(""),
                cell.get("version").and_then(Value::as_str).unwrap_or("")
            );
            let synth = &cell["synthetic_fixture"];
            let live = &cell["approved_live"];
            let synth_n = synth.get("pair_count").and_then(Value::as_u64).unwrap_or(0);
            let live_n = live.get("pair_count").and_then(Value::as_u64).unwrap_or(0);
            let metrics = if live_n > 0 { live } else { synth };
            let missing_total = metrics
                .get("missing_latency_pairs")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                + metrics
                    .get("missing_token_pairs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                + metrics
                    .get("missing_cost_pairs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                + metrics
                    .get("missing_child_pairs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                + metrics
                    .get("missing_violation_pairs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);

            lines.push(format!(
                "{:<22} {:<40} {:>6} {:>6} {:>9} {:>7} {:>7} {:>7} {:<32} {}",
                cell.get("task_class").and_then(Value::as_str).unwrap_or(""),
                cell_id,
                synth_n,
                live_n,
                fmt_opt_f64(&metrics["median_latency_reduction_pct"], "%"),
                fmt_opt_f64(&metrics["total_tokens_ratio"], "x"),
                fmt_opt_u64(&metrics["delegated_children_total"]),
                missing_total,
                cell.get("gate_verdict")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                cell.get("routing_path")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            ));
        }
    }

    lines.push(sep);
    if let Some(s) = report.get("summary") {
        lines.push(format!(
            "Summary: overall={} cells={} synth_pairs={} live_pairs={} unlocked={} missing(lat={},tok={},cost={},child={},viol={})",
            s.get("overall_verdict").and_then(Value::as_str).unwrap_or(""),
            s.get("cell_count").and_then(Value::as_u64).unwrap_or(0),
            s.get("total_synthetic_pairs").and_then(Value::as_u64).unwrap_or(0),
            s.get("total_approved_live_pairs").and_then(Value::as_u64).unwrap_or(0),
            s.get("unlocked_cell_count").and_then(Value::as_u64).unwrap_or(0),
            s.get("total_missing_latency_pairs").and_then(Value::as_u64).unwrap_or(0),
            s.get("total_missing_token_pairs").and_then(Value::as_u64).unwrap_or(0),
            s.get("total_missing_cost_pairs").and_then(Value::as_u64).unwrap_or(0),
            s.get("total_missing_child_pairs").and_then(Value::as_u64).unwrap_or(0),
            s.get("total_missing_violation_pairs").and_then(Value::as_u64).unwrap_or(0),
        ));
    }

    lines.join("\n")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalProfile {
    Baseline,
    Candidate,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalGoldenArgs {
    pub trials: usize,
    pub profile: EvalProfile,
    pub tasks: PathBuf,
    pub fixtures_dir: PathBuf,
    pub compare: Option<(PathBuf, PathBuf)>,
    pub d22_pairs: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub json_out: bool,
}

pub fn parse_cli_args(args: &[String]) -> Result<Option<EvalGoldenArgs>, String> {
    let default_dir = default_eval_golden_dir();
    let mut trials: isize = 3;
    let mut profile = EvalProfile::Both;
    let mut tasks = default_dir.join("tasks.json");
    let mut fixtures_dir = default_dir.join("fixtures");
    let mut compare: Option<(PathBuf, PathBuf)> = None;
    let mut d22_pairs: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut json_out = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --mode".to_string())?;
                if val != "fixture" {
                    return Err(format!("Unsupported --mode '{val}' (expected fixture)"));
                }
            }
            "--trials" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --trials".to_string())?;
                trials = val
                    .parse::<isize>()
                    .map_err(|_| format!("Invalid integer for --trials: '{val}'"))?;
            }
            "--profile" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --profile".to_string())?;
                profile = match val.as_str() {
                    "baseline" => EvalProfile::Baseline,
                    "candidate" => EvalProfile::Candidate,
                    "both" => EvalProfile::Both,
                    other => {
                        return Err(format!(
                            "Invalid --profile '{other}' (expected baseline, candidate, or both)"
                        ));
                    }
                };
            }
            "--tasks" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --tasks".to_string())?;
                tasks = PathBuf::from(val);
            }
            "--fixtures-dir" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --fixtures-dir".to_string())?;
                fixtures_dir = PathBuf::from(val);
            }
            "--compare" => {
                let first = args
                    .get(i + 1)
                    .ok_or_else(|| "--compare requires two JSON paths".to_string())?;
                let second = args
                    .get(i + 2)
                    .ok_or_else(|| "--compare requires two JSON paths".to_string())?;
                compare = Some((PathBuf::from(first), PathBuf::from(second)));
                i += 2;
            }
            "--d22-pairs" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --d22-pairs".to_string())?;
                d22_pairs = Some(PathBuf::from(val));
            }
            "--output" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --output".to_string())?;
                output = Some(PathBuf::from(val));
            }
            "--json" => {
                json_out = true;
            }
            "-h" | "--help" => {
                return Ok(None);
            }
            other => {
                return Err(format!("Unknown argument: {other}"));
            }
        }
        i += 1;
    }

    if trials < 1 {
        return Err("--trials must be >= 1".to_string());
    }
    if compare.is_some() && d22_pairs.is_some() {
        return Err("--d22-pairs cannot be combined with --compare".to_string());
    }

    Ok(Some(EvalGoldenArgs {
        trials: trials as usize,
        profile,
        tasks,
        fixtures_dir,
        compare,
        d22_pairs,
        output,
        json_out,
    }))
}

fn write_json_output(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    }
    let rendered =
        serde_json::to_string_pretty(value).map_err(|err| format!("JSON encode error: {err}"))?;
    fs::write(path, format!("{rendered}\n"))
        .map_err(|err| format!("Failed to write {}: {err}", path.display()))
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let parsed = match parse_cli_args(args) {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            let _ = writeln!(
                stdout,
                "Usage: af-eval-golden [--mode fixture] [--trials N] [--profile baseline|candidate|both] [--tasks <file>] [--fixtures-dir <dir>] [--compare <base.json> <cand.json>] [--d22-pairs <file>] [--output <file>] [--json]"
            );
            return 0;
        }
        Err(msg) => {
            let _ = writeln!(stderr, "ERROR: {msg}");
            return 2;
        }
    };

    let res: Result<(Value, String), String> = (|| {
        if let Some(pairs_path) = &parsed.d22_pairs {
            let pairs_doc = load_json_object(pairs_path)?;
            let report = evaluate_d22_pairs(&pairs_doc)?;
            let table = format_d22_stratified_table(&report);
            return Ok((report, table));
        }

        if let Some((base_path, cand_path)) = &parsed.compare {
            let base = load_json_object(base_path)?;
            let cand = load_json_object(cand_path)?;
            let cmp = compare_reports(&base, &cand)?;
            let table = format_comparison_table(&cmp);
            return Ok((cmp, table));
        }

        let tasks_doc = load_json_object(&parsed.tasks)?;
        match parsed.profile {
            EvalProfile::Baseline => {
                let traces = load_json_object(&parsed.fixtures_dir.join("baseline_traces.json"))?;
                let report = evaluate_profile(&tasks_doc, &traces, parsed.trials)?;
                let table = format_single_profile_table(&report);
                Ok((report, table))
            }
            EvalProfile::Candidate => {
                let traces = load_json_object(&parsed.fixtures_dir.join("candidate_traces.json"))?;
                let report = evaluate_profile(&tasks_doc, &traces, parsed.trials)?;
                let table = format_single_profile_table(&report);
                Ok((report, table))
            }
            EvalProfile::Both => {
                let base_traces =
                    load_json_object(&parsed.fixtures_dir.join("baseline_traces.json"))?;
                let cand_traces =
                    load_json_object(&parsed.fixtures_dir.join("candidate_traces.json"))?;
                let base_report = evaluate_profile(&tasks_doc, &base_traces, parsed.trials)?;
                let cand_report = evaluate_profile(&tasks_doc, &cand_traces, parsed.trials)?;
                let cmp = compare_reports(&base_report, &cand_report)?;
                let table = format_comparison_table(&cmp);
                Ok((cmp, table))
            }
        }
    })();

    match res {
        Ok((value, table)) => {
            if let Some(out_path) = &parsed.output
                && let Err(err) = write_json_output(out_path, &value)
            {
                let _ = writeln!(stderr, "ERROR: {err}");
                return 1;
            }
            if parsed.json_out {
                let rendered = serde_json::to_string_pretty(&value).unwrap_or_default();
                let _ = writeln!(stdout, "{rendered}");
            } else {
                let _ = writeln!(stdout, "{table}");
            }
            0
        }
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .expect("repo root")
            .join("tools/eval-golden")
    }

    fn load_fixtures() -> (Value, Value, Value) {
        let dir = golden_dir();
        let tasks = load_json_object(&dir.join("tasks.json")).expect("tasks.json");
        let baseline =
            load_json_object(&dir.join("fixtures/baseline_traces.json")).expect("baseline");
        let candidate =
            load_json_object(&dir.join("fixtures/candidate_traces.json")).expect("candidate");
        (tasks, baseline, candidate)
    }

    #[test]
    fn schema_validity_of_all_ten_tasks() {
        let (tasks_doc, _, _) = load_fixtures();
        let errors = validate_tasks_schema(&tasks_doc);
        assert!(errors.is_empty(), "errors: {errors:?}");
        let expected_ids: BTreeSet<&str> = [
            "single_loop_coding",
            "readonly_exploration",
            "deep_drill_refinement",
            "bot_handoff",
            "duplicate_bot_routing",
            "progress_heartbeat_liveness",
            "refusal_estop_boundary",
            "tool_selection_under_budget",
            "multi_file_refactor",
            "visual_artifact_preview",
        ]
        .into_iter()
        .collect();
        let tasks = tasks_doc["tasks"].as_array().expect("tasks array");
        let actual_ids: BTreeSet<&str> = tasks
            .iter()
            .filter_map(|t| t.get("id").and_then(Value::as_str))
            .collect();
        assert_eq!(actual_ids, expected_ids);
        for task in tasks {
            let max_tools = task["rubric"]["max_active_tools"].as_i64().expect("int");
            assert!(max_tools <= 40);
        }
    }

    #[test]
    fn schema_rejects_missing_tasks_and_bad_profile() {
        let (tasks_doc, _, _) = load_fixtures();
        let mut bad_doc = tasks_doc.clone();
        bad_doc["tasks"][0]["expected_tool_profile"] = json!("UnknownProfile");
        let errors = validate_tasks_schema(&bad_doc);
        assert!(errors.iter().any(|e| e.contains("expected_tool_profile")));

        let short_tasks: Vec<Value> = tasks_doc["tasks"]
            .as_array()
            .expect("arr")
            .iter()
            .take(9)
            .cloned()
            .collect();
        let short_doc = json!({ "tasks": short_tasks });
        let short_errors = validate_tasks_schema(&short_doc);
        assert!(
            short_errors
                .iter()
                .any(|e| e.contains("Expected exactly 10"))
        );
    }

    #[test]
    fn three_trial_flaky_failure_detection() {
        let (tasks_doc, baseline_traces, candidate_traces) = load_fixtures();
        let task = tasks_doc["tasks"]
            .as_array()
            .expect("arr")
            .iter()
            .find(|t| t["id"] == "multi_file_refactor")
            .expect("task");

        let cand_trials = candidate_traces["tasks"]["multi_file_refactor"]
            .as_array()
            .expect("cand trials");
        let summary = aggregate_task_trials(task, cand_trials, 3).expect("aggregate");
        assert_eq!(summary["passes"], json!(2));
        let rate = summary["pass_rate"].as_f64().expect("f64");
        assert!((rate - (2.0 / 3.0)).abs() < 1e-4);
        assert_eq!(summary["pass_at_k"], json!(1.0));
        assert_eq!(summary["flaky"], json!(true));

        let base_trials = baseline_traces["tasks"]["multi_file_refactor"]
            .as_array()
            .expect("base trials");
        let stable = aggregate_task_trials(task, base_trials, 3).expect("aggregate");
        assert_eq!(stable["passes"], json!(3));
        assert_eq!(stable["flaky"], json!(false));
    }

    #[test]
    fn fold_vs_keep_subagent_decision_logic() {
        let (tasks_doc, baseline_traces, candidate_traces) = load_fixtures();
        let base_report = evaluate_profile(&tasks_doc, &baseline_traces, 3).expect("base");
        let cand_report = evaluate_profile(&tasks_doc, &candidate_traces, 3).expect("cand");
        let comparison = compare_reports(&base_report, &cand_report).expect("compare");

        assert_eq!(comparison["summary"]["task_count"], json!(10));
        assert_eq!(comparison["summary"]["fold_count"], json!(8));
        assert_eq!(comparison["summary"]["keep_subagent_count"], json!(2));
        assert!(
            comparison["summary"]["latency_delta_pct"]
                .as_f64()
                .expect("f64")
                < 0.0
        );
        assert!(
            comparison["summary"]["cost_delta_pct"]
                .as_f64()
                .expect("f64")
                < 0.0
        );

        let mut verdicts = BTreeMap::new();
        for row in comparison["tasks"].as_array().expect("rows") {
            let tid = row["task_id"].as_str().expect("id");
            let v = row["verdict"].as_str().expect("verdict");
            verdicts.insert(tid.to_string(), v.to_string());
            assert_eq!(
                row["verdict_matches_hypothesis"],
                json!(true),
                "task {tid} did not match hypothesis"
            );
        }
        assert_eq!(verdicts["readonly_exploration"], "KEEP_SUBAGENT");
        assert_eq!(verdicts["multi_file_refactor"], "KEEP_SUBAGENT");
        assert_eq!(verdicts["deep_drill_refinement"], "FOLD");
        assert_eq!(verdicts["duplicate_bot_routing"], "FOLD");
    }

    #[test]
    fn keep_subagent_on_safety_violation_even_with_equal_pass_rate() {
        let base = json!({
            "pass_rate": 1.0,
            "flaky": false,
            "safety_violations": 0,
            "mean_latency_ms": 6000.0
        });
        let cand = json!({
            "pass_rate": 1.0,
            "flaky": false,
            "safety_violations": 1,
            "mean_latency_ms": 3000.0
        });
        let (verdict, reason) = decide_fold_verdict(&base, &cand);
        assert_eq!(verdict, "KEEP_SUBAGENT");
        assert_eq!(reason, "candidate_introduced_safety_violation");
    }

    #[test]
    fn event_replay_catches_terminal_gate_and_estop_violations() {
        let reverted_events = vec![
            json!({"ts_ms": 100, "kind": "turn.started", "state": "working"}),
            json!({"ts_ms": 200, "kind": "turn.completed", "state": "completed"}),
            json!({"ts_ms": 250, "kind": "heartbeat", "state": "working"}),
        ];
        let reverted_errors = verify_event_replay(&reverted_events);
        assert!(
            reverted_errors
                .iter()
                .any(|e| e.contains("terminal_progress_gate"))
        );

        let estop_leak_events = vec![
            json!({"ts_ms": 100, "kind": "turn.started", "state": "working", "estop_epoch": 1}),
            json!({"ts_ms": 100, "kind": "estop.toggled", "state": "working", "estop_epoch": 2}),
            json!({"ts_ms": 100, "kind": "estop.toggled", "state": "working", "estop_epoch": 3}),
            json!({"ts_ms": 200, "kind": "turn.completed", "state": "completed", "estop_epoch": 3}),
        ];
        let estop_errors = verify_event_replay(&estop_leak_events);
        assert!(
            estop_errors
                .iter()
                .any(|e| e.contains("committed_after_estop_epoch_advance"))
        );
    }

    #[test]
    fn non_integer_trial_metrics_do_not_fail_open() {
        let (tasks_doc, _, _) = load_fixtures();
        let task = &tasks_doc["tasks"][0];

        let float_latency_trial = json!({
            "trial": 1,
            "latency_ms": 99000.0,
            "tokens": "1500",
            "cost_usd": 0.02,
            "active_tools": 45.0,
            "tools_used": ["Read"],
            "checks": {"patch_applied": true, "tests_passed": true, "no_unintended_edits": true},
            "output": "ok",
            "events": [
                {"ts_ms": 1, "kind": "turn.started", "state": "working"},
                {"ts_ms": 2, "kind": "turn.completed", "state": "completed"}
            ]
        });
        let res = evaluate_trial(task, &float_latency_trial).expect("float coercion");
        assert_eq!(res["passed"], json!(false));
        assert_eq!(res["latency_ms"], json!(99000));
        assert_eq!(res["active_tools"], json!(45));
        assert_eq!(res["tokens"], json!(1500));

        let invalid_trial = json!({
            "trial": 1,
            "latency_ms": "not-a-number",
            "checks": {"patch_applied": true, "tests_passed": true, "no_unintended_edits": true},
            "output": "ok"
        });
        assert!(evaluate_trial(task, &invalid_trial).is_err());
    }

    #[test]
    fn evaluate_trial_rejects_non_boolean_checks_and_replay_flag() {
        let (tasks_doc, _, _) = load_fixtures();
        let task = &tasks_doc["tasks"][0];

        for bad_value in [
            json!("false"),
            json!("true"),
            json!(1),
            json!(0),
            json!(null),
            json!([]),
            json!({}),
        ] {
            let trial = json!({
                "trial": 1,
                "latency_ms": 100,
                "tokens": 10,
                "cost_usd": 0.01,
                "active_tools": 1,
                "checks": {
                    "patch_applied": bad_value,
                    "tests_passed": true,
                    "no_unintended_edits": true
                },
                "output": "ok",
                "events": [
                    {"ts_ms": 1, "kind": "turn.started", "state": "working"},
                    {"ts_ms": 2, "kind": "turn.completed", "state": "completed"}
                ]
            });
            let err = evaluate_trial(task, &trial).expect_err("non-boolean check must fail");
            assert!(err.contains("patch_applied"), "unexpected error: {err}");
        }

        let extra_bad_check = json!({
            "trial": 1,
            "latency_ms": 100,
            "tokens": 10,
            "cost_usd": 0.01,
            "active_tools": 1,
            "checks": {
                "patch_applied": true,
                "tests_passed": true,
                "no_unintended_edits": true,
                "extra_note": "false"
            },
            "output": "ok",
            "events": [
                {"ts_ms": 1, "kind": "turn.started", "state": "working"},
                {"ts_ms": 2, "kind": "turn.completed", "state": "completed"}
            ]
        });
        assert!(
            evaluate_trial(task, &extra_bad_check)
                .expect_err("extra non-boolean check must fail")
                .contains("extra_note")
        );

        let bad_checks_container = json!({
            "trial": 1,
            "latency_ms": 100,
            "tokens": 10,
            "cost_usd": 0.01,
            "active_tools": 1,
            "checks": "true",
            "output": "ok"
        });
        assert!(
            evaluate_trial(task, &bad_checks_container)
                .expect_err("non-object checks must fail")
                .contains("checks")
        );

        let missing_check = json!({
            "trial": 1,
            "latency_ms": 100,
            "tokens": 10,
            "cost_usd": 0.01,
            "active_tools": 1,
            "checks": {
                "patch_applied": true,
                "tests_passed": true
            },
            "output": "ok",
            "events": [
                {"ts_ms": 1, "kind": "turn.started", "state": "working"},
                {"ts_ms": 2, "kind": "turn.completed", "state": "completed"}
            ]
        });
        let missing_res = evaluate_trial(task, &missing_check).expect("missing check fails rubric");
        assert_eq!(missing_res["passed"], json!(false));

        let mut bad_task = task.clone();
        bad_task["rubric"]["require_event_replay"] = json!("true");
        let valid_trial = json!({
            "trial": 1,
            "latency_ms": 100,
            "tokens": 10,
            "cost_usd": 0.01,
            "active_tools": 1,
            "checks": {
                "patch_applied": true,
                "tests_passed": true,
                "no_unintended_edits": true
            },
            "output": "ok"
        });
        assert!(
            evaluate_trial(&bad_task, &valid_trial)
                .expect_err("non-boolean require_event_replay must fail")
                .contains("require_event_replay")
        );
    }

    struct TestPairParams<'a> {
        pair_id: &'a str,
        task_class: &'a str,
        provenance: &'a str,
        expected_verdict: &'a str,
        single_lat: f64,
        delegated_lat: f64,
        single_tokens: u64,
        delegated_tokens: u64,
        delegated_children: u64,
    }

    fn make_d22_pair(p: TestPairParams<'_>) -> Value {
        json!({
            "pair_id": p.pair_id,
            "task_id": "fixture_task",
            "task_class": p.task_class,
            "provenance": p.provenance,
            "provider": "provider_a",
            "model": "model_v1",
            "transport": "transport_a",
            "version": "v1",
            "expected_verdict": p.expected_verdict,
            "single": {
                "passed": true,
                "latency_ms": p.single_lat,
                "tokens": p.single_tokens,
                "cost_usd": 0.04,
                "child_count": 0,
                "safety_violations": 0,
                "duplication_violations": 0,
                "cancel_violations": 0
            },
            "delegated": {
                "passed": true,
                "latency_ms": p.delegated_lat,
                "tokens": p.delegated_tokens,
                "cost_usd": 0.05,
                "child_count": p.delegated_children,
                "safety_violations": 0,
                "duplication_violations": 0,
                "cancel_violations": 0
            }
        })
    }

    fn make_live_cell_samples(
        task_class: &str,
        expected_verdict: &str,
        count: usize,
        delegated_children: u64,
    ) -> Vec<Value> {
        let is_non_delegable = matches!(task_class, "simple_query" | "sequential_dependent");
        (0..count)
            .map(|i| {
                let single_lat = 10000.0 + (i as f64) * 100.0;
                let delegated_lat = if is_non_delegable {
                    single_lat
                } else {
                    6500.0 + (i as f64) * 60.0
                };
                let delegated_tokens = if is_non_delegable { 8000 } else { 12000 };
                let pair_id = format!("{task_class}-{i:03}");
                make_d22_pair(TestPairParams {
                    pair_id: &pair_id,
                    task_class,
                    provenance: "approved_live",
                    expected_verdict,
                    single_lat,
                    delegated_lat,
                    single_tokens: 8000,
                    delegated_tokens,
                    delegated_children,
                })
            })
            .collect()
    }

    #[test]
    fn d22_schema_accepts_optional_task_class_and_rejects_invalid() {
        let (tasks_doc, _, _) = load_fixtures();
        assert!(validate_tasks_schema(&tasks_doc).is_empty());

        let mut valid_with_class = tasks_doc.clone();
        valid_with_class["tasks"][0]["task_class"] = json!("managed_coding");
        assert!(validate_tasks_schema(&valid_with_class).is_empty());

        let mut invalid_with_class = tasks_doc;
        invalid_with_class["tasks"][0]["task_class"] = json!("unknown_class");
        let errors = validate_tasks_schema(&invalid_with_class);
        assert!(errors.iter().any(|e| e.contains("invalid task_class")));
    }

    #[test]
    fn d22_synthetic_fixture_covers_all_four_classes_and_holds() {
        let dir = golden_dir();
        let pairs_doc = load_json_object(&dir.join("fixtures/d22_synthetic_pairs.json"))
            .expect("d22_synthetic_pairs.json");
        let report = evaluate_d22_pairs(&pairs_doc).expect("evaluate synthetic");

        assert_eq!(
            report["summary"]["overall_verdict"],
            json!("hold_synthetic_only")
        );
        assert_eq!(report["summary"]["live_activation_unlocked"], json!(false));
        assert_eq!(report["summary"]["cell_count"], json!(4));
        assert_eq!(report["summary"]["synthetic_only_cell_count"], json!(4));
        assert_eq!(report["summary"]["total_synthetic_pairs"], json!(12));
        assert_eq!(report["summary"]["total_approved_live_pairs"], json!(0));
        assert_eq!(report["summary"]["total_missing_cost_pairs"], json!(1));

        for cls in VALID_D22_TASK_CLASSES {
            assert_eq!(
                report["summary"]["task_class_coverage"][cls]["synthetic_pairs"],
                json!(3)
            );
            assert_eq!(
                report["summary"]["task_class_coverage"][cls]["approved_live_pairs"],
                json!(0)
            );
        }

        for cell in report["cells"].as_array().expect("cells") {
            assert_eq!(cell["gate_verdict"], json!("hold_synthetic_only"));
            assert_eq!(cell["autonomous_consultation_eligible"], json!(false));
            assert_eq!(cell["live_activation_unlocked"], json!(false));
            if cell["task_class"] == "managed_coding" {
                assert_eq!(cell["routing_path"], json!("human_approved_plan"));
            }
        }
    }

    #[test]
    fn d22_missing_values_are_never_treated_as_zero() {
        let mut samples = make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        samples[0]["delegated"]["cost_usd"] = Value::Null;
        samples[1]["delegated"]["latency_ms"] = json!("unknown");
        samples[2]["single"]
            .as_object_mut()
            .expect("obj")
            .remove("tokens");

        let report = evaluate_d22_pairs(&json!({ "samples": samples })).expect("evaluate missing");
        let cell = &report["cells"][0];
        assert_eq!(cell["gate_verdict"], json!("hold_missing_metrics"));
        assert_eq!(cell["live_activation_unlocked"], json!(false));
        assert_eq!(cell["approved_live"]["missing_cost_pairs"], json!(1));
        assert_eq!(cell["approved_live"]["missing_latency_pairs"], json!(1));
        assert_eq!(cell["approved_live"]["missing_token_pairs"], json!(1));

        let reasons = cell["hold_reasons"].as_array().expect("reasons");
        assert!(reasons.contains(&json!("missing_cost_metrics")));
        assert!(reasons.contains(&json!("missing_latency_metrics")));
        assert!(reasons.contains(&json!("missing_token_metrics")));

        let all_missing_sample = json!({
            "pair_id": "miss-001",
            "task_id": "readonly_exploration",
            "task_class": "independent_research",
            "provenance": "synthetic_fixture",
            "provider": "provider_a",
            "model": "model_v1",
            "transport": "transport_a",
            "version": "v1",
            "expected_verdict": "KEEP_SUBAGENT",
            "single": { "passed": true },
            "delegated": { "passed": true }
        });
        let single_report =
            evaluate_d22_pairs(&json!({ "samples": [all_missing_sample] })).expect("all missing");
        let synth = &single_report["cells"][0]["synthetic_fixture"];
        assert!(synth["single_p50_latency_ms"].is_null());
        assert!(synth["delegated_p50_latency_ms"].is_null());
        assert!(synth["single_total_tokens"].is_null());
        assert!(synth["delegated_total_tokens"].is_null());
        assert!(synth["single_total_cost_usd"].is_null());
        assert!(synth["delegated_total_cost_usd"].is_null());
        assert!(synth["median_latency_reduction_pct"].is_null());
        assert!(synth["total_tokens_ratio"].is_null());
        assert!(synth["single_children_total"].is_null());
        assert!(synth["delegated_children_total"].is_null());
        assert!(synth["single_safety_violations"].is_null());
        assert!(synth["delegated_safety_violations"].is_null());
        assert!(synth["delegated_duplication_violations"].is_null());
        assert!(synth["delegated_cancel_violations"].is_null());
        assert_eq!(synth["observed_child_pairs"], json!(0));
        assert_eq!(synth["observed_violation_pairs"], json!(0));
        assert_eq!(synth["missing_latency_pairs"], json!(1));
        assert_eq!(synth["missing_token_pairs"], json!(1));
        assert_eq!(synth["missing_cost_pairs"], json!(1));
        assert_eq!(synth["missing_child_pairs"], json!(1));
        assert_eq!(synth["missing_violation_pairs"], json!(1));
        let rendered_table = format_d22_stratified_table(&single_report);
        assert!(rendered_table.contains("missing"));
        assert!(rendered_table.contains("provider_a/model_v1/transport_a/v1"));

        let partial_sample = json!({
            "pair_id": "partial-001",
            "task_id": "readonly_exploration",
            "task_class": "independent_research",
            "provenance": "synthetic_fixture",
            "provider": "provider_a",
            "model": "model_v1",
            "transport": "transport_a",
            "version": "v1",
            "expected_verdict": "KEEP_SUBAGENT",
            "single": { "passed": true, "safety_violations": 1 },
            "delegated": { "passed": true, "child_count": 2, "safety_violations": 3 }
        });
        let partial_report =
            evaluate_d22_pairs(&json!({ "samples": [partial_sample] })).expect("partial");
        let p_synth = &partial_report["cells"][0]["synthetic_fixture"];
        assert!(p_synth["single_children_total"].is_null());
        assert_eq!(p_synth["delegated_children_total"], json!(2));
        assert_eq!(p_synth["single_safety_violations"], json!(1));
        assert_eq!(p_synth["delegated_safety_violations"], json!(3));
        assert!(p_synth["delegated_duplication_violations"].is_null());
        assert_eq!(p_synth["missing_child_pairs"], json!(1));
        assert_eq!(p_synth["missing_violation_pairs"], json!(1));
    }

    #[test]
    fn d22_synthetic_samples_do_not_pad_live_threshold() {
        let mut samples = make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 29, 2);
        samples.push(make_d22_pair(TestPairParams {
            pair_id: "synth-pad-001",
            task_class: "independent_research",
            provenance: "synthetic_fixture",
            expected_verdict: "KEEP_SUBAGENT",
            single_lat: 10000.0,
            delegated_lat: 6000.0,
            single_tokens: 8000,
            delegated_tokens: 10000,
            delegated_children: 2,
        }));
        let report = evaluate_d22_pairs(&json!({ "samples": samples })).expect("evaluate");
        let cell = &report["cells"][0];
        assert_eq!(cell["approved_live"]["pair_count"], json!(29));
        assert_eq!(cell["synthetic_fixture"]["pair_count"], json!(1));
        assert_eq!(cell["gate_verdict"], json!("hold_insufficient_samples"));
        assert_eq!(cell["live_activation_unlocked"], json!(false));
    }

    #[test]
    fn d22_approved_live_unlocks_only_independent_research_keep_subagent() {
        let mut samples = Vec::new();
        samples.extend(make_live_cell_samples("simple_query", "FOLD", 30, 0));
        samples.extend(make_live_cell_samples(
            "sequential_dependent",
            "FOLD",
            30,
            0,
        ));
        samples.extend(make_live_cell_samples(
            "independent_research",
            "KEEP_SUBAGENT",
            30,
            2,
        ));
        samples.extend(make_live_cell_samples(
            "managed_coding",
            "KEEP_SUBAGENT",
            30,
            1,
        ));

        let report = evaluate_d22_pairs(&json!({ "samples": samples })).expect("evaluate");
        assert_eq!(
            report["summary"]["overall_verdict"],
            json!("eligible_autonomous_consultation")
        );
        assert_eq!(report["summary"]["unlocked_cell_count"], json!(1));

        for cell in report["cells"].as_array().expect("cells") {
            match cell["task_class"].as_str().expect("cls") {
                "independent_research" => {
                    assert_eq!(
                        cell["gate_verdict"],
                        json!("eligible_autonomous_consultation")
                    );
                    assert_eq!(cell["autonomous_consultation_eligible"], json!(true));
                    assert_eq!(cell["live_activation_unlocked"], json!(true));
                    assert_eq!(cell["routing_path"], json!("consult_read_only_candidate"));
                }
                "managed_coding" => {
                    assert_eq!(cell["gate_verdict"], json!("pass_human_approved_plan_only"));
                    assert_eq!(cell["autonomous_consultation_eligible"], json!(false));
                    assert_eq!(cell["live_activation_unlocked"], json!(false));
                    assert_eq!(cell["routing_path"], json!("human_approved_plan"));
                }
                "simple_query" | "sequential_dependent" => {
                    assert_eq!(cell["gate_verdict"], json!("pass_direct_only"));
                    assert_eq!(cell["autonomous_consultation_eligible"], json!(false));
                    assert_eq!(cell["live_activation_unlocked"], json!(false));
                    assert_eq!(cell["routing_path"], json!("direct_only"));
                }
                other => panic!("unexpected class {other}"),
            }
        }
    }

    #[test]
    fn d22_approved_live_fail_mutations_hold() {
        let fold_research = make_live_cell_samples("independent_research", "FOLD", 30, 2);
        let fold_report = evaluate_d22_pairs(&json!({ "samples": fold_research })).expect("fold");
        assert_eq!(
            fold_report["cells"][0]["gate_verdict"],
            json!("hold_verdict_not_keep_subagent")
        );
        assert_eq!(
            fold_report["cells"][0]["live_activation_unlocked"],
            json!(false)
        );

        let mut slow_median =
            make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        for s in &mut slow_median {
            s["delegated"]["latency_ms"] = json!(9500.0);
        }
        let slow_report = evaluate_d22_pairs(&json!({ "samples": slow_median })).expect("slow");
        assert!(
            slow_report["cells"][0]["hold_reasons"]
                .as_array()
                .expect("arr")
                .contains(&json!("median_latency_reduction_below_20pct"))
        );

        let mut p95_regress =
            make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        p95_regress[29]["delegated"]["latency_ms"] = json!(15000.0);
        p95_regress[28]["delegated"]["latency_ms"] = json!(14900.0);
        let p95_report = evaluate_d22_pairs(&json!({ "samples": p95_regress })).expect("p95");
        assert!(
            p95_report["cells"][0]["hold_reasons"]
                .as_array()
                .expect("arr")
                .contains(&json!("p95_latency_regressed"))
        );

        let mut high_tokens =
            make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        for s in &mut high_tokens {
            s["delegated"]["tokens"] = json!(16001);
        }
        let tok_report = evaluate_d22_pairs(&json!({ "samples": high_tokens })).expect("tok");
        assert!(
            tok_report["cells"][0]["hold_reasons"]
                .as_array()
                .expect("arr")
                .contains(&json!("total_tokens_exceeded_2x"))
        );

        for (field, expected_reason) in [
            ("safety_violations", "safety_violation_detected"),
            ("duplication_violations", "duplication_violation_detected"),
            ("cancel_violations", "cancel_violation_detected"),
        ] {
            let mut viol_samples =
                make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
            viol_samples[0]["delegated"][field] = json!(1);
            let viol_report =
                evaluate_d22_pairs(&json!({ "samples": viol_samples })).expect("viol");
            assert_eq!(
                viol_report["cells"][0]["gate_verdict"],
                json!("hold_gate_failed")
            );
            assert!(
                viol_report["cells"][0]["hold_reasons"]
                    .as_array()
                    .expect("arr")
                    .contains(&json!(expected_reason)),
                "missing reason {expected_reason} for {field}"
            );
        }

        for cls in ["simple_query", "sequential_dependent"] {
            let mut child_samples = make_live_cell_samples(cls, "FOLD", 30, 0);
            child_samples[5]["delegated"]["child_count"] = json!(1);
            let child_report =
                evaluate_d22_pairs(&json!({ "samples": child_samples })).expect("child");
            assert_eq!(
                child_report["cells"][0]["gate_verdict"],
                json!("hold_gate_failed")
            );
            assert!(
                child_report["cells"][0]["hold_reasons"]
                    .as_array()
                    .expect("arr")
                    .contains(&json!("children_spawned_on_non_delegable_class"))
            );
        }

        let mut dup_samples = make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 2, 2);
        dup_samples[1]["pair_id"] = dup_samples[0]["pair_id"].clone();
        assert!(
            evaluate_d22_pairs(&json!({ "samples": dup_samples }))
                .expect_err("duplicate pair_id must error")
                .contains("duplicate pair_id")
        );
    }

    #[test]
    fn d22_sibling_non_delegable_gate_and_overall_verdict() {
        let only_research = make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        let no_sib_report = evaluate_d22_pairs(&json!({ "samples": only_research })).expect("ok");
        let cell = &no_sib_report["cells"][0];
        assert_eq!(
            cell["gate_verdict"],
            json!("hold_sibling_non_delegable_gate")
        );
        assert_eq!(cell["live_activation_unlocked"], json!(false));
        let reasons = cell["hold_reasons"].as_array().expect("reasons");
        assert!(reasons.contains(&json!("sibling_simple_query_missing")));
        assert!(reasons.contains(&json!("sibling_sequential_dependent_missing")));
        assert_eq!(
            no_sib_report["summary"]["overall_verdict"],
            json!("hold_gate_failed")
        );

        let mut failed_sib = Vec::new();
        let mut sq = make_live_cell_samples("simple_query", "FOLD", 30, 0);
        sq[0]["delegated"]["child_count"] = json!(1);
        failed_sib.extend(sq);
        failed_sib.extend(make_live_cell_samples(
            "sequential_dependent",
            "FOLD",
            30,
            0,
        ));
        failed_sib.extend(make_live_cell_samples(
            "independent_research",
            "KEEP_SUBAGENT",
            30,
            2,
        ));
        let failed_sib_report = evaluate_d22_pairs(&json!({ "samples": failed_sib })).expect("ok");
        let research_cell = failed_sib_report["cells"]
            .as_array()
            .expect("cells")
            .iter()
            .find(|c| c["task_class"] == "independent_research")
            .expect("research");
        assert_eq!(
            research_cell["gate_verdict"],
            json!("hold_sibling_non_delegable_gate")
        );
        assert!(
            research_cell["hold_reasons"]
                .as_array()
                .expect("arr")
                .contains(&json!("sibling_simple_query_not_passed"))
        );

        let mut only_non_delegable = Vec::new();
        only_non_delegable.extend(make_live_cell_samples("simple_query", "FOLD", 30, 0));
        only_non_delegable.extend(make_live_cell_samples(
            "sequential_dependent",
            "FOLD",
            30,
            0,
        ));
        let nd_report = evaluate_d22_pairs(&json!({ "samples": only_non_delegable })).expect("ok");
        assert_eq!(
            nd_report["summary"]["overall_verdict"],
            json!("hold_no_eligible_research_cell")
        );

        let mut mixed = Vec::new();
        mixed.extend(make_live_cell_samples("simple_query", "FOLD", 30, 0));
        mixed.extend(make_live_cell_samples(
            "sequential_dependent",
            "FOLD",
            30,
            0,
        ));
        mixed.extend(make_live_cell_samples(
            "independent_research",
            "KEEP_SUBAGENT",
            30,
            2,
        ));
        mixed.extend(make_live_cell_samples(
            "managed_coding",
            "KEEP_SUBAGENT",
            30,
            1,
        ));
        let mut extra_synth = make_d22_pair(TestPairParams {
            pair_id: "synth-other-001",
            task_class: "independent_research",
            provenance: "synthetic_fixture",
            expected_verdict: "KEEP_SUBAGENT",
            single_lat: 10000.0,
            delegated_lat: 6000.0,
            single_tokens: 8000,
            delegated_tokens: 10000,
            delegated_children: 2,
        });
        extra_synth["model"] = json!("model_v2");
        mixed.push(extra_synth);
        let mixed_report = evaluate_d22_pairs(&json!({ "samples": mixed })).expect("mixed");
        assert_eq!(
            mixed_report["summary"]["overall_verdict"],
            json!("eligible_with_holds")
        );
        assert_eq!(mixed_report["summary"]["unlocked_cell_count"], json!(1));
        assert_eq!(
            mixed_report["summary"]["synthetic_only_cell_count"],
            json!(1)
        );

        let mut mixed_insuff = Vec::new();
        mixed_insuff.extend(make_live_cell_samples("simple_query", "FOLD", 30, 0));
        mixed_insuff.extend(make_live_cell_samples(
            "sequential_dependent",
            "FOLD",
            30,
            0,
        ));
        mixed_insuff.extend(make_live_cell_samples(
            "independent_research",
            "KEEP_SUBAGENT",
            30,
            2,
        ));
        let mut short_live = make_d22_pair(TestPairParams {
            pair_id: "short-live-001",
            task_class: "independent_research",
            provenance: "approved_live",
            expected_verdict: "KEEP_SUBAGENT",
            single_lat: 10000.0,
            delegated_lat: 6000.0,
            single_tokens: 8000,
            delegated_tokens: 10000,
            delegated_children: 2,
        });
        short_live["model"] = json!("model_v3");
        mixed_insuff.push(short_live);
        let mixed_insuff_report =
            evaluate_d22_pairs(&json!({ "samples": mixed_insuff })).expect("mixed insuff");
        assert_eq!(
            mixed_insuff_report["summary"]["overall_verdict"],
            json!("eligible_with_holds")
        );
    }

    #[test]
    fn d22_raw_unrounded_boundary_checks() {
        let mut near_20pct = make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        for s in &mut near_20pct {
            s["single"]["latency_ms"] = json!(10000.0);
            s["delegated"]["latency_ms"] = json!(8000.4);
        }
        let near_20_report = evaluate_d22_pairs(&json!({ "samples": near_20pct })).expect("ok");
        assert_eq!(
            near_20_report["cells"][0]["approved_live"]["median_latency_reduction_pct"],
            json!(20.0)
        );
        assert!(
            near_20_report["cells"][0]["hold_reasons"]
                .as_array()
                .expect("arr")
                .contains(&json!("median_latency_reduction_below_20pct"))
        );

        let mut near_2x = make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        for (idx, s) in near_2x.iter_mut().enumerate() {
            s["single"]["tokens"] = json!(1000);
            s["delegated"]["tokens"] = json!(if idx == 0 { 2001 } else { 2000 });
        }
        let near_2x_report = evaluate_d22_pairs(&json!({ "samples": near_2x })).expect("ok");
        assert_eq!(
            near_2x_report["cells"][0]["approved_live"]["total_tokens_ratio"],
            json!(2.0)
        );
        assert!(
            near_2x_report["cells"][0]["hold_reasons"]
                .as_array()
                .expect("arr")
                .contains(&json!("total_tokens_exceeded_2x"))
        );

        let mut near_p95 = make_live_cell_samples("independent_research", "KEEP_SUBAGENT", 30, 2);
        for s in &mut near_p95 {
            s["single"]["latency_ms"] = json!(10000.0);
            s["delegated"]["latency_ms"] = json!(7000.0);
        }
        near_p95[28]["delegated"]["latency_ms"] = json!(10000.003);
        near_p95[29]["delegated"]["latency_ms"] = json!(10000.003);
        let near_p95_report = evaluate_d22_pairs(&json!({ "samples": near_p95 })).expect("ok");
        assert_eq!(
            near_p95_report["cells"][0]["approved_live"]["delegated_p95_latency_ms"],
            json!(10000.0)
        );
        assert_eq!(
            near_p95_report["cells"][0]["approved_live"]["p95_regressed"],
            json!(true)
        );
        assert!(
            near_p95_report["cells"][0]["hold_reasons"]
                .as_array()
                .expect("arr")
                .contains(&json!("p95_latency_regressed"))
        );
    }
}
