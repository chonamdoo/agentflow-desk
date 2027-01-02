pub(crate) mod assist;
pub(crate) mod branches;
pub mod effects;
pub mod fence;
pub(crate) mod links;
pub mod tools;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::bot_workflows::{
    approved_send_body, compute_behavior_sha256, compute_step_input_sha256, eval_extract_step,
    eval_pred, execute_tabular_query_with_deadline, handed_input, paired_send, parallel,
    send_binding, step_taints_model_output, workflow_has_model,
};
use af_desk_db::workflow_trials::{TrialAttemptSummary, TrialEffectWrite, TrialStepWrite};
use serde_json::{Map, Value, json};

use crate::workflow_trial::effects::TrialOverlayFs;
use crate::workflow_trial::fence::{
    ReachedTargets, evaluate_acceptance, locked_spec_scope_paths, locked_spec_wall_ms,
    protected_steps_ran, string_set,
};
use crate::workflow_trial::tools::{is_tool_blocked, required_tool_for_step};

#[derive(Clone)]
pub struct TrialRunInput {
    pub workspace_root: Option<PathBuf>,
    pub protected_login_dirs: Vec<String>,
    pub definition: Value,
    pub locked_spec: Value,
    pub initial_state: Map<String, Value>,
    pub stubs: Map<String, Value>,
}

pub(crate) struct ResultSet {
    pub history: Vec<TrialAttemptSummary>,
    pub attempt: i64,
    pub steps: Value,
    pub output: TrialRunOutput,
}

pub struct TrialRunOutput {
    pub final_status: String,
    pub attempt_status: String,
    pub reason_code: Option<String>,
    pub behavior_sha256: String,
    pub step_records: Vec<TrialStepWrite>,
    pub virtual_effects: Vec<TrialEffectWrite>,
    pub acceptance_results: Value,
    pub evidence_counts: Value,
    pub observation_json: Option<Value>,
    pub elapsed_ms: i64,
    pub receipt_verdict: Option<String>,
    pub started_at: i64,
    pub ended_at: i64,
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn jstr<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

pub trait TrialModel: Sync {
    fn context(&mut self, attempt: i64, role: &'static str);
    fn assisted(&self) -> bool;
    fn check(&self) -> Result<(), &'static str>;
    fn invoke(
        &self,
        idx: usize,
        step: &Value,
        inputs: Value,
        remaining: Duration,
        failed: Option<&AtomicBool>,
    ) -> Result<(Value, String, i64), &'static str>;
}

fn model_failure_status(code: &str) -> &'static str {
    match code {
        "trial_timeout" => "expired",
        "workflow_model_limit" => "exhausted",
        _ => "failed",
    }
}

pub fn run_trial(
    input: TrialRunInput,
    model: &impl TrialModel,
    outer_deadline: Option<Instant>,
) -> TrialRunOutput {
    let started_at = unix_ms();
    let timer = Instant::now();

    let steps: Vec<Value> = input
        .definition
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let wall_ms = locked_spec_wall_ms(&input.locked_spec, &steps);
    let local_deadline = timer + Duration::from_millis(wall_ms as u64);
    let deadline = outer_deadline.map_or(local_deadline, |end| end.min(local_deadline));
    let has_model = workflow_has_model(&steps);
    let mut model_steps = 0;
    let mut taint = i64::from(input.definition["trigger"]["type"] != "manual");
    let mut ceiling = if taint == 0 { 3 } else { 1 };
    let behavior_sha256 = compute_behavior_sha256(&input.definition);
    let read_scope = locked_spec_scope_paths(&input.locked_spec, "readPaths");
    let write_scope = locked_spec_scope_paths(&input.locked_spec, "writePaths");
    let delegate_scope = locked_spec_scope_paths(&input.locked_spec, "delegateRepoIds");
    let must_reach = string_set(input.locked_spec.get("mustReach"));
    let approval_before = string_set(input.locked_spec.get("approvalBefore"));
    let preserve = string_set(input.locked_spec.get("preserve"));

    let mut overlay = TrialOverlayFs::new(input.workspace_root, input.protected_login_dirs);
    let mut state = input.initial_state;
    let mut step_records: Vec<TrialStepWrite> = Vec::new();
    let mut reached = ReachedTargets::default();
    let mut executed = BTreeSet::new();
    let mut approval_seen = false;
    let mut send_approval = None;
    let mut real_count = 0i64;
    let mut overlay_count = 0i64;
    let mut assumed_count = 0i64;
    let mut simulated_count = 0i64;
    let mut failed_info: Option<(usize, String, String, String, &'static str)> = None;

    let max_iters = (steps.len() * 4).max(4);
    let mut idx = 0usize;
    let mut iters = 0usize;

    while idx < steps.len() {
        if Instant::now() >= deadline {
            failed_info = Some((
                idx,
                String::new(),
                "timeout".into(),
                "trial_timeout".into(),
                "expired",
            ));
            break;
        }
        if iters >= max_iters {
            failed_info = Some((
                idx,
                String::new(),
                "loop".into(),
                "E_WORKFLOW_MAX_ITERATIONS".into(),
                "failed",
            ));
            break;
        }
        iters += 1;

        if (has_model || model.assisted())
            && let Err(reason) = model.check()
        {
            failed_info = Some((
                idx,
                String::new(),
                "policy".into(),
                reason.into(),
                model_failure_status(reason),
            ));
            break;
        }
        let step = &steps[idx];
        let kind = jstr(step, "kind").to_string();
        let name = jstr(step, "stepName").to_string();
        let req_tool = required_tool_for_step(step);
        let out_key = step
            .get("outputKey")
            .and_then(Value::as_str)
            .map(str::to_string);
        let input_sha = compute_step_input_sha256(idx, &kind, step, &state);
        let step_start = unix_ms();
        let mut next_idx = idx + 1;
        let mut skipped_range: Option<(usize, usize)> = None;

        let blocked_reason: Option<&'static str> = if parallel::walk(std::slice::from_ref(step))
            .filter_map(required_tool_for_step)
            .any(is_tool_blocked)
        {
            Some("E_TRIAL_TOOL_BLOCKED")
        } else if !approval_seen
            && parallel::walk(std::slice::from_ref(step)).any(|s| {
                approval_before.contains(jstr(s, "kind"))
                    || required_tool_for_step(s).is_some_and(|t| approval_before.contains(t))
            })
        {
            Some("invariant_violation")
        } else {
            None
        };

        let restricted = taint == 1 || ceiling <= 1;
        let mut model_cap = None;
        let exec_res: Result<(&'static str, Value), (String, &'static str)> = if let Some(code) =
            blocked_reason
        {
            let st = if code == "invariant_violation" {
                "failed"
            } else {
                "blocked"
            };
            Err((code.to_string(), st))
        } else {
            match kind.as_str() {
                "code" | "bounded_repair" if restricted => {
                    Err(("E_POLICY_ASK_CEILING".into(), "blocked"))
                }
                "code" | "bounded_repair" => {
                    let stub = input
                        .stubs
                        .get(&name)
                        .or_else(|| out_key.as_ref().and_then(|key| input.stubs.get(key)))
                        .unwrap_or(&Value::Null);
                    match links::simulate(step, &state, stub) {
                        Ok(output) => {
                            if let Some(key) = &out_key {
                                state.insert(key.clone(), output.clone());
                            }
                            Ok((
                                "assumed",
                                json!({"assumed":true,"output":output,"modelCalls":0}),
                            ))
                        }
                        Err(code) => Err((
                            code.into(),
                            if code == "invariant_violation" || code == "attempt_limit" {
                                "failed"
                            } else {
                                "blocked"
                            },
                        )),
                    }
                }
                "check" => match eval_pred(&state, &step["predicate"]) {
                    Ok(true) => {
                        if let Some(k) = &out_key {
                            state.insert(k.clone(), Value::Bool(true));
                        }
                        Ok(("pure", json!({ "passed": true })))
                    }
                    Ok(false) => Err(("E_WORKFLOW_CHECK_FAILED".into(), "failed")),
                    Err(e) => Err((e.code().into(), "failed")),
                },
                "decide_rule" => match eval_pred(&state, &step["predicate"]) {
                    Ok(matched) => {
                        let target = step[if matched {
                            "thenNextIndex"
                        } else {
                            "elseNextIndex"
                        }]
                        .as_u64()
                        .unwrap_or(0) as usize;
                        if target <= idx || target > steps.len() {
                            Err(("E_WORKFLOW_STEP_OUT_OF_RANGE".into(), "failed"))
                        } else if steps[idx + 1..target].iter().any(|s| {
                            matches!(
                                jstr(s, "kind"),
                                "check"
                                    | "delegate_af"
                                    | "code"
                                    | "bounded_repair"
                                    | "effect_send"
                                    | "parallel"
                            )
                        }) {
                            Err(("E_WORKFLOW_CANNOT_SKIP_CHECK".into(), "failed"))
                        } else {
                            if target > idx + 1 {
                                skipped_range = Some((idx + 1, target));
                            }
                            next_idx = target;
                            Ok((
                                "pure",
                                json!({ "matched": matched, "nextStepIndex": target }),
                            ))
                        }
                    }
                    Err(e) => Err((e.code().into(), "failed")),
                },
                "parallel" => {
                    let result = branches::run(
                        idx, step, &state, deadline.min(branches::deadline()), || model.check(),
                        |id, s, input, left, failed| model.invoke(id, s, input, left, Some(failed)),
                    ).and_then(|run| {
                        let calls = parallel::join(
                            step, &run.output, &mut state, &mut taint, &mut ceiling, run.cap,
                        ).map_err(|_| "invariant_violation")?;
                        model_steps += calls;
                        for child in parallel::children(step) {
                            reached.record(required_tool_for_step(child), jstr(child,"kind"), jstr(child,"stepName"));
                        }
                        let mode = if calls > 0 { "real" } else { "pure" };
                        let evidence = json!({
                            "sessionIds": run.sessions,
                            "taint": taint,
                            "authorityCeiling": ceiling,
                            "outputKeys": run.output.as_object().map(|o|o.keys().collect::<Vec<_>>())
                        });
                        Ok((mode,evidence))
                    });
                    result.map_err(|e| {
                        let status = model_failure_status(&e);
                        (e, status)
                    })
                }
                "tabular_query" => {
                    match execute_tabular_query_with_deadline(step, &state, Some(deadline)) {
                        Ok((full, summary)) => {
                            if let Some(k) = &out_key {
                                state.insert(k.clone(), full);
                            }
                            Ok(("pure", summary))
                        }
                        Err(code) => {
                            let status = if Instant::now() >= deadline {
                                "expired"
                            } else {
                                "failed"
                            };
                            let final_code = if status == "expired" {
                                "trial_timeout".to_string()
                            } else {
                                code
                            };
                            Err((final_code, status))
                        }
                    }
                }
                "extract" => match eval_extract_step(step, &state) {
                    Ok((val, summary)) => {
                        if let Some(k) = &out_key {
                            state.insert(k.clone(), val);
                        }
                        Ok(("pure", summary))
                    }
                    Err(code) => Err((code, "failed")),
                },
                "file" => match jstr(step, "mode") {
                    "read" => {
                        let rel = jstr(step, "relPath");
                        if read_scope.as_ref().is_some_and(|s| !s.contains(rel)) {
                            Err(("invariant_violation".into(), "failed"))
                        } else {
                            match overlay.read_file_snapshot(rel) {
                                Ok((capped, bytes, truncated)) => {
                                    if let Some(k) = &out_key {
                                        state.insert(k.clone(), capped);
                                    }
                                    Ok(("real", json!({ "bytes": bytes, "truncated": truncated })))
                                }
                                Err(code) => Err((code.into(), "failed")),
                            }
                        }
                    }
                    "write" if restricted => Err(("E_POLICY_ASK_CEILING".into(), "blocked")),
                    "write" => {
                        let rel = jstr(step, "relPath");
                        if write_scope.as_ref().is_some_and(|s| !s.contains(rel)) {
                            Err(("invariant_violation".into(), "failed"))
                        } else {
                            let content = match state.get(jstr(step, "contentFromStateKey")) {
                                Some(Value::String(s)) => Ok(s.clone()),
                                Some(v) => Ok(serde_json::to_string(v).unwrap_or_default()),
                                None => Err("E_TRIAL_SOURCE_KEY_MISSING"),
                            };
                            match content {
                                Ok(txt) => match overlay.write_overlay_file(
                                    rel,
                                    &txt,
                                    idx as i64,
                                    unix_ms(),
                                ) {
                                    Ok((payload_sha, bytes)) => {
                                        let out = json!({
                                            "overlay": true,
                                            "written": false,
                                            "bytes": bytes,
                                            "payloadSha256": payload_sha,
                                            "dispatchable": false,
                                        });
                                        if let Some(k) = &out_key {
                                            state.insert(k.clone(), out.clone());
                                        }
                                        Ok(("overlay", out))
                                    }
                                    Err(code) => Err((code.into(), "failed")),
                                },
                                Err(code) => Err((code.into(), "failed")),
                            }
                        }
                    }
                    _ => Err(("E_WORKFLOW_STEP_INVALID".into(), "failed")),
                },
                "ai" | "bot_turn" if has_model => {
                    let handed = handed_input(step, &state);
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    match model.invoke(idx, step, handed, remaining, None) {
                        Ok((output, session, cap)) => {
                            model_steps += 1;
                            model_cap = Some(cap);
                            if let Some(key) = &out_key {
                                let value = if kind == "ai" {
                                    json!({"output": output})
                                } else {
                                    output.clone()
                                };
                                state.insert(key.clone(), value);
                            }
                            Ok((
                                "real",
                                json!({
                                    "output": output,
                                    "sessionId": session
                                }),
                            ))
                        }
                        Err(code) => Err((code.into(), model_failure_status(code))),
                    }
                }
                "ai" | "review" | "ask_owner" => {
                    if matches!(kind.as_str(), "ask_owner" | "review") {
                        approval_seen = true;
                    }
                    let stub = input
                        .stubs
                        .get(name.as_str())
                        .or_else(|| out_key.as_deref().and_then(|k| input.stubs.get(k)))
                        .cloned()
                        .unwrap_or_else(
                            || json!({ "text": format!("trial-stub:{name}"), "stub": true }),
                        );
                    let stub = if let Some(i) = paired_send(&steps, idx) {
                        send_approval = send_binding(&steps[i], i, &state);
                        json!({"approved":stub.get("approved").is_none_or(|v|v==true),"send":stub.get("send").cloned().or_else(||send_approval.clone())})
                    } else {
                        stub
                    };
                    if let Some(k) = &out_key {
                        state.insert(k.clone(), stub);
                    }
                    Ok(("assumed", json!({ "assumed": true, "modelCalls": 0 })))
                }
                "effect_send" if restricted => Err(("E_POLICY_ASK_CEILING".into(), "blocked")),
                "effect_send" => {
                    if let Some(body) = send_approval
                        .take()
                        .and_then(|v| approved_send_body(&v, step, idx, &state))
                    {
                        overlay.record_simulated_effect(
                            jstr(step, "effectKind"),
                            "simulated",
                            "redacted",
                            body.as_bytes(),
                            idx as i64,
                            unix_ms(),
                        );
                        let out = json!({"simulated":true,"dispatchable":false});
                        if let Some(k) = &out_key {
                            state.insert(k.clone(), out.clone());
                        }
                        Ok(("simulated", out))
                    } else {
                        Err(("E_SEND_REAPPROVAL_REQUIRED".into(), "blocked"))
                    }
                }
                "delegate_af" if restricted => Err(("E_POLICY_ASK_CEILING".into(), "blocked")),
                "delegate_af" => {
                    let repo = jstr(step, "repoId");
                    if delegate_scope.as_ref().is_some_and(|s| !s.contains(repo)) {
                        Err(("invariant_violation".into(), "failed"))
                    } else {
                        let task = jstr(step, "taskSummary");
                        overlay.record_simulated_effect(
                            "af.delegate",
                            "simulated",
                            repo,
                            task.as_bytes(),
                            idx as i64,
                            unix_ms(),
                        );
                        let out = json!({
                            "simulated": true,
                            "repoId": repo,
                            "dispatchable": false,
                        });
                        if let Some(k) = &out_key {
                            state.insert(k.clone(), out.clone());
                        }
                        Ok(("simulated", out))
                    }
                }
                _ => Err(("E_WORKFLOW_STEP_INVALID".into(), "failed")),
            }
        };

        let step_end = unix_ms();
        match exec_res {
            Ok((evidence_mode, mut output_json)) => {
                if kind != "parallel" && step_taints_model_output(step, &steps) {
                    taint = 1;
                    ceiling = ceiling.min(model_cap.unwrap_or(1)).min(1);
                    if model_cap.is_some() {
                        output_json["taint"] = json!(taint);
                        output_json["authorityCeiling"] = json!(ceiling);
                    }
                }
                match evidence_mode {
                    "real" | "pure" => real_count += 1,
                    "overlay" => overlay_count += 1,
                    "assumed" => assumed_count += 1,
                    "simulated" => simulated_count += 1,
                    _ => {}
                }
                reached.record(req_tool, &kind, &name);
                executed.insert(idx);
                step_records.push(TrialStepWrite {
                    step_index: idx as i64,
                    step_kind: kind,
                    step_name: name,
                    evidence_mode: evidence_mode.into(),
                    status: "succeeded".into(),
                    input_sha256: input_sha,
                    output_json,
                    error_code: None,
                    started_at: step_start,
                    ended_at: step_end,
                });
                if let Some((from, to)) = skipped_range {
                    for (si, sk) in steps.iter().enumerate().take(to).skip(from) {
                        let sk_kind = jstr(sk, "kind").to_string();
                        let sk_name = jstr(sk, "stepName").to_string();
                        let sk_sha = compute_step_input_sha256(si, &sk_kind, sk, &state);
                        step_records.push(TrialStepWrite {
                            step_index: si as i64,
                            step_kind: sk_kind,
                            step_name: sk_name,
                            evidence_mode: "skipped".into(),
                            status: "skipped".into(),
                            input_sha256: sk_sha,
                            output_json: json!({ "skipped": true }),
                            error_code: None,
                            started_at: step_end,
                            ended_at: step_end,
                        });
                    }
                }
                if Instant::now() >= deadline {
                    failed_info = Some((
                        idx,
                        String::new(),
                        "timeout".into(),
                        "trial_timeout".into(),
                        "expired",
                    ));
                    break;
                }
                idx = next_idx;
            }
            Err((code, err_status)) => {
                step_records.push(TrialStepWrite {
                    step_index: idx as i64,
                    step_kind: kind.clone(),
                    step_name: name.clone(),
                    evidence_mode: "blocked".into(),
                    status: if err_status == "blocked" {
                        "blocked".into()
                    } else {
                        "failed".into()
                    },
                    input_sha256: input_sha,
                    output_json: if matches!(code.as_str(), links::ERROR | links::BLOCKED) {
                        json!({"status":"error","errorCode":code})
                    } else {
                        json!({ "errorCode": code })
                    },
                    error_code: Some(code.clone()),
                    started_at: step_start,
                    ended_at: step_end,
                });
                failed_info = Some((idx, name, kind, code, err_status));
                break;
            }
        }
    }

    if failed_info.is_none() {
        for target in &must_reach {
            if !reached.matches(target) {
                failed_info = Some((
                    steps.len().saturating_sub(1),
                    String::new(),
                    "fence".into(),
                    "invariant_violation".into(),
                    "failed",
                ));
                break;
            }
        }
    }
    if failed_info.is_none() && !protected_steps_ran(&steps, &input.locked_spec, &executed) {
        failed_info = Some((
            steps.len().saturating_sub(1),
            String::new(),
            "fence".into(),
            "invariant_violation".into(),
            "failed",
        ));
    }
    if failed_info.is_none()
        && let Err(code) = overlay.check_preserve_invariants(&preserve)
    {
        failed_info = Some((
            steps.len().saturating_sub(1),
            String::new(),
            "preserve".into(),
            code.into(),
            "failed",
        ));
    }

    let acceptance_arr: Vec<Value> = input
        .locked_spec
        .get("acceptance")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (acc_ok, needs_human, acceptance_results) = if failed_info.is_none() {
        evaluate_acceptance(&acceptance_arr, &state, &overlay, &reached)
    } else {
        (false, false, Vec::new())
    };
    if failed_info.is_none() && Instant::now() >= deadline {
        failed_info = Some((
            steps.len().saturating_sub(1),
            String::new(),
            "timeout".into(),
            "trial_timeout".into(),
            "expired",
        ));
    }

    let ended_at = unix_ms();
    let elapsed_ms = timer.elapsed().as_millis() as i64;
    let (final_status, attempt_status, reason_code, receipt_verdict, observation_json) =
        if let Some((fi, fname, fkind, code, st)) = failed_info {
            let obs = json!({
                "schema": 1,
                "attempt": 1,
                "failedStepIndex": fi,
                "failedStepName": fname,
                "stepKind": fkind,
                "errorCode": code,
            });
            (
                st.to_string(),
                "failed".to_string(),
                Some(code),
                None,
                Some(obs),
            )
        } else if !acc_ok {
            (
                "failed".to_string(),
                "failed".to_string(),
                Some("acceptance_failed".to_string()),
                None,
                Some(json!({
                    "schema": 1,
                    "attempt": 1,
                    "errorCode": "acceptance_failed",
                })),
            )
        } else if needs_human {
            (
                "needs_human_review".to_string(),
                "passed".to_string(),
                Some("human_judgement_required".to_string()),
                None,
                None,
            )
        } else {
            (
                "passed".to_string(),
                "passed".to_string(),
                None,
                Some(
                    if model_steps > 0 {
                        "passed_with_simulation"
                    } else {
                        "passed_wiring_only"
                    }
                    .to_string(),
                ),
                None,
            )
        };

    let not_reached = steps.len().saturating_sub(step_records.len()) as i64;
    let evidence_counts = json!({
        "real": real_count,
        "taint":taint,
        "authorityCeiling":ceiling,
        "overlay": overlay_count,
        "assumed": assumed_count,
        "simulated": simulated_count,
        "notReached": not_reached,
    });

    TrialRunOutput {
        final_status,
        attempt_status,
        reason_code,
        behavior_sha256,
        step_records,
        virtual_effects: overlay.into_effects(),
        acceptance_results: Value::Array(acceptance_results),
        evidence_counts,
        observation_json,
        elapsed_ms,
        receipt_verdict,
        started_at,
        ended_at,
    }
}
