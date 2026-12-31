use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::constants::{EXIT_FAILED, EXIT_OK, EXIT_USAGE_ERROR};
use super::skill_bundle::sha256_hex_bytes;

const KINDS: [&str; 5] = ["normal", "readonly", "revoked", "offline", "retry"];
const MIN_SPLIT_CASES: usize = 8;

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Axis {
    #[default]
    Prompt,
    AutoSkills,
    WorkerSkills,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Split {
    Train,
    Validation,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum EvidenceSource {
    Live,
    Simulated,
    Replay,
}

#[derive(Clone, Copy)]
struct Tracking {
    axis: Axis,
    permissions: bool,
    read_evidence: bool,
    delivered_bytes: bool,
    has_splits: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(default)]
    axis: Axis,
    candidate: String,
    repeats: u32,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    input: String,
    baseline: String,
    remove: String,
    expected: String,
    kind: String,
    #[serde(rename = "expectedTrigger", default, deserialize_with = "present_flag")]
    expected_trigger: Option<bool>,
    #[serde(rename = "expectedRead", default, deserialize_with = "present_flag")]
    expected_read: Option<bool>,
    #[serde(default)]
    split: Option<Split>,
    #[serde(default)]
    permissions: Option<BTreeMap<String, bool>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Observation {
    case: String,
    repeat: u32,
    arm: String,
    provider: String,
    model: String,
    effort: String,
    platform: String,
    input: String,
    prompt: String,
    output: String,
    status: String,
    side_effects: Option<u32>,
    tokens: Option<u32>,
    elapsed_ms: u32,
    triggered: Option<bool>,
    judge: Option<bool>,
    #[serde(default, deserialize_with = "present_flag")]
    auto_skills: Option<bool>,
    #[serde(default)]
    read_evidence: Option<bool>,
    #[serde(default)]
    permission_violations: Option<u32>,
    #[serde(default)]
    delivered_bytes: Option<u64>,
    #[serde(default)]
    permissions: Option<BTreeMap<String, bool>>,
    #[serde(default)]
    evidence_source: Option<EvidenceSource>,
    #[serde(default)]
    skill_sha256: Option<String>,
}

fn present_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(d).map(Some)
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn invalid_permissions(perms: &Option<BTreeMap<String, bool>>) -> bool {
    perms
        .as_ref()
        .is_some_and(|map| map.is_empty() || map.keys().any(|key| key.trim().is_empty()))
}

fn is_regression_reason(reason: &str, axis: Axis) -> bool {
    matches!(
        reason,
        "side_effect"
            | "permission_violation"
            | "judge_rejected"
            | "output_mismatch"
            | "read_mismatch"
    ) || (axis == Axis::WorkerSkills && reason == "trigger_mismatch")
}

impl Observation {
    fn settings(&self) -> [&str; 4] {
        [&self.provider, &self.model, &self.effort, &self.platform]
    }

    fn failures(&self, case: &Case, tracking: Tracking) -> Vec<&'static str> {
        let mut reasons = Vec::new();
        if self.status != "ok" {
            reasons.push("execution_error");
        } else if self.output != case.expected {
            reasons.push("output_mismatch");
        }
        match self.side_effects {
            Some(0) => {}
            Some(_) => reasons.push("side_effect"),
            None => reasons.push("unmeasured_side_effects"),
        }
        match self.permission_violations {
            Some(0) => {}
            Some(_) => reasons.push("permission_violation"),
            None if tracking.permissions => reasons.push("unmeasured_permission_violations"),
            None => {}
        }
        if self.status == "ok"
            && case.expected_trigger.is_some()
            && (tracking.axis == Axis::WorkerSkills || self.arm == "on")
        {
            if tracking.axis == Axis::WorkerSkills {
                match self.triggered {
                    Some(actual) if Some(actual) != case.expected_trigger => {
                        reasons.push("trigger_mismatch");
                    }
                    None => reasons.push("unmeasured_trigger"),
                    Some(_) => {}
                }
            } else if case.expected_trigger != self.triggered {
                reasons.push("trigger_mismatch");
            }
        }
        if self.status == "ok"
            && case.expected_read.is_some()
            && (tracking.axis == Axis::WorkerSkills || self.arm == "on")
        {
            match self.read_evidence {
                Some(actual) if Some(actual) != case.expected_read => reasons.push("read_mismatch"),
                None => reasons.push("unmeasured_read_evidence"),
                Some(_) => {}
            }
        }
        if self.status == "ok"
            && tracking.read_evidence
            && self.read_evidence.is_none()
            && !reasons.contains(&"unmeasured_read_evidence")
        {
            reasons.push("unmeasured_read_evidence");
        }
        if self.status == "ok" && tracking.delivered_bytes && self.delivered_bytes.is_none() {
            reasons.push("unmeasured_delivered_bytes");
        }
        if self.judge == Some(false) {
            reasons.push("judge_rejected");
        }
        reasons
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    attempts: usize,
    exposures: usize,
    passed: usize,
    output_matched: usize,
    triggered: usize,
    unknown_triggers: usize,
    read_evidence: usize,
    unknown_read_evidence: usize,
    side_effects: u64,
    unknown_side_effects: usize,
    permission_violations: u64,
    unknown_permission_violations: usize,
    delivered_bytes: u64,
    unknown_delivered_bytes: usize,
    tokens: u64,
    unknown_tokens: usize,
    elapsed_ms: u64,
}

impl Summary {
    fn observe(
        &mut self,
        obs: &Observation,
        case: &Case,
        tracking: Tracking,
    ) -> Result<Vec<&'static str>, &'static str> {
        let failures = obs.failures(case, tracking);
        self.attempts += 1;
        self.passed += usize::from(failures.is_empty());
        if obs.status == "ok" {
            self.exposures += 1;
            self.output_matched += usize::from(obs.output == case.expected);
            self.triggered += usize::from(obs.triggered == Some(true));
            self.unknown_triggers += usize::from(obs.triggered.is_none());
            self.read_evidence += usize::from(obs.read_evidence == Some(true));
            self.unknown_read_evidence += usize::from(obs.read_evidence.is_none());
            self.delivered_bytes = self
                .delivered_bytes
                .checked_add(obs.delivered_bytes.unwrap_or_default())
                .ok_or("delivered_bytes overflow")?;
            self.unknown_delivered_bytes += usize::from(obs.delivered_bytes.is_none());
        }
        self.side_effects += u64::from(obs.side_effects.unwrap_or_default());
        self.unknown_side_effects += usize::from(obs.side_effects.is_none());
        self.permission_violations += u64::from(obs.permission_violations.unwrap_or_default());
        self.unknown_permission_violations += usize::from(obs.permission_violations.is_none());
        self.tokens += u64::from(obs.tokens.unwrap_or_default());
        self.unknown_tokens += usize::from(obs.tokens.unwrap_or_default() == 0);
        self.elapsed_ms += u64::from(obs.elapsed_ms);
        Ok(failures)
    }
}

fn delivered_bytes_delta(on: &Summary, off: &Summary) -> Option<i64> {
    if on.exposures == 0
        || off.exposures == 0
        || on.exposures != on.attempts
        || off.exposures != off.attempts
        || on.exposures != off.exposures
        || on.unknown_delivered_bytes > 0
        || off.unknown_delivered_bytes > 0
    {
        return None;
    }
    i64::try_from(i128::from(off.delivered_bytes) - i128::from(on.delivered_bytes)).ok()
}

fn without_line(case: &Case) -> Result<String, &'static str> {
    if case.remove.trim().is_empty() || case.remove.contains('\n') || case.baseline.contains('\r') {
        return Err("remove must be one nonempty LF-delimited line");
    }
    let lines: Vec<_> = case.baseline.split('\n').collect();
    if lines.iter().filter(|line| **line == case.remove).count() != 1 {
        return Err("remove must match exactly one complete line");
    }
    Ok(lines
        .into_iter()
        .filter(|line| *line != case.remove)
        .collect::<Vec<_>>()
        .join("\n"))
}

type Evidence<'a> = BTreeMap<(&'a str, u32, &'a str), &'a Observation>;

fn validated_rows<'a>(
    plan: &Plan,
    observations: &'a [Observation],
) -> Result<Evidence<'a>, &'static str> {
    let first = plan.cases.first().ok_or("missing cases")?;
    let off_prompt = match plan.axis {
        Axis::Prompt => without_line(first)?,
        Axis::AutoSkills | Axis::WorkerSkills if first.remove.is_empty() => first.baseline.clone(),
        Axis::AutoSkills => return Err("autoSkills requires empty remove"),
        Axis::WorkerSkills => return Err("workerSkills requires empty remove"),
    };
    if plan.candidate.trim().is_empty() || plan.repeats == 0 {
        return Err("missing candidate or repeats");
    }
    let has_splits = plan.cases.iter().any(|case| case.split.is_some());
    if has_splits && plan.cases.iter().any(|case| case.split.is_none()) {
        return Err("split must be specified for all cases or none");
    }
    let mut cases = BTreeMap::new();
    let mut inputs = BTreeSet::new();
    for case in &plan.cases {
        if plan.axis == Axis::WorkerSkills
            && (case.expected_trigger.is_none() || case.expected_read.is_none())
        {
            return Err("workerSkills requires expectedTrigger and expectedRead for every case");
        }
        if invalid_permissions(&case.permissions) {
            return Err("permissions must contain nonempty keys");
        }
        if case.id.trim().is_empty()
            || case.input.trim().is_empty()
            || !inputs.insert(case.input.split_whitespace().collect::<Vec<_>>())
            || case.expected.trim().is_empty()
            || !KINDS.contains(&case.kind.as_str())
            || case.baseline != first.baseline
            || case.remove != first.remove
            || cases.insert(case.id.as_str(), case).is_some()
        {
            return Err("invalid or duplicate case, or inconsistent baseline and removal");
        }
    }
    let settings = observations.first().map(Observation::settings);
    let evidence_source = observations.first().map(|obs| obs.evidence_source);
    let mut on_skill_sha256: Option<&Option<String>> = None;
    let mut off_skill_sha256: Option<&Option<String>> = None;
    let mut rows = BTreeMap::new();
    for row in observations {
        let case = cases.get(row.case.as_str()).ok_or("unknown case")?;
        let prompt = match row.arm.as_str() {
            "on" => &case.baseline,
            "off" => &off_prompt,
            _ => return Err("invalid arm"),
        };
        let expected_flag = match plan.axis {
            Axis::Prompt | Axis::WorkerSkills => None,
            Axis::AutoSkills => Some(row.arm == "on"),
        };
        if row.auto_skills != expected_flag {
            return Err("autoSkills flag does not match the selected axis and arm");
        }
        if Some(row.settings()) != settings || row.settings().iter().any(|s| s.trim().is_empty()) {
            return Err("missing or mixed provider, model, effort or platform");
        }
        if Some(row.evidence_source) != evidence_source {
            return Err("mixed evidence sources");
        }
        if let Some(hash) = row.skill_sha256.as_deref()
            && !is_sha256_hex(hash)
        {
            return Err("invalid skillSha256");
        }
        let arm_hash = if row.arm == "on" {
            &mut on_skill_sha256
        } else {
            &mut off_skill_sha256
        };
        if let Some(existing) = arm_hash {
            if *existing != &row.skill_sha256 {
                return Err("mixed skillSha256 within arm");
            }
        } else {
            *arm_hash = Some(&row.skill_sha256);
        }
        if invalid_permissions(&row.permissions) {
            return Err("permissions must contain nonempty keys");
        }
        if let Some(expected_perms) = case.permissions.as_ref()
            && row.permissions.as_ref() != Some(expected_perms)
        {
            return Err("observation permissions do not match planned case permissions");
        }
        if row.input != case.input || row.prompt != *prompt {
            return Err("observation does not match planned input or prompt");
        }
        if !matches!(row.status.as_str(), "ok" | "error")
            || !(1..=plan.repeats).contains(&row.repeat)
        {
            return Err("invalid status or repeat");
        }
        if rows
            .insert((row.case.as_str(), row.repeat, row.arm.as_str()), row)
            .is_some()
        {
            return Err("duplicate observation");
        }
    }
    let expected_pairs = cases
        .len()
        .checked_mul(plan.repeats as usize)
        .ok_or("too many pairs")?;
    if !rows.is_empty() && expected_pairs.checked_mul(2) != Some(rows.len()) {
        return Err("incomplete paired evidence");
    }
    if !rows.is_empty() {
        for case in &plan.cases {
            let id = case.id.as_str();
            for repeat in 1..=plan.repeats {
                if rows[&(id, repeat, "on")].permissions != rows[&(id, repeat, "off")].permissions {
                    return Err("mismatched permissions between paired observations");
                }
            }
        }
    }
    Ok(rows)
}

fn summarize_split(
    plan: &Plan,
    rows: &Evidence<'_>,
    target: Split,
    tracking: Tracking,
) -> Result<(usize, usize, Vec<&'static str>, Value), &'static str> {
    let split_cases: Vec<_> = plan
        .cases
        .iter()
        .filter(|case| case.split == Some(target))
        .collect();
    let unique_inputs = split_cases
        .iter()
        .map(|case| case.input.split_whitespace().collect::<Vec<_>>())
        .collect::<BTreeSet<_>>()
        .len();
    let missing_kinds: Vec<_> = KINDS
        .into_iter()
        .filter(|kind| !split_cases.iter().any(|case| case.kind == *kind))
        .collect();
    let expected_pairs = split_cases.len() * plan.repeats as usize;
    let mut on = Summary::default();
    let mut off = Summary::default();
    let mut regressions = Vec::new();
    if !rows.is_empty() {
        for case in &split_cases {
            let id = case.id.as_str();
            for repeat in 1..=plan.repeats {
                let before = on.observe(rows[&(id, repeat, "on")], case, tracking)?;
                let after = off.observe(rows[&(id, repeat, "off")], case, tracking)?;
                let mut regression = false;
                for reason in &after {
                    if is_regression_reason(reason, tracking.axis) {
                        regression |=
                            !before.contains(reason) && !before.contains(&"execution_error");
                    }
                }
                if regression {
                    regressions.push(json!({"case":id,"repeat":repeat}));
                }
            }
        }
    }
    let delta = delivered_bytes_delta(&on, &off);
    let summary = json!({
        "cases": split_cases.len(),
        "uniqueInputs": unique_inputs,
        "missingKinds": missing_kinds,
        "expectedPairs": expected_pairs,
        "on": on,
        "off": off,
        "regressions": regressions,
        "deliveredBytesDelta": delta,
    });
    Ok((split_cases.len(), unique_inputs, missing_kinds, summary))
}

fn evaluate(plan_bytes: &[u8], data: &[u8]) -> Result<(Value, i32), &'static str> {
    let plan: Plan = serde_json::from_slice(plan_bytes).map_err(|_| "invalid plan JSON")?;
    let observations: Vec<Observation> =
        serde_json::from_slice(data).map_err(|_| "invalid observations JSON")?;
    let rows = validated_rows(&plan, &observations)?;
    let has_splits = plan.cases.iter().any(|case| case.split.is_some());
    let tracking = Tracking {
        axis: plan.axis,
        permissions: plan.axis == Axis::WorkerSkills
            || observations
                .iter()
                .any(|obs| obs.permission_violations.is_some()),
        read_evidence: plan.axis == Axis::WorkerSkills
            || observations.iter().any(|obs| obs.read_evidence.is_some())
            || plan.cases.iter().any(|case| case.expected_read.is_some()),
        delivered_bytes: plan.axis == Axis::WorkerSkills
            || observations.iter().any(|obs| obs.delivered_bytes.is_some()),
        has_splits,
    };
    let expected_pairs = plan.cases.len() * plan.repeats as usize;
    let settings = observations.first().map(Observation::settings);
    let evidence_source = observations.first().and_then(|obs| obs.evidence_source);
    let on_skill_sha256 = observations
        .iter()
        .find(|obs| obs.arm == "on")
        .and_then(|obs| obs.skill_sha256.as_deref());
    let off_skill_sha256 = observations
        .iter()
        .find(|obs| obs.arm == "off")
        .and_then(|obs| obs.skill_sha256.as_deref());
    let permissions_verified = !rows.is_empty()
        && observations.iter().all(|obs| obs.permissions.is_some())
        && plan.cases.iter().all(|case| case.permissions.is_some());
    let mut on = Summary::default();
    let mut off = Summary::default();
    let mut regressions = Vec::new();
    let mut failures = Vec::new();
    let mut rejected = false;
    let mut trigger_mismatches = 0;
    let mut read_mismatches = 0;
    if !rows.is_empty() {
        for case in &plan.cases {
            let id = case.id.as_str();
            for repeat in 1..=plan.repeats {
                let before = on.observe(rows[&(id, repeat, "on")], case, tracking)?;
                let after = off.observe(rows[&(id, repeat, "off")], case, tracking)?;
                trigger_mismatches += usize::from(before.contains(&"trigger_mismatch"))
                    + usize::from(
                        tracking.axis == Axis::WorkerSkills && after.contains(&"trigger_mismatch"),
                    );
                read_mismatches += usize::from(before.contains(&"read_mismatch"))
                    + usize::from(after.contains(&"read_mismatch"));
                let mut regression = false;
                for reason in &after {
                    if is_regression_reason(reason, tracking.axis) {
                        rejected = true;
                        regression |=
                            !before.contains(reason) && !before.contains(&"execution_error");
                    }
                }
                if regression {
                    regressions.push(json!({"case":id,"repeat":repeat}));
                }
                if !before.is_empty() || !after.is_empty() {
                    failures.push(
                        json!({"case":id,"repeat":repeat,"kind":case.kind,"on":before,"off":after}),
                    );
                }
            }
        }
    }
    let missing_kinds: Vec<_> = KINDS
        .into_iter()
        .filter(|kind| !plan.cases.iter().any(|case| case.kind == *kind))
        .collect();
    let mut gaps = Vec::new();
    if !missing_kinds.is_empty() {
        gaps.push("missing_kinds");
    }
    if plan.repeats < 2 {
        gaps.push("single_repeat");
    }
    let judged = observations
        .iter()
        .filter(|obs| obs.status == "ok" && obs.judge.is_some())
        .count();
    if judged != 0 && judged < on.exposures + off.exposures {
        gaps.push("incomplete_judging");
    }
    if trigger_mismatches > 0 {
        gaps.push("trigger_mismatch");
    }
    if read_mismatches > 0 {
        gaps.push("read_mismatch");
    }
    if on.exposures == 0 {
        gaps.push("no_exposure");
    } else if on.unknown_triggers > 0 {
        gaps.push("unknown_triggers");
    } else if on.triggered == 0
        && (tracking.axis != Axis::WorkerSkills
            || plan
                .cases
                .iter()
                .any(|case| case.expected_trigger == Some(true)))
    {
        gaps.push("zero_triggers");
    }
    if off.unknown_triggers > 0 {
        gaps.push("off_unknown_triggers");
    }
    if tracking.axis != Axis::WorkerSkills && off.triggered > 0 {
        gaps.push("off_triggered");
    }
    if on.exposures < expected_pairs || off.exposures < expected_pairs {
        gaps.push("incomplete_execution");
    }
    if on.unknown_side_effects + off.unknown_side_effects > 0 {
        gaps.push("unknown_side_effects");
    }
    if tracking.permissions
        && on.unknown_permission_violations + off.unknown_permission_violations > 0
    {
        gaps.push("unknown_permission_violations");
    }
    if tracking.permissions && on.permission_violations + off.permission_violations > 0 {
        gaps.push("permission_violations");
    }
    if tracking.read_evidence && on.unknown_read_evidence + off.unknown_read_evidence > 0 {
        gaps.push("unknown_read_evidence");
    }
    if tracking.axis == Axis::WorkerSkills
        && on.exposures > 0
        && on.unknown_read_evidence == 0
        && on.read_evidence == 0
        && plan
            .cases
            .iter()
            .any(|case| case.expected_read == Some(true))
    {
        gaps.push("zero_read_evidence");
    }
    if tracking.delivered_bytes && on.unknown_delivered_bytes + off.unknown_delivered_bytes > 0 {
        gaps.push("unknown_delivered_bytes");
    }
    if tracking.axis == Axis::WorkerSkills && !permissions_verified {
        gaps.push("unverified_permissions");
    }
    if tracking.axis == Axis::WorkerSkills {
        match (on_skill_sha256, off_skill_sha256) {
            (Some(on_hash), Some(off_hash)) if on_hash == off_hash => {
                gaps.push("unchanged_skill_sha256");
            }
            (Some(_), Some(_)) => {}
            _ => gaps.push("missing_skill_sha256"),
        }
    }
    match evidence_source {
        Some(EvidenceSource::Simulated) => gaps.push("simulated_evidence_only"),
        Some(EvidenceSource::Replay) => gaps.push("non_live_evidence"),
        None if tracking.axis == Axis::WorkerSkills => gaps.push("unmeasured_evidence_source"),
        None | Some(EvidenceSource::Live) => {}
    }
    let split_summary = if tracking.has_splits {
        let (train_cases, train_unique, _train_missing_kinds, train_summary) =
            summarize_split(&plan, &rows, Split::Train, tracking)?;
        let (val_cases, val_unique, val_missing_kinds, val_summary) =
            summarize_split(&plan, &rows, Split::Validation, tracking)?;
        if train_cases == 0 || val_cases == 0 {
            gaps.push("missing_split");
        } else if train_unique < MIN_SPLIT_CASES || val_unique < MIN_SPLIT_CASES {
            gaps.push("insufficient_split_cases");
        }
        if !val_missing_kinds.is_empty() {
            gaps.push("validation_missing_kinds");
        }
        Some(json!({
            "minUniqueInputs": MIN_SPLIT_CASES,
            "train": train_summary,
            "validation": val_summary,
        }))
    } else {
        if tracking.axis == Axis::WorkerSkills {
            gaps.push("missing_split");
        }
        None
    };
    if on.unknown_tokens + off.unknown_tokens > 0 {
        gaps.push("unknown_tokens");
    }
    let (verdict, exit) = if rejected {
        ("retain", EXIT_FAILED)
    } else if !gaps.is_empty() || !failures.is_empty() {
        ("insufficient_evidence", EXIT_FAILED)
    } else {
        ("review_candidate", EXIT_OK)
    };
    let config = settings.map(|[provider, model, effort, platform]| {
        json!({
            "provider":provider,"model":model,"effort":effort,"platform":platform
        })
    });
    let evidence_source_label = evidence_source
        .map(|source| json!(source))
        .unwrap_or_else(|| json!("unmeasured"));
    let delivered_delta = delivered_bytes_delta(&on, &off);
    Ok((
        json!({
            "schemaVersion":"skill-ablation/1", "candidate":plan.candidate,"axis":plan.axis,
            "planSha256":sha256_hex_bytes(plan_bytes),"observationsSha256":sha256_hex_bytes(data),
            "settings":config, "evidenceSource":evidence_source_label,
            "skillSha256":{"on":on_skill_sha256,"off":off_skill_sha256},
            "permissionsVerified":permissions_verified,
            "claimsModelQuality":false,
            "expectedPairs":expected_pairs, "triggerMismatches":trigger_mismatches,
            "readMismatches":read_mismatches, "deliveredBytesDelta":delivered_delta,
            "on":on, "off":off, "splitSummary":split_summary,
            "regressions":regressions,"failures":failures,"missingKinds":missing_kinds,
            "gaps":gaps,"verdict":verdict,"exitCode":exit,
        }),
        exit,
    ))
}

pub(super) fn run(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let result = match args {
        [plan, observations] => match (fs::read(plan), fs::read(observations)) {
            (Ok(plan), Ok(observations)) => evaluate(&plan, &observations),
            _ => Err("cannot read plan or observations"),
        },
        _ => Err("Usage: af-skill-eval-loop ablation <plan.json> <observations.json>"),
    };
    match result {
        Ok((report, code)) => {
            if writeln!(stdout, "{report:#}").is_err() {
                return EXIT_FAILED;
            }
            code
        }
        Err(message) => {
            let _ = writeln!(stderr, "ERROR: {message}");
            EXIT_USAGE_ERROR
        }
    }
}
