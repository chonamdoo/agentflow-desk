use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::constants::{EXIT_FAILED, EXIT_OK, EXIT_USAGE_ERROR};
use super::skill_bundle::sha256_hex_bytes;

const KINDS: [&str; 5] = ["normal", "readonly", "revoked", "offline", "retry"];

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Axis {
    #[default]
    Prompt,
    AutoSkills,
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
}

fn present_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(d).map(Some)
}

impl Observation {
    fn settings(&self) -> [&str; 4] {
        [&self.provider, &self.model, &self.effort, &self.platform]
    }

    fn failures(&self, case: &Case) -> Vec<&'static str> {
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
        if self.arm == "on"
            && self.status == "ok"
            && case.expected_trigger.is_some()
            && case.expected_trigger != self.triggered
        {
            reasons.push("trigger_mismatch");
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
    side_effects: u64,
    unknown_side_effects: usize,
    tokens: u64,
    unknown_tokens: usize,
    elapsed_ms: u64,
}

impl Summary {
    fn observe(&mut self, obs: &Observation, case: &Case) -> Vec<&'static str> {
        let failures = obs.failures(case);
        self.attempts += 1;
        self.passed += usize::from(failures.is_empty());
        if obs.status == "ok" {
            self.exposures += 1;
            self.output_matched += usize::from(obs.output == case.expected);
            self.triggered += usize::from(obs.triggered == Some(true));
            self.unknown_triggers += usize::from(obs.triggered.is_none());
        }
        self.side_effects += u64::from(obs.side_effects.unwrap_or_default());
        self.unknown_side_effects += usize::from(obs.side_effects.is_none());
        self.tokens += u64::from(obs.tokens.unwrap_or_default());
        self.unknown_tokens += usize::from(obs.tokens.unwrap_or_default() == 0);
        self.elapsed_ms += u64::from(obs.elapsed_ms);
        failures
    }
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
        Axis::AutoSkills if first.remove.is_empty() => first.baseline.clone(),
        Axis::AutoSkills => return Err("autoSkills requires empty remove"),
    };
    if plan.candidate.trim().is_empty() || plan.repeats == 0 {
        return Err("missing candidate or repeats");
    }
    let mut cases = BTreeMap::new();
    let mut inputs = BTreeSet::new();
    for case in &plan.cases {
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
    let mut rows = BTreeMap::new();
    for row in observations {
        let case = cases.get(row.case.as_str()).ok_or("unknown case")?;
        let prompt = match row.arm.as_str() {
            "on" => &case.baseline,
            "off" => &off_prompt,
            _ => return Err("invalid arm"),
        };
        let expected_flag = match plan.axis {
            Axis::Prompt => None,
            Axis::AutoSkills => Some(row.arm == "on"),
        };
        if row.auto_skills != expected_flag {
            return Err("autoSkills flag does not match the selected axis and arm");
        }
        if Some(row.settings()) != settings || row.settings().iter().any(|s| s.trim().is_empty()) {
            return Err("missing or mixed provider, model, effort or platform");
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
    Ok(rows)
}

fn evaluate(plan_bytes: &[u8], data: &[u8]) -> Result<(Value, i32), &'static str> {
    let plan: Plan = serde_json::from_slice(plan_bytes).map_err(|_| "invalid plan JSON")?;
    let observations: Vec<Observation> =
        serde_json::from_slice(data).map_err(|_| "invalid observations JSON")?;
    let rows = validated_rows(&plan, &observations)?;
    let expected_pairs = plan.cases.len() * plan.repeats as usize;
    let settings = observations.first().map(Observation::settings);
    let mut on = Summary::default();
    let mut off = Summary::default();
    let mut regressions = Vec::new();
    let mut failures = Vec::new();
    let mut rejected = false;
    let mut trigger_mismatches = 0;
    if !rows.is_empty() {
        for case in &plan.cases {
            let id = case.id.as_str();
            for repeat in 1..=plan.repeats {
                let before = on.observe(rows[&(id, repeat, "on")], case);
                let after = off.observe(rows[&(id, repeat, "off")], case);
                trigger_mismatches += usize::from(before.contains(&"trigger_mismatch"));
                let mut regression = false;
                for reason in &after {
                    if matches!(
                        *reason,
                        "side_effect" | "judge_rejected" | "output_mismatch"
                    ) {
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
    if on.exposures == 0 {
        gaps.push("no_exposure");
    } else if on.unknown_triggers > 0 {
        gaps.push("unknown_triggers");
    } else if on.triggered == 0 {
        gaps.push("zero_triggers");
    }
    if off.unknown_triggers > 0 {
        gaps.push("off_unknown_triggers");
    }
    if off.triggered > 0 {
        gaps.push("off_triggered");
    }
    if on.exposures < expected_pairs || off.exposures < expected_pairs {
        gaps.push("incomplete_execution");
    }
    if on.unknown_side_effects + off.unknown_side_effects > 0 {
        gaps.push("unknown_side_effects");
    }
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
    Ok((
        json!({
            "schemaVersion":"skill-ablation/1", "candidate":plan.candidate,"axis":plan.axis,
            "planSha256":sha256_hex_bytes(plan_bytes),"observationsSha256":sha256_hex_bytes(data),
            "settings":config, "expectedPairs":expected_pairs, "triggerMismatches":trigger_mismatches, "on":on, "off":off,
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
