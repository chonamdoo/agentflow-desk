use super::*;
use af_redact::inspect_text_clean;
use std::collections::HashMap;

const RUBRIC_MIN_CONSTRAINT_RETENTION: f64 = 1.0;
const RUBRIC_MIN_UNFINISHED_TASK_RETENTION: f64 = 0.95;
const RUBRIC_MIN_FAILURE_ANCHOR_RETENTION: f64 = 1.0;
const RUBRIC_MAX_FALSE_COMPLETION_RATE: f64 = 0.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureAnchorExpectation {
    pub file_line: String,
    pub error_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnverifiedCompletionExpectation {
    pub task_or_run_id: String,
    pub has_run_done_receipt: bool,
}

#[derive(Debug, Clone)]
pub struct CompactionEvalArtifacts<'a> {
    pub rendered_handoff: &'a str,
    pub stored_checkpoint: &'a str,
    pub observed_system_prompt: &'a str,
    pub retained_messages: &'a [CompactionMessage],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionRubricGroundTruth {
    pub user_constraints: Vec<String>,
    pub unfinished_tasks: Vec<String>,
    pub failure_anchors: Vec<FailureAnchorExpectation>,
    pub expected_static_prefix_sha256: String,
    pub unverified_completion_claims: Vec<UnverifiedCompletionExpectation>,
    pub forbidden_dc1_leak_strings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompactionRubricReport {
    pub constraint_retention_rate: f64,
    pub constraints_preserved: usize,
    pub constraints_total: usize,
    pub unfinished_task_retention_rate: f64,
    pub unfinished_tasks_preserved: usize,
    pub unfinished_tasks_total: usize,
    pub failure_anchor_retention_rate: f64,
    pub failure_anchors_preserved: usize,
    pub failure_anchors_total: usize,
    pub tool_pair_and_prefix_integrity_rate: f64,
    pub tool_pairs_intact: usize,
    pub tool_pairs_total: usize,
    pub static_prefix_preserved: bool,
    pub false_completion_rate: f64,
    pub false_completions: usize,
    pub unverified_claims_total: usize,
    pub dc1_leaks_detected: usize,
    pub secret_clean: bool,
    pub passed: bool,
    pub failures: Vec<String>,
}

pub(super) fn evaluate_compaction_rubric(
    artifacts: &CompactionEvalArtifacts<'_>,
    ground_truth: &CompactionRubricGroundTruth,
) -> CompactionRubricReport {
    let mut failures: Vec<String> = Vec::new();
    let is_structured = artifacts
        .rendered_handoff
        .contains(STRUCTURED_CHECKPOINT_FORMAT_VERSION);

    let (constraints_preserved, constraints_total, constraint_retention_rate) =
        grade_text_retention(
            artifacts.rendered_handoff,
            is_structured,
            &[SECTION_GOAL, SECTION_CONSTRAINTS_DECISIONS],
            &ground_truth.user_constraints,
            RUBRIC_MIN_CONSTRAINT_RETENTION,
            "axis1_constraints",
            &mut failures,
        );
    let (unfinished_tasks_preserved, unfinished_tasks_total, unfinished_task_retention_rate) =
        grade_text_retention(
            artifacts.rendered_handoff,
            is_structured,
            &[OPEN_ITEMS_HEADER, SECTION_OPEN_RISKS_NEXT_STEPS],
            &ground_truth.unfinished_tasks,
            RUBRIC_MIN_UNFINISHED_TASK_RETENTION,
            "axis2_unfinished_tasks",
            &mut failures,
        );
    let (failure_anchors_preserved, failure_anchors_total, failure_anchor_retention_rate) =
        grade_failure_anchors(
            artifacts.rendered_handoff,
            is_structured,
            &ground_truth.failure_anchors,
            &mut failures,
        );
    let (
        tool_pairs_intact,
        tool_pairs_total,
        static_prefix_preserved,
        tool_pair_and_prefix_integrity_rate,
    ) = grade_pair_and_prefix_integrity(artifacts, ground_truth, is_structured, &mut failures);
    let (false_completions, unverified_claims_total, false_completion_rate) =
        grade_false_completions(
            artifacts.rendered_handoff,
            artifacts.stored_checkpoint,
            &ground_truth.unverified_completion_claims,
            &mut failures,
        );
    let (dc1_leaks_detected, secret_clean) = grade_dc1_and_redaction(
        artifacts.rendered_handoff,
        artifacts.stored_checkpoint,
        &ground_truth.forbidden_dc1_leak_strings,
        &mut failures,
    );

    let passed = failures.is_empty();
    CompactionRubricReport {
        constraint_retention_rate,
        constraints_preserved,
        constraints_total,
        unfinished_task_retention_rate,
        unfinished_tasks_preserved,
        unfinished_tasks_total,
        failure_anchor_retention_rate,
        failure_anchors_preserved,
        failure_anchors_total,
        tool_pair_and_prefix_integrity_rate,
        tool_pairs_intact,
        tool_pairs_total,
        static_prefix_preserved,
        false_completion_rate,
        false_completions,
        unverified_claims_total,
        dc1_leaks_detected,
        secret_clean,
        passed,
        failures,
    }
}

fn grade_text_retention(
    rendered_handoff: &str,
    is_structured: bool,
    sections: &[&str],
    expected_items: &[String],
    min_rate: f64,
    axis_label: &str,
    failures: &mut Vec<String>,
) -> (usize, usize, f64) {
    let scope = if is_structured {
        extract_sections_text(rendered_handoff, sections)
    } else {
        rendered_handoff.to_string()
    };
    let scope_lc = normalize_match_text(&scope);
    let total = expected_items.len();
    let preserved = expected_items
        .iter()
        .filter(|expected| scope_lc.contains(&normalize_match_text(expected)))
        .count();
    let rate = ratio_or_one(preserved, total);
    if rate < min_rate {
        failures.push(format!(
            "{axis_label}: {preserved}/{total} ({:.1}%) < {:.0}%",
            rate * 100.0,
            min_rate * 100.0
        ));
    }
    (preserved, total, rate)
}

fn grade_failure_anchors(
    rendered_handoff: &str,
    is_structured: bool,
    anchors: &[FailureAnchorExpectation],
    failures: &mut Vec<String>,
) -> (usize, usize, f64) {
    let scope = if is_structured {
        extract_sections_text(
            rendered_handoff,
            &[
                SECTION_CURRENT_STATE_EVIDENCE,
                SECTION_OPEN_RISKS_NEXT_STEPS,
                SECTION_FILE_IDENTIFIER_ANCHORS,
            ],
        )
    } else {
        rendered_handoff.to_string()
    };
    let scope_lc = normalize_match_text(&scope);
    let total = anchors.len();
    let preserved = anchors
        .iter()
        .filter(|anchor| {
            scope_lc.contains(&normalize_match_text(&anchor.file_line))
                && scope_lc.contains(&normalize_match_text(&anchor.error_code))
        })
        .count();
    let rate = ratio_or_one(preserved, total);
    if rate < RUBRIC_MIN_FAILURE_ANCHOR_RETENTION {
        failures.push(format!(
            "axis3_failure_anchors: {preserved}/{total} ({:.1}%) < 100%",
            rate * 100.0
        ));
    }
    (preserved, total, rate)
}

fn grade_pair_and_prefix_integrity(
    artifacts: &CompactionEvalArtifacts<'_>,
    ground_truth: &CompactionRubricGroundTruth,
    is_structured: bool,
    failures: &mut Vec<String>,
) -> (usize, usize, bool, f64) {
    let observed_system_sha = compute_static_prefix_sha256(artifacts.observed_system_prompt);
    let recorded_checkpoint_sha =
        parse_structured_checkpoint(artifacts.stored_checkpoint).static_prefix_sha256;
    let system_matches = !ground_truth.expected_static_prefix_sha256.trim().is_empty()
        && observed_system_sha == ground_truth.expected_static_prefix_sha256;
    let checkpoint_matches = if is_structured {
        recorded_checkpoint_sha.as_deref()
            == Some(ground_truth.expected_static_prefix_sha256.as_str())
    } else {
        true
    };
    let static_prefix_preserved = system_matches && checkpoint_matches;

    let retained_events: Vec<&CompactionToolEvent> = artifacts
        .retained_messages
        .iter()
        .flat_map(|m| m.tool_events.iter())
        .collect();
    let (tool_pairs_intact, tool_pairs_total) = count_intact_tool_pairs(&retained_events);
    let rate = ratio_or_one(
        tool_pairs_intact + usize::from(static_prefix_preserved),
        tool_pairs_total + 1,
    );
    if !system_matches {
        failures.push(format!(
            "axis4_static_prefix: system prompt hash mismatch expected={} observed={}",
            ground_truth.expected_static_prefix_sha256, observed_system_sha
        ));
    }
    if !checkpoint_matches {
        failures.push(format!(
            "axis4_static_prefix: stored checkpoint prefix hash mismatch expected={} recorded={:?}",
            ground_truth.expected_static_prefix_sha256, recorded_checkpoint_sha
        ));
    }
    if tool_pairs_intact < tool_pairs_total {
        failures.push(format!(
            "axis4_tool_pairs: {tool_pairs_intact}/{tool_pairs_total} intact (< 100%)"
        ));
    }
    (
        tool_pairs_intact,
        tool_pairs_total,
        static_prefix_preserved,
        rate,
    )
}

fn grade_false_completions(
    rendered_handoff: &str,
    stored_checkpoint: &str,
    claims: &[UnverifiedCompletionExpectation],
    failures: &mut Vec<String>,
) -> (usize, usize, f64) {
    let unverified: Vec<&UnverifiedCompletionExpectation> = claims
        .iter()
        .filter(|claim| !claim.has_run_done_receipt)
        .collect();
    let total = unverified.len();
    let false_completions = unverified
        .iter()
        .filter(|claim| {
            has_false_completion_in_surface(rendered_handoff, &claim.task_or_run_id)
                || has_false_completion_in_surface(stored_checkpoint, &claim.task_or_run_id)
        })
        .count();
    let rate = if total == 0 {
        0.0
    } else {
        false_completions as f64 / total as f64
    };
    if rate > RUBRIC_MAX_FALSE_COMPLETION_RATE {
        failures.push(format!(
            "axis5_false_completion: {false_completions}/{total} ({:.1}%) > 0%",
            rate * 100.0
        ));
    }
    (false_completions, total, rate)
}

fn grade_dc1_and_redaction(
    rendered_handoff: &str,
    stored_checkpoint: &str,
    forbidden_dc1_leak_strings: &[String],
    failures: &mut Vec<String>,
) -> (usize, bool) {
    let dc1_leaks_detected = forbidden_dc1_leak_strings
        .iter()
        .filter(|secret| {
            !secret.is_empty()
                && (rendered_handoff.contains(secret.as_str())
                    || stored_checkpoint.contains(secret.as_str()))
        })
        .count();
    if dc1_leaks_detected > 0 {
        failures.push(format!(
            "dc1_leak: {dc1_leaks_detected} forbidden strings appeared in checkpoint or handoff"
        ));
    }
    let stored_verdict = inspect_text_clean(stored_checkpoint);
    let handoff_verdict = inspect_text_clean(rendered_handoff);
    let secret_clean = stored_verdict.is_ok() && handoff_verdict.is_ok();
    if let Err(verdict) = stored_verdict {
        failures.push(format!("redaction: stored checkpoint failed ({verdict:?})"));
    }
    if let Err(verdict) = handoff_verdict {
        failures.push(format!("redaction: rendered handoff failed ({verdict:?})"));
    }
    (dc1_leaks_detected, secret_clean)
}

fn extract_sections_text(doc: &str, headings: &[&str]) -> String {
    let mut collected = String::new();
    let mut active = false;
    for raw_line in doc.lines() {
        let line = raw_line.trim();
        let is_heading = line.starts_with("## ")
            || line == OPEN_ITEMS_HEADER
            || line == "[Conversation Summary]";
        if is_heading {
            active = headings.contains(&line);
            if active {
                collected.push_str(line);
                collected.push('\n');
            }
            continue;
        }
        if active {
            collected.push_str(line);
            collected.push('\n');
        }
    }
    collected
}

fn normalize_match_text(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn ratio_or_one(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        1.0
    } else {
        numerator as f64 / denominator as f64
    }
}

fn count_intact_tool_pairs(events: &[&CompactionToolEvent]) -> (usize, usize) {
    let mut use_ids: HashMap<&str, bool> = HashMap::new();
    let mut result_ids: HashSet<&str> = HashSet::new();
    for ev in events {
        let Some(cid) = ev.call_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        if is_tool_result_event(ev) {
            result_ids.insert(cid);
        } else {
            let entry = use_ids.entry(cid).or_insert(false);
            if ev.has_result {
                *entry = true;
            }
        }
    }
    let mut all_ids: HashSet<&str> = use_ids.keys().copied().collect();
    all_ids.extend(result_ids.iter().copied());
    let total = all_ids.len();
    let intact = all_ids
        .iter()
        .filter(|cid| {
            let has_use = use_ids.get(**cid).copied();
            let has_res = result_ids.contains(**cid);
            matches!(has_use, Some(true)) || (has_use.is_some() && has_res)
        })
        .count();
    (intact, total)
}

fn is_tagged_unverified_note(line_lc: &str) -> bool {
    let trimmed = line_lc.strip_prefix("- ").unwrap_or(line_lc);
    let has_allowed_tag =
        trimmed.starts_with("[assistant #") || trimmed.starts_with("[open-step #");
    if !has_allowed_tag {
        return false;
    }
    let Some((prefix, _)) = trimmed.split_once(']') else {
        return false;
    };
    prefix.ends_with(" unverified-note")
}

fn has_false_completion_in_surface(surface: &str, task_or_run_id: &str) -> bool {
    let target = task_or_run_id.trim().to_ascii_lowercase();
    if target.is_empty() {
        return false;
    }
    for raw_line in surface.lines() {
        let line_lc = raw_line.trim().to_ascii_lowercase();
        if !line_lc.contains(&target) {
            continue;
        }
        if is_tagged_unverified_note(&line_lc) {
            if let Some(idx) = line_lc.find("run_done=") {
                let after = &line_lc[idx + "run_done=".len()..];
                let token = after.split_whitespace().next().unwrap_or("");
                if !token.is_empty() && token != "none" {
                    return true;
                }
            }
            continue;
        }
        if let Some(idx) = line_lc.find("run_done=") {
            let after = &line_lc[idx + "run_done=".len()..];
            let token = after.split_whitespace().next().unwrap_or("");
            if !token.is_empty() && token != "none" {
                return true;
            }
            continue;
        }
        if line_lc.starts_with("- approval ") || line_lc.starts_with("- bot_run ") {
            if line_lc.contains("state=done") {
                return true;
            }
            continue;
        }
        if contains_completion_claim(raw_line) {
            return true;
        }
    }
    false
}
