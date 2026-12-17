use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const DEFAULT_MIN_COMPARABLE_RUNS: u64 = 1;
const DEFAULT_MIN_SUSTAINED_DONE_RUNS: u64 = 5;
const MAX_RETRO_JSON_BYTES: usize = 2 * 1024 * 1024;
const FORBIDDEN_JSON_KEYS: &[&str] = &["__proto__", "constructor", "prototype"];

const CLASS_A_SURFACES: &[&str] = &[
    "state",
    "permission",
    "permissions",
    "auth",
    "security",
    "safety",
    "invariant",
    "invariants",
    "ledger",
    "estop",
    "vault",
    "approval",
    "approvals",
    "boundary",
    "sandbox",
    "acl",
];

const EXPLICIT_CLASS_J_SURFACES: &[&str] = &[
    "gate_list",
    "gates",
    "reviewer",
    "test_paths",
    "review_node_input",
    "review_input",
    "verify_gate",
    "judge",
    "verifier",
];

const EXPLICIT_CLASS_B_SURFACES: &[&str] = &[
    "skills",
    "skill",
    "prompt_aid",
    "workflow_aid",
    "capability_aid",
    "experience",
    "lesson",
    "guidance",
];

const GATE_FIRST_CATEGORIES: &[&str] = &["verify", "review", "cost", "reliability"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetroProposalError {
    pub code: &'static str,
    pub message: String,
}

impl RetroProposalError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroRecommendation {
    pub code: String,
    pub severity: String,
    pub category: String,
    #[serde(rename = "targetSurface", default)]
    pub target_surface: Option<String>,
    pub evidence: String,
    pub action: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroRunSummary {
    pub run: String,
    #[serde(default)]
    pub composition: Option<String>,
    #[serde(default)]
    pub model_observed: Option<String>,
    #[serde(default)]
    pub models_observed: Option<Vec<String>>,
    pub status: String,
    pub verify_total: u64,
    pub verify_failed: u64,
    pub verify_error: u64,
    pub verify_unavailable: u64,
    pub verify_incomplete: u64,
    pub verify_invalid: u64,
    pub verify_flaky: u64,
    pub review_request_changes: u64,
    pub rework_renders: u64,
    pub calls: u64,
    pub known_usd: f64,
    pub usd_missing: u64,
    pub effort_drift_calls: u64,
    pub skill_reads: u64,
    pub duplicate_skill_reads: u64,
    pub budget_over_renders: u64,
    #[serde(default, alias = "sandboxFailure")]
    pub sandbox_failure: bool,
    #[serde(default, alias = "sandboxStatus")]
    pub sandbox_status: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroComparability {
    pub status: String,
    #[serde(default)]
    pub causal_claim: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroCohort {
    pub treatment_digest: String,
    #[serde(default)]
    pub environment: Option<Value>,
    #[serde(default, alias = "sandboxFailure")]
    pub sandbox_failure: bool,
    #[serde(default, alias = "sandboxFailures")]
    pub sandbox_failures: u64,
    pub runs_started: u64,
    pub done: u64,
    pub aborted: u64,
    pub active: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroObservations {
    pub confirmed_started_runs: u64,
    #[serde(default)]
    pub unreadable_runs: Option<u64>,
    #[serde(default, alias = "sandboxFailure")]
    pub sandbox_failure: bool,
    #[serde(default, alias = "sandboxFailures")]
    pub sandbox_failures: u64,
    pub comparability: AfRetroComparability,
    pub cohorts: Vec<AfRetroCohort>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroOutcomes {
    pub done: u64,
    pub aborted: u64,
    pub active: u64,
    pub blocked_events: u64,
    pub task_failures: u64,
    pub provider_errors: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroVerify {
    pub total: u64,
    pub green: u64,
    pub failed: u64,
    pub error: u64,
    pub unavailable: u64,
    pub incomplete: u64,
    pub invalid: u64,
    pub flaky: u64,
    pub contract_broken: u64,
    pub test_first: u64,
    #[serde(default)]
    pub failing_gates: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroCost {
    pub calls: u64,
    #[serde(default)]
    pub usd: Option<f64>,
    pub known_usd: f64,
    pub usd_missing: u64,
    pub effort_drift_calls: u64,
    pub effort_unknown_calls: u64,
    pub model_drift_calls: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroReview {
    pub total: u64,
    pub approve: u64,
    pub request_changes: u64,
    pub unavailable: u64,
    pub rework_renders: u64,
    pub ungrounded_findings: u64,
    pub partial_or_failed_coverage: u64,
    pub limit_reached: u64,
    pub max_request_changes_per_run: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroSkillReadFile {
    pub skill: String,
    pub file: String,
    pub reads: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroSkills {
    pub renders: u64,
    pub budget_over_renders: u64,
    pub truncated_renders: u64,
    pub total_render_bytes: u64,
    pub total_skill_bytes: u64,
    pub skipped_skill_events: u64,
    pub skill_reads: u64,
    pub full_reads: u64,
    pub partial_reads: u64,
    pub duplicate_reads: u64,
    #[serde(default)]
    pub top_read_files: Vec<AfRetroSkillReadFile>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AfRetroReport {
    pub format: String,
    pub read_only: bool,
    #[serde(default)]
    pub run: Option<String>,
    pub runs_analyzed: u64,
    pub outcomes: AfRetroOutcomes,
    pub verify: AfRetroVerify,
    pub cost: AfRetroCost,
    pub review: AfRetroReview,
    pub skills: AfRetroSkills,
    #[serde(default)]
    pub observations: Option<AfRetroObservations>,
    pub runs: Vec<AfRetroRunSummary>,
    pub recommendations: Vec<AfRetroRecommendation>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachedLxLesson {
    pub lesson_id: String,
    pub attached_at_model: String,
    pub category: String,
    pub related_codes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingRetroProposalRef {
    pub proposal_id: String,
    pub category: String,
    pub recommendation_code: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub device_class: Option<String>,
    #[serde(default)]
    pub target_surface: Option<String>,
    #[serde(default)]
    pub lesson_id: Option<String>,
    #[serde(default)]
    pub suggested_command: Option<String>,
    #[serde(default)]
    pub author_id: Option<String>,
    #[serde(default)]
    pub review_status: Option<String>,
    #[serde(default)]
    pub target_path: Option<String>,
    #[serde(default)]
    pub cue: Option<String>,
    #[serde(default)]
    pub lesson: Option<String>,
    #[serde(default)]
    pub remove_when: Option<String>,
    #[serde(default)]
    pub prior_evidence: Vec<String>,
    #[serde(default)]
    pub recurrence_count: Option<u64>,
    #[serde(default)]
    pub report_count: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct RetroProposalContext {
    pub project_id: String,
    pub provenance: &'static str,
    pub model_observed: Option<String>,
    pub harness_version: Option<String>,
    pub verified_run_models: HashMap<String, Option<String>>,
    pub attached_lessons: Vec<AttachedLxLesson>,
    pub existing_proposals: Vec<ExistingRetroProposalRef>,
    pub min_comparable_runs: Option<u64>,
    pub min_sustained_done_runs_for_subtraction: Option<u64>,
}

impl Default for RetroProposalContext {
    fn default() -> Self {
        Self {
            project_id: String::new(),
            provenance: "ledger",
            model_observed: None,
            harness_version: None,
            verified_run_models: HashMap::new(),
            attached_lessons: Vec::new(),
            existing_proposals: Vec::new(),
            min_comparable_runs: None,
            min_sustained_done_runs_for_subtraction: None,
        }
    }
}

pub fn derive_verified_ledger_model(report: &AfRetroReport) -> Option<String> {
    if report.runs.is_empty() || report.cost.model_drift_calls > 0 {
        return None;
    }
    let mut distinct: BTreeSet<String> = BTreeSet::new();
    for run in &report.runs {
        let run_model = if let Some(models) = &run.models_observed
            && !models.is_empty()
        {
            let uniq: BTreeSet<String> = models
                .iter()
                .filter_map(|m| normalize_model_id(Some(m)))
                .filter(|m| !m.eq_ignore_ascii_case("unknown"))
                .collect();
            if uniq.len() == 1 {
                uniq.into_iter().next()
            } else {
                None
            }
        } else {
            normalize_model_id(run.model_observed.as_deref())
                .filter(|m| !m.eq_ignore_ascii_case("unknown"))
        };
        let observed = run_model?;
        distinct.insert(observed);
    }
    if distinct.len() == 1 {
        distinct.into_iter().next()
    } else {
        None
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetroProposalReviewProposalRef {
    pub proposal_id: String,
    pub device_class: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetroProposalReviewInput {
    pub proposal: RetroProposalReviewProposalRef,
    pub confirmed_device_class: String,
    pub author_id: String,
    pub reviewer_id: String,
    pub decision: String,
    #[serde(default)]
    pub intent: Option<String>,
    #[serde(default)]
    pub target_stage: Option<String>,
    #[serde(default)]
    pub model_observed: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetroProposalReviewResult {
    pub allowed: bool,
    pub verdict: &'static str,
    pub code: &'static str,
    pub proposal_id: String,
    pub resulting_status: &'static str,
    pub max_allowed_stage: &'static str,
    pub mutates_run_input: bool,
    pub mutates_ledger: bool,
    pub mutates_treatment_digest: bool,
    pub mutates_eval_criteria: bool,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedRunCohortEntry {
    pub run_id: String,
    pub status: String,
    pub started_at: String,
    #[serde(default)]
    pub model_observed: Option<String>,
    #[serde(default)]
    pub composition: Option<String>,
    #[serde(default)]
    pub verify_failed: u64,
    #[serde(default)]
    pub verify_error: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskIncidentLink {
    pub incident_id: String,
    pub run_id: String,
    pub owner_confirmed: bool,
    pub classification: String,
    #[serde(default)]
    pub linked_issue_id: Option<String>,
    #[serde(default)]
    pub linked_regression_test_id: Option<String>,
    #[serde(default)]
    pub linked_pr_id: Option<String>,
    #[serde(default)]
    pub deployment_sample_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentCohortLinkageInput {
    pub project_id: String,
    pub cohort_scope: String,
    pub total_started_runs: u64,
    pub started_runs: Vec<StartedRunCohortEntry>,
    pub incidents: Vec<DeskIncidentLink>,
    #[serde(default)]
    pub deployed_sample_run_ids: Option<Vec<String>>,
}

fn sanitize_line(raw: &str) -> String {
    raw.chars()
        .filter(|&ch| !is_unsafe_control_or_format(ch))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_unsafe_control_or_format(ch: char) -> bool {
    ch == '\0'
        || ch == '\u{2028}'
        || ch == '\u{2029}'
        || (ch.is_control() && !ch.is_whitespace())
        || matches!(
            ch,
            '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

fn normalize_model_id(raw: Option<&str>) -> Option<String> {
    raw.map(sanitize_line).filter(|s| !s.is_empty())
}

fn slugify_segment(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    let sliced: String = trimmed.chars().take(max_len).collect();
    let final_slug = sliced.trim_end_matches('-');
    if final_slug.is_empty() {
        "general".to_string()
    } else {
        final_slug.to_string()
    }
}

fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex[..16].to_string()
}

fn is_valid_project_id(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 128 || raw.contains("..") {
        return false;
    }
    let mut chars = raw.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub(crate) fn is_valid_code(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 96 {
        return false;
    }
    let mut chars = raw.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
}

fn is_valid_lesson_id(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("lx-") else {
        return false;
    };
    if rest.len() < 3 || rest.len() > 64 {
        return false;
    }
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_valid_proposal_id(raw: &str) -> bool {
    if raw.len() < 3 || raw.len() > 128 {
        return false;
    }
    let mut chars = raw.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn check_forbidden_keys(val: &Value) -> Result<(), RetroProposalError> {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                if FORBIDDEN_JSON_KEYS.contains(&k.as_str()) {
                    return Err(RetroProposalError::new(
                        "invalid_retro_json",
                        format!("Forbidden JSON property key in retro output: {k}"),
                    ));
                }
                check_forbidden_keys(v)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                check_forbidden_keys(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub fn parse_af_retro_json(raw_json: &str) -> Result<AfRetroReport, RetroProposalError> {
    if raw_json.trim().is_empty() {
        return Err(RetroProposalError::new(
            "invalid_retro_json",
            "af retro JSON output must be non-empty",
        ));
    }
    if raw_json.len() > MAX_RETRO_JSON_BYTES || raw_json.contains('\0') {
        return Err(RetroProposalError::new(
            "invalid_retro_json",
            "af retro JSON output exceeds byte limit or contains null bytes",
        ));
    }
    let raw_val: Value = serde_json::from_str(raw_json).map_err(|_| {
        RetroProposalError::new("invalid_retro_json", "Failed to parse af retro JSON output")
    })?;
    check_forbidden_keys(&raw_val)?;
    parse_af_retro_value(&raw_val)
}

pub fn parse_af_retro_value(val: &Value) -> Result<AfRetroReport, RetroProposalError> {
    check_forbidden_keys(val)?;
    let report: AfRetroReport = serde_json::from_value(val.clone()).map_err(|err| {
        RetroProposalError::new(
            "invalid_retro_schema",
            format!("Invalid af-retro/1 schema: {err}"),
        )
    })?;
    if report.format != "af-retro/1" {
        return Err(RetroProposalError::new(
            "invalid_retro_schema",
            format!("Unsupported retro format: {}", report.format),
        ));
    }
    if !report.read_only {
        return Err(RetroProposalError::new(
            "invalid_retro_schema",
            "af-retro/1 report must declare read_only=true",
        ));
    }
    if report.runs_analyzed != report.runs.len() as u64 {
        return Err(RetroProposalError::new(
            "invalid_retro_schema",
            "runs_analyzed must match runs.length",
        ));
    }
    if !report.cost.known_usd.is_finite() || report.cost.known_usd < 0.0 {
        return Err(RetroProposalError::new(
            "invalid_retro_schema",
            "cost.known_usd must be finite and non-negative",
        ));
    }
    if let Some(usd) = report.cost.usd
        && (!usd.is_finite() || usd < 0.0)
    {
        return Err(RetroProposalError::new(
            "invalid_retro_schema",
            "cost.usd must be finite and non-negative",
        ));
    }

    let mut done = 0u64;
    let mut aborted = 0u64;
    let mut active = 0u64;
    for run in &report.runs {
        if run.run.trim().is_empty() || !run.known_usd.is_finite() || run.known_usd < 0.0 {
            return Err(RetroProposalError::new(
                "invalid_retro_schema",
                "Invalid run entry in af-retro/1 report",
            ));
        }
        match run.status.as_str() {
            "done" => done += 1,
            "aborted" => aborted += 1,
            "active" => active += 1,
            other => {
                return Err(RetroProposalError::new(
                    "invalid_retro_schema",
                    format!("Invalid run status: {other}"),
                ));
            }
        }
    }
    if report.outcomes.done != done
        || report.outcomes.aborted != aborted
        || report.outcomes.active != active
    {
        return Err(RetroProposalError::new(
            "invalid_retro_schema",
            "outcomes status counts must match runs[].status totals",
        ));
    }
    for rec in &report.recommendations {
        let code = rec.code.trim();
        if !is_valid_code(code) {
            return Err(RetroProposalError::new(
                "invalid_retro_schema",
                format!("Invalid recommendation code: {code}"),
            ));
        }
        if !matches!(rec.severity.as_str(), "high" | "medium" | "low") {
            return Err(RetroProposalError::new(
                "invalid_retro_schema",
                format!("Invalid recommendation severity: {}", rec.severity),
            ));
        }
        if rec.category.trim().is_empty()
            || rec.evidence.trim().is_empty()
            || rec.action.trim().is_empty()
        {
            return Err(RetroProposalError::new(
                "invalid_retro_schema",
                "Recommendation category, evidence, and action must be non-empty",
            ));
        }
    }
    if let Some(obs) = &report.observations
        && !matches!(obs.comparability.status.as_str(), "withheld" | "comparable")
    {
        return Err(RetroProposalError::new(
            "invalid_retro_schema",
            format!("Invalid comparability status: {}", obs.comparability.status),
        ));
    }
    Ok(report)
}

fn has_class_a_signal(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    let lower = raw.to_ascii_lowercase();
    if CLASS_A_SURFACES.contains(&lower.as_str()) {
        return true;
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .any(|tok| CLASS_A_SURFACES.contains(&tok))
}

pub fn classify_proposal_surface(
    target_surface: Option<&str>,
    category: &str,
    code: &str,
) -> &'static str {
    let surface = target_surface
        .map(sanitize_line)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let cat = sanitize_line(category).to_ascii_lowercase();
    let norm_code = sanitize_line(code).to_ascii_lowercase();

    if has_class_a_signal(&surface) || has_class_a_signal(&cat) || has_class_a_signal(&norm_code) {
        return "A";
    }

    if !surface.is_empty() {
        if surface == "unknown" {
            return "unknown";
        }
        if EXPLICIT_CLASS_J_SURFACES.contains(&surface.as_str())
            || GATE_FIRST_CATEGORIES.contains(&surface.as_str())
        {
            return "J";
        }
        if EXPLICIT_CLASS_B_SURFACES.contains(&surface.as_str()) {
            return "B";
        }
        return "unknown";
    }

    if EXPLICIT_CLASS_J_SURFACES.contains(&cat.as_str())
        || GATE_FIRST_CATEGORIES.contains(&cat.as_str())
    {
        return "J";
    }
    if EXPLICIT_CLASS_B_SURFACES.contains(&cat.as_str()) {
        return "B";
    }
    "unknown"
}

fn severity_rank(severity: &str) -> u8 {
    match severity {
        "high" => 0,
        "medium" => 1,
        _ => 2,
    }
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "defect_or_design_change" => 0,
        "gate_first_note" => 1,
        "lx_experience_draft" => 2,
        _ => 3,
    }
}

fn build_counter_evidence(report: &AfRetroReport) -> String {
    let clean_done_runs = report
        .runs
        .iter()
        .filter(|r| {
            r.status == "done"
                && r.verify_failed == 0
                && r.verify_error == 0
                && r.review_request_changes == 0
                && r.rework_renders == 0
        })
        .count();
    format!(
        "Counter-evidence: {}/{} green verifies, {}/{} review approvals, {}/{} clean done runs (cost_missing_calls={})",
        report.verify.green,
        report.verify.total,
        report.review.approve,
        report.review.total,
        clean_done_runs,
        report.runs.len(),
        report.cost.usd_missing
    )
}

struct MergedReinforcement {
    proposal_id: String,
    history: Vec<String>,
    recurrence_count: u64,
    batch_report_count: u64,
    report_count: u64,
    duplicate_report_count: u64,
    reinforced_from: Option<String>,
}

fn proposal_kind_for_device_class(device_class: &str) -> &'static str {
    match device_class {
        "A" | "unknown" => "defect_or_design_change",
        "J" => "gate_first_note",
        _ => "lx_experience_draft",
    }
}

fn has_valid_author_id(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|s| {
        !s.is_empty()
            && !matches!(
                s.to_ascii_lowercase().as_str(),
                "unknown" | "anonymous" | "none" | "null"
            )
    })
}

fn existing_ref_preserves_approval(
    existing: Option<&ExistingRetroProposalRef>,
    proposal: &Value,
    incoming_review_status: &str,
) -> bool {
    if incoming_review_status != "pending_human_review" {
        return false;
    }
    let Some(existing_ref) = existing else {
        return false;
    };
    if existing_ref.review_status.as_deref() != Some("reviewed") {
        return false;
    }
    if !has_valid_author_id(existing_ref.author_id.as_deref()) {
        return false;
    }
    let prop_kind = proposal.get("kind").and_then(Value::as_str);
    if existing_ref.kind.as_deref() != prop_kind {
        return false;
    }
    let existing_class = existing_ref
        .device_class
        .as_deref()
        .and_then(normalize_device_class);
    let prop_class = proposal
        .get("deviceClass")
        .and_then(Value::as_str)
        .and_then(normalize_device_class);
    if existing_class != prop_class {
        return false;
    }
    let prop_target_path = proposal
        .get("targetLessonPath")
        .or_else(|| proposal.get("targetPath"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if existing_ref.target_path.as_deref() != prop_target_path {
        return false;
    }
    let existing_surface = existing_ref
        .target_surface
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let prop_surface = proposal
        .get("targetSurface")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    if existing_surface != prop_surface {
        return false;
    }
    let existing_lesson_id = existing_ref
        .lesson_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let prop_lesson_id = proposal
        .get("lessonId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if existing_lesson_id != prop_lesson_id {
        return false;
    }
    let existing_suggested_cmd = existing_ref
        .suggested_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let prop_suggested_cmd = proposal
        .get("suggestedHumanCommand")
        .or_else(|| proposal.get("suggestedCommand"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if existing_suggested_cmd != prop_suggested_cmd {
        return false;
    }
    let prop_cue = proposal
        .get("cue")
        .or_else(|| proposal.get("triggerCondition"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if existing_ref.cue.as_deref() != Some(prop_cue) {
        return false;
    }
    let prop_lesson = proposal
        .get("lesson")
        .or_else(|| proposal.get("summarySentence"))
        .or_else(|| proposal.get("gateSuggestion"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if existing_ref.lesson.as_deref() != Some(prop_lesson) {
        return false;
    }
    let prop_remove_when = proposal
        .get("removeWhen")
        .and_then(Value::as_str)
        .unwrap_or("");
    existing_ref.remove_when.as_deref() == Some(prop_remove_when)
}

fn attach_proposal_lifecycle_fields(
    mut proposal: Value,
    merged: &MergedReinforcement,
    existing: Option<&ExistingRetroProposalRef>,
    incoming_review_status: &str,
) -> Value {
    let preserves_approval =
        existing_ref_preserves_approval(existing, &proposal, incoming_review_status);
    if let Some(obj) = proposal.as_object_mut() {
        if preserves_approval {
            obj.insert("reviewStatus".to_string(), json!("reviewed"));
            obj.insert("lifecyclePhase".to_string(), json!("verification"));
        } else {
            obj.insert("lifecyclePhase".to_string(), json!("hypothesis"));
        }
        obj.insert("autoDeployBlocked".to_string(), json!(true));
        obj.insert("applyBlocked".to_string(), json!(true));
        obj.insert(
            "batchReportCount".to_string(),
            json!(merged.batch_report_count),
        );
        obj.insert("reportCount".to_string(), json!(merged.report_count));
        obj.insert(
            "duplicateReportCount".to_string(),
            json!(merged.duplicate_report_count),
        );
    }
    proposal
}

fn merge_reinforcement(
    default_proposal_id: String,
    evidences: &[String],
    in_batch_reports: u64,
    existing: Option<&ExistingRetroProposalRef>,
) -> MergedReinforcement {
    let reports_added = in_batch_reports.max(1);
    let Some(existing_ref) = existing else {
        let mut history = Vec::new();
        for ev in evidences {
            if !ev.is_empty() && !history.iter().any(|entry| entry == ev) {
                history.push(ev.clone());
            }
        }
        let recurrence_count = (history.len() as u64).max(1);
        return MergedReinforcement {
            proposal_id: default_proposal_id,
            history,
            recurrence_count,
            batch_report_count: reports_added,
            report_count: reports_added,
            duplicate_report_count: reports_added.saturating_sub(1),
            reinforced_from: None,
        };
    };
    let mut history: Vec<String> = Vec::new();
    for raw in &existing_ref.prior_evidence {
        let clean = sanitize_line(raw);
        if !clean.is_empty() && !history.iter().any(|entry| entry == &clean) {
            history.push(clean);
        }
    }
    let existing_unique_count = history.len() as u64;
    let mut new_evidence_count = 0u64;
    for ev in evidences {
        if !ev.is_empty() && !history.iter().any(|entry| entry == ev) {
            history.push(ev.clone());
            new_evidence_count += 1;
        }
    }
    let prior_count = existing_ref
        .recurrence_count
        .unwrap_or_else(|| existing_unique_count.max(1));
    let recurrence_count = prior_count + new_evidence_count;
    let prior_reports = existing_ref.report_count.unwrap_or(prior_count).max(1);
    let report_count = prior_reports + reports_added;
    MergedReinforcement {
        proposal_id: existing_ref.proposal_id.clone(),
        history,
        recurrence_count,
        batch_report_count: reports_added,
        report_count,
        duplicate_report_count: report_count.saturating_sub(1),
        reinforced_from: Some(existing_ref.proposal_id.clone()),
    }
}

fn is_sandbox_failure_status(raw: &str) -> bool {
    matches!(
        sanitize_line(raw).to_ascii_lowercase().as_str(),
        "sandbox_failure" | "failed" | "fail" | "unisolated" | "error"
    )
}

fn value_has_sandbox_failure(val: &Value) -> bool {
    let Some(obj) = val.as_object() else {
        return false;
    };
    for key in ["sandbox_failure", "sandboxFailure"] {
        if let Some(v) = obj.get(key)
            && (v.as_bool() == Some(true)
                || v.as_str().map(sanitize_line).is_some_and(|s| {
                    !s.is_empty()
                        && !matches!(s.to_ascii_lowercase().as_str(), "false" | "none" | "ok")
                }))
        {
            return true;
        }
    }
    for key in ["sandbox_failures", "sandboxFailures"] {
        if obj.get(key).and_then(Value::as_u64).is_some_and(|n| n > 0) {
            return true;
        }
    }
    for key in ["sandbox_status", "sandboxStatus", "sandbox"] {
        if obj
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(is_sandbox_failure_status)
        {
            return true;
        }
    }
    false
}

fn run_has_sandbox_failure(run: &AfRetroRunSummary) -> bool {
    run.sandbox_failure
        || run
            .sandbox_status
            .as_deref()
            .is_some_and(is_sandbox_failure_status)
}

fn cohort_has_sandbox_failure(cohort: &AfRetroCohort) -> bool {
    cohort.sandbox_failure
        || cohort.sandbox_failures > 0
        || cohort
            .environment
            .as_ref()
            .is_some_and(value_has_sandbox_failure)
}

fn is_clean_post_upgrade_green_streak(
    report: &AfRetroReport,
    model_observed: &str,
    verified_run_models: &HashMap<String, Option<String>>,
    min_sustained_done_runs: u64,
) -> bool {
    if report.observations.as_ref().is_some_and(|obs| {
        obs.sandbox_failure
            || obs.sandbox_failures > 0
            || obs.cohorts.iter().any(cohort_has_sandbox_failure)
    }) {
        return false;
    }
    if report.outcomes.done < min_sustained_done_runs
        || report.outcomes.aborted > 0
        || report.outcomes.active > 0
        || report.outcomes.blocked_events > 0
        || report.outcomes.task_failures > 0
        || report.outcomes.provider_errors > 0
    {
        return false;
    }
    if report.verify.total == 0
        || report.verify.green != report.verify.total
        || report.verify.failed > 0
        || report.verify.error > 0
        || report.verify.unavailable > 0
        || report.verify.incomplete > 0
        || report.verify.invalid > 0
        || report.verify.flaky > 0
        || report.verify.contract_broken > 0
    {
        return false;
    }
    if report.review.request_changes > 0
        || report.review.rework_renders > 0
        || report.review.unavailable > 0
        || report.review.ungrounded_findings > 0
        || report.review.partial_or_failed_coverage > 0
    {
        return false;
    }
    if report.cost.model_drift_calls > 0 {
        return false;
    }

    let target_lower = model_observed.to_ascii_lowercase();
    for run in &report.runs {
        if run.status != "done"
            || run_has_sandbox_failure(run)
            || run.verify_total == 0
            || run.verify_failed > 0
            || run.verify_error > 0
            || run.verify_unavailable > 0
            || run.verify_incomplete > 0
            || run.verify_invalid > 0
            || run.verify_flaky > 0
            || run.review_request_changes > 0
            || run.rework_renders > 0
        {
            return false;
        }
        let run_model = if let Some(models) = &run.models_observed
            && !models.is_empty()
        {
            let uniq: BTreeSet<String> = models
                .iter()
                .filter_map(|m| normalize_model_id(Some(m)))
                .collect();
            if uniq.len() == 1 {
                uniq.into_iter()
                    .next()
                    .filter(|m| !m.eq_ignore_ascii_case("unknown"))
            } else {
                None
            }
        } else if let Some(m) = &run.model_observed {
            normalize_model_id(Some(m))
        } else {
            verified_run_models
                .get(&run.run)
                .and_then(|opt| normalize_model_id(opt.as_deref()))
        };
        let Some(observed) = run_model else {
            return false;
        };
        if observed.to_ascii_lowercase() != target_lower {
            return false;
        }
    }
    true
}

pub fn render_experience_markdown(
    lesson_id: &str,
    cue: &str,
    lesson: &str,
    evidence: &str,
    counter_evidence: Option<&str>,
    remove_when: &str,
    model_observed: Option<&str>,
) -> String {
    let model_label = normalize_model_id(model_observed).unwrap_or_else(|| "unknown".to_string());
    let mut lines = vec![
        format!("# {lesson_id}"),
        String::new(),
        format!("- **cue:** {cue}"),
        format!("- **lesson:** {lesson}"),
        format!("- **evidence:** {evidence}"),
    ];
    if let Some(counter) = counter_evidence.filter(|s| !s.trim().is_empty()) {
        lines.push(format!("- **counter_evidence:** {counter}"));
    }
    lines.push(format!("- **remove_when:** {remove_when}"));
    lines.push(format!("- **model_observed:** {model_label}"));
    lines.join("\n")
}

pub fn project_retro_proposals(
    report: &AfRetroReport,
    ctx: &RetroProposalContext,
) -> Result<Value, RetroProposalError> {
    let project_id = ctx.project_id.trim();
    if !is_valid_project_id(project_id) {
        return Err(RetroProposalError::new(
            "invalid_project_id",
            format!(
                "Invalid projectId for retro proposal projection: {}",
                ctx.project_id
            ),
        ));
    }
    let min_comparable = ctx
        .min_comparable_runs
        .unwrap_or(DEFAULT_MIN_COMPARABLE_RUNS);
    if min_comparable < 1 {
        return Err(RetroProposalError::new(
            "invalid_projection_options",
            "minComparableRuns must be a positive integer",
        ));
    }
    let min_sustained = ctx
        .min_sustained_done_runs_for_subtraction
        .unwrap_or(DEFAULT_MIN_SUSTAINED_DONE_RUNS);
    if min_sustained < 1 {
        return Err(RetroProposalError::new(
            "invalid_projection_options",
            "minSustainedDoneRunsForSubtraction must be a positive integer",
        ));
    }

    let mut validated_lessons = Vec::with_capacity(ctx.attached_lessons.len());
    for raw_lesson in &ctx.attached_lessons {
        let lid = raw_lesson.lesson_id.trim();
        if !is_valid_lesson_id(lid) {
            return Err(RetroProposalError::new(
                "invalid_attached_lesson",
                format!("Invalid lessonId in attachedLessons: {lid}"),
            ));
        }
        let Some(model) = normalize_model_id(Some(&raw_lesson.attached_at_model)) else {
            return Err(RetroProposalError::new(
                "invalid_attached_lesson",
                "Attached lesson requires printable attachedAtModel",
            ));
        };
        let cat = sanitize_line(&raw_lesson.category).to_ascii_lowercase();
        if cat.is_empty() || raw_lesson.related_codes.is_empty() {
            return Err(RetroProposalError::new(
                "invalid_attached_lesson",
                "Attached lesson requires non-empty category and relatedCodes",
            ));
        }
        let mut codes = Vec::with_capacity(raw_lesson.related_codes.len());
        for code in &raw_lesson.related_codes {
            let cleaned = sanitize_line(code);
            if !is_valid_code(&cleaned) {
                return Err(RetroProposalError::new(
                    "invalid_attached_lesson",
                    format!("Invalid relatedCode in attached lesson: {cleaned}"),
                ));
            }
            codes.push(cleaned);
        }
        validated_lessons.push(AttachedLxLesson {
            lesson_id: lid.to_string(),
            attached_at_model: model,
            category: cat,
            related_codes: codes,
        });
    }

    let mut existing_by_key: HashMap<String, ExistingRetroProposalRef> = HashMap::new();
    let mut legacy_existing_by_key: HashMap<String, ExistingRetroProposalRef> = HashMap::new();
    for raw_ref in &ctx.existing_proposals {
        let prop_id = sanitize_line(&raw_ref.proposal_id);
        let cat = sanitize_line(&raw_ref.category).to_ascii_lowercase();
        let code = sanitize_line(&raw_ref.recommendation_code);
        if !is_valid_proposal_id(&prop_id) || cat.is_empty() || !is_valid_code(&code) {
            return Err(RetroProposalError::new(
                "invalid_existing_proposal",
                "Invalid existing proposal reference",
            ));
        }
        let clean_surface = raw_ref
            .target_surface
            .as_deref()
            .map(sanitize_line)
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let clean_target_path = raw_ref
            .target_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let clean_lesson_id = raw_ref
            .lesson_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let clean_suggested_cmd = raw_ref
            .suggested_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let clean_author_id = raw_ref
            .author_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let mut kind_opt = raw_ref
            .kind
            .as_deref()
            .map(sanitize_line)
            .filter(|s| !s.is_empty());
        let mut class_opt = raw_ref
            .device_class
            .as_deref()
            .and_then(normalize_device_class)
            .map(ToString::to_string);
        if kind_opt.is_none() {
            if let Some(dc) = class_opt.as_deref() {
                kind_opt = Some(proposal_kind_for_device_class(dc).to_string());
            } else if clean_target_path
                .as_deref()
                .is_some_and(|p| p.contains(".agent-flow/lessons/"))
                || clean_lesson_id.is_some()
            {
                kind_opt = Some("lx_experience_draft".to_string());
                class_opt = Some("B".to_string());
            } else if clean_surface.is_some() {
                let dc = classify_proposal_surface(clean_surface.as_deref(), &cat, &code);
                kind_opt = Some(proposal_kind_for_device_class(dc).to_string());
                class_opt = Some(dc.to_string());
            }
        }
        let normalized_ref = ExistingRetroProposalRef {
            proposal_id: prop_id,
            category: cat.clone(),
            recommendation_code: code.clone(),
            kind: kind_opt.clone(),
            device_class: class_opt.clone(),
            target_surface: clean_surface,
            lesson_id: clean_lesson_id,
            suggested_command: clean_suggested_cmd,
            author_id: clean_author_id,
            review_status: raw_ref.review_status.clone(),
            target_path: clean_target_path,
            cue: raw_ref.cue.clone(),
            lesson: raw_ref.lesson.clone(),
            remove_when: raw_ref.remove_when.clone(),
            prior_evidence: raw_ref.prior_evidence.clone(),
            recurrence_count: raw_ref.recurrence_count,
            report_count: raw_ref.report_count,
        };
        if let Some(k) = kind_opt.as_deref() {
            let key = match class_opt.as_deref() {
                Some(dc) => format!("{k}:{dc}:{cat}:{code}"),
                None => format!("{k}:{cat}:{code}"),
            };
            if existing_by_key.contains_key(&key) {
                return Err(RetroProposalError::new(
                    "duplicate_existing_proposal",
                    format!("Duplicate existing proposal key: {key}"),
                ));
            }
            existing_by_key.insert(key, normalized_ref);
        } else {
            let legacy_key = format!("{cat}:{code}");
            if legacy_existing_by_key.contains_key(&legacy_key) {
                return Err(RetroProposalError::new(
                    "duplicate_existing_proposal",
                    format!("Duplicate existing proposal key: {legacy_key}"),
                ));
            }
            legacy_existing_by_key.insert(legacy_key, normalized_ref);
        }
    }

    let is_ledger_provenance = ctx.provenance == "ledger";
    let provenance_label = if is_ledger_provenance {
        "ledger"
    } else {
        "client"
    };
    let model_observed = if is_ledger_provenance {
        normalize_model_id(ctx.model_observed.as_deref())
    } else {
        None
    };
    let harness_version = normalize_model_id(ctx.harness_version.as_deref());
    let sandbox_failure_runs: Vec<String> = report
        .runs
        .iter()
        .filter(|r| run_has_sandbox_failure(r))
        .map(|r| sanitize_line(&r.run))
        .filter(|s| !s.is_empty())
        .collect();
    let sandbox_failure_cohorts: Vec<String> = report
        .observations
        .as_ref()
        .map(|obs| {
            obs.cohorts
                .iter()
                .filter(|c| cohort_has_sandbox_failure(c))
                .map(|c| sanitize_line(&c.treatment_digest))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let obs_sandbox_failure = report
        .observations
        .as_ref()
        .is_some_and(|obs| obs.sandbox_failure || obs.sandbox_failures > 0);
    let has_sandbox_failure = !sandbox_failure_runs.is_empty()
        || !sandbox_failure_cohorts.is_empty()
        || obs_sandbox_failure;
    let comparable_runs = report
        .runs
        .iter()
        .filter(|r| matches!(r.status.as_str(), "done" | "aborted") && !run_has_sandbox_failure(r))
        .count() as u64;
    let failed_comparable_runs = report
        .runs
        .iter()
        .filter(|r| {
            !run_has_sandbox_failure(r)
                && (r.status == "aborted"
                    || (r.status == "done" && (r.verify_failed > 0 || r.verify_error > 0)))
        })
        .count() as u64;
    let failure_rate = if comparable_runs > 0 {
        Some(failed_comparable_runs as f64 / comparable_runs as f64)
    } else {
        None
    };
    let human_interventions = report.outcomes.blocked_events + report.review.limit_reached;
    let cost_complete = report.cost.usd_missing == 0 && report.cost.usd.is_some();

    let metrics_summary = json!({
        "comparableRuns": comparable_runs,
        "failedComparableRuns": failed_comparable_runs,
        "failureRate": failure_rate,
        "disqualifiedSandboxFailureRuns": sandbox_failure_runs.len(),
        "doneRuns": report.outcomes.done,
        "abortedRuns": report.outcomes.aborted,
        "activeRuns": report.outcomes.active,
        "reworkRenders": report.review.rework_renders,
        "reviewRequestChanges": report.review.request_changes,
        "humanInterventions": human_interventions,
        "totalCostCalls": report.cost.calls,
        "knownCostUsd": report.cost.known_usd,
        "missingCostCalls": report.cost.usd_missing,
        "costComplete": cost_complete,
    });

    let compositions: Vec<String> = report
        .runs
        .iter()
        .filter_map(|r| normalize_model_id(r.composition.as_deref()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let scope = json!({
        "projectId": project_id,
        "compositions": compositions,
        "modelObserved": model_observed,
        "harnessVersion": harness_version,
    });
    let source_run_ids: Vec<String> = report.runs.iter().map(|r| r.run.clone()).collect();
    let counter_evidence = build_counter_evidence(report);
    let observations_summary = report.observations.as_ref().map(|obs| {
        json!({
            "confirmedStartedRuns": obs.confirmed_started_runs,
            "unreadableRuns": obs.unreadable_runs.unwrap_or(0),
            "cohortCount": obs.cohorts.len(),
            "sandboxFailureCohorts": sandbox_failure_cohorts.len(),
            "sandboxFailureDisqualified": has_sandbox_failure,
            "comparabilityStatus": obs.comparability.status,
            "comparabilityReason": obs.comparability.reason.as_deref().map(sanitize_line),
        })
    });

    let mut hold_reasons: Vec<String> = Vec::new();
    if let Some(obs) = &report.observations
        && obs.comparability.status == "withheld"
    {
        let reason = obs
            .comparability
            .reason
            .as_deref()
            .map(sanitize_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "observational_p0_only".to_string());
        hold_reasons.push(format!("core_comparability_withheld: {reason}"));
    }
    if has_sandbox_failure {
        hold_reasons.push(format!(
            "sandbox_failure_disqualified: sandbox isolation failed (runs=[{}], cohorts=[{}])",
            sandbox_failure_runs.join(","),
            sandbox_failure_cohorts.join(",")
        ));
    }
    if comparable_runs < min_comparable {
        hold_reasons.push(format!(
            "insufficient_comparable_runs: observed={comparable_runs}, required>={min_comparable}"
        ));
    }
    if !hold_reasons.is_empty() {
        return Ok(json!({
            "schemaVersion": "af-retro-proposals/1",
            "format": "af-retro-proposals/1",
            "projectId": project_id,
            "sourceFormat": "af-retro/1",
            "provenance": provenance_label,
            "readOnly": true,
            "llmCallsUsed": 0,
            "runsAnalyzed": report.runs_analyzed,
            "modelObserved": model_observed,
            "metricsSummary": metrics_summary,
            "observationsSummary": observations_summary,
            "lifecycleStages": ["observation", "hypothesis", "verification", "apply"],
            "currentPhase": "observation",
            "autoDeployBlocked": true,
            "judgmentHeld": true,
            "holdReasons": hold_reasons,
            "maxAllowedStage": "proposed",
            "mutatesRunInput": false,
            "mutatesLedger": false,
            "mutatesTreatmentDigest": false,
            "mutatesEvalCriteria": false,
            "proposals": [],
        }));
    }

    let review_status = if is_ledger_provenance && model_observed.is_some() {
        "pending_human_review"
    } else {
        "inconclusive"
    };

    struct GroupedRec<'a> {
        dedup_key: String,
        legacy_key: String,
        proposal_kind: &'static str,
        device_class: &'static str,
        clean_cat: String,
        clean_code: String,
        clean_surface: Option<String>,
        rec: &'a AfRetroRecommendation,
        clean_evidence: String,
        evidences: Vec<String>,
        report_count: u64,
    }

    let mut grouped_recs: Vec<GroupedRec<'_>> = Vec::new();
    let mut group_indices: HashMap<String, usize> = HashMap::new();
    for rec in &report.recommendations {
        let clean_cat = sanitize_line(&rec.category).to_ascii_lowercase();
        let clean_code = sanitize_line(&rec.code);
        let clean_surface = rec
            .target_surface
            .as_deref()
            .map(sanitize_line)
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let clean_evidence = sanitize_line(&rec.evidence);
        let device_class =
            classify_proposal_surface(clean_surface.as_deref(), &clean_cat, &clean_code);
        let proposal_kind = proposal_kind_for_device_class(device_class);
        let legacy_key = format!("{clean_cat}:{clean_code}");
        let dedup_key = format!("{proposal_kind}:{device_class}:{clean_cat}:{clean_code}");
        if let Some(&idx) = group_indices.get(&dedup_key) {
            let group = &mut grouped_recs[idx];
            group.report_count += 1;
            if !clean_evidence.is_empty() && !group.evidences.iter().any(|e| e == &clean_evidence) {
                group.evidences.push(clean_evidence);
            }
        } else {
            let idx = grouped_recs.len();
            group_indices.insert(dedup_key.clone(), idx);
            let mut evidences = Vec::new();
            if !clean_evidence.is_empty() {
                evidences.push(clean_evidence.clone());
            }
            grouped_recs.push(GroupedRec {
                dedup_key,
                legacy_key,
                proposal_kind,
                device_class,
                clean_cat,
                clean_code,
                clean_surface,
                rec,
                clean_evidence,
                evidences,
                report_count: 1,
            });
        }
    }

    let mut legacy_key_group_counts: HashMap<String, usize> = HashMap::new();
    for group in &grouped_recs {
        *legacy_key_group_counts
            .entry(group.legacy_key.clone())
            .or_insert(0) += 1;
    }

    let mut proposals: Vec<Value> = Vec::new();

    for group in grouped_recs {
        let rec = group.rec;
        let clean_cat = group.clean_cat;
        let clean_code = group.clean_code;
        let clean_surface = group.clean_surface;
        let device_class = group.device_class;
        let kind_only_key = format!("{}:{clean_cat}:{clean_code}", group.proposal_kind);
        let default_kind_for_legacy = proposal_kind_for_device_class(classify_proposal_surface(
            None,
            &clean_cat,
            &clean_code,
        ));
        let legacy_unambiguous = legacy_key_group_counts
            .get(&group.legacy_key)
            .copied()
            .unwrap_or(0)
            == 1
            && group.proposal_kind == default_kind_for_legacy;
        let existing_ref = existing_by_key
            .get(&group.dedup_key)
            .or_else(|| existing_by_key.get(&kind_only_key))
            .or_else(|| {
                if legacy_unambiguous {
                    legacy_existing_by_key.get(&group.legacy_key)
                } else {
                    None
                }
            });
        let clean_evidence = group.clean_evidence;
        let clean_action = sanitize_line(&rec.action);

        let proposal = match device_class {
            "A" | "unknown" => {
                let default_id = format!(
                    "prop_{}",
                    short_hash(&format!(
                        "defect|{project_id}|{device_class}|{clean_code}|{clean_evidence}"
                    ))
                );
                let merged = merge_reinforcement(
                    default_id,
                    &group.evidences,
                    group.report_count,
                    existing_ref,
                );
                let trigger_condition = format!(
                    "When {clean_cat} signal {clean_code} fires on surface {} in {project_id}",
                    clean_surface.as_deref().unwrap_or("unclassified")
                );
                let remove_when = format!(
                    "Close after non-author owner resolves root defect or design-change RFC and verifies >= {min_sustained} clean runs"
                );
                let title = if device_class == "A" {
                    format!("Defect/Design-Change Review (Class A): {clean_code}")
                } else {
                    format!("Defect/Design-Change Review (Unclassified Surface): {clean_code}")
                };
                attach_proposal_lifecycle_fields(
                    json!({
                        "proposalId": merged.proposal_id,
                        "kind": "defect_or_design_change",
                        "deviceClass": device_class,
                        "routingTarget": "defect_or_design_change",
                        "applyCandidate": false,
                        "textOnly": true,
                        "proposalStatus": "proposed",
                        "reviewStatus": review_status,
                        "effectVerified": false,
                        "severity": rec.severity,
                        "category": clean_cat,
                        "recommendationCode": clean_code,
                        "targetSurface": clean_surface,
                        "title": title,
                        "triggerCondition": trigger_condition,
                        "summarySentence": format!("Route to defect or design-change review (never capability skill): {clean_action}"),
                        "evidence": clean_evidence,
                        "counterEvidence": counter_evidence,
                        "evidenceHistory": merged.history,
                        "recurrenceCount": merged.recurrence_count,
                        "reinforcedFromProposalId": merged.reinforced_from,
                        "scope": scope,
                        "sourceRunIds": source_run_ids,
                        "removeWhen": remove_when,
                        "modelObserved": model_observed,
                        "requiresHumanApproval": true,
                        "requiresNonAuthorReviewer": true,
                        "autoApplied": false,
                        "mutatesLedger": false,
                        "mutatesRunInput": false,
                        "mutatesTreatmentDigest": false,
                        "maxAllowedStage": "proposed",
                        "provenance": provenance_label,
                    }),
                    &merged,
                    existing_ref,
                    review_status,
                )
            }
            "J" => {
                let default_id = format!(
                    "prop_{}",
                    short_hash(&format!("gate|{project_id}|{clean_code}|{clean_evidence}"))
                );
                let merged = merge_reinforcement(
                    default_id,
                    &group.evidences,
                    group.report_count,
                    existing_ref,
                );
                let gate_suggestion = format!(
                    "Prefer deterministic lint/verify/profile gate before adding prompt guidance: {clean_action}"
                );
                let trigger_condition = format!(
                    "When {clean_cat} verifier/judge signal {clean_code} recurs in {project_id}"
                );
                let remove_when = format!(
                    "Retire text note after deterministic gate or reviewer check achieves >= {min_sustained} clean runs with 0 {clean_code} signals"
                );
                attach_proposal_lifecycle_fields(
                    json!({
                        "proposalId": merged.proposal_id,
                        "kind": "gate_first_note",
                        "deviceClass": "J",
                        "routingTarget": "text_proposal_only",
                        "applyCandidate": false,
                        "textOnly": true,
                        "proposalStatus": "proposed",
                        "reviewStatus": review_status,
                        "effectVerified": false,
                        "severity": rec.severity,
                        "category": clean_cat,
                        "recommendationCode": clean_code,
                        "targetSurface": clean_surface,
                        "title": format!("Gate-First (Class J): {clean_code}"),
                        "triggerCondition": trigger_condition,
                        "summarySentence": gate_suggestion,
                        "gateSuggestion": gate_suggestion,
                        "evidence": clean_evidence,
                        "counterEvidence": counter_evidence,
                        "evidenceHistory": merged.history,
                        "recurrenceCount": merged.recurrence_count,
                        "reinforcedFromProposalId": merged.reinforced_from,
                        "scope": scope,
                        "sourceRunIds": source_run_ids,
                        "removeWhen": remove_when,
                        "modelObserved": model_observed,
                        "requiresHumanApproval": true,
                        "requiresNonAuthorReviewer": true,
                        "autoApplied": false,
                        "mutatesLedger": false,
                        "mutatesRunInput": false,
                        "mutatesTreatmentDigest": false,
                        "maxAllowedStage": "proposed",
                        "provenance": provenance_label,
                    }),
                    &merged,
                    existing_ref,
                    review_status,
                )
            }
            _ => {
                let id_digest =
                    &short_hash(&format!("lx|{project_id}|{clean_cat}|{clean_code}"))[..8];
                let lesson_id = format!(
                    "lx-{}-{}-{id_digest}",
                    slugify_segment(&clean_cat, 16),
                    slugify_segment(&clean_code, 32)
                );
                if !is_valid_lesson_id(&lesson_id) {
                    return Err(RetroProposalError::new(
                        "invalid_lesson_id",
                        format!("Generated lessonId failed validation: {lesson_id}"),
                    ));
                }
                let target_lesson_path = format!(".agent-flow/lessons/{lesson_id}/EXPERIENCE.md");
                let cue = format!(
                    "When working in {project_id} on {clean_cat} flows matching {clean_code}"
                );
                let remove_when = format!(
                    "Retire after a verified model upgrade achieves >= {min_sustained} consecutive done runs with 100% green verify, 0 review rework, and 0 {clean_code} signals"
                );
                let experience_markdown = render_experience_markdown(
                    &lesson_id,
                    &cue,
                    &clean_action,
                    &clean_evidence,
                    Some(&counter_evidence),
                    &remove_when,
                    model_observed.as_deref(),
                );
                let default_id = format!(
                    "prop_{}",
                    short_hash(&format!(
                        "lx_draft|{project_id}|{lesson_id}|{clean_evidence}"
                    ))
                );
                let merged = merge_reinforcement(
                    default_id,
                    &group.evidences,
                    group.report_count,
                    existing_ref,
                );
                attach_proposal_lifecycle_fields(
                    json!({
                        "proposalId": merged.proposal_id,
                        "kind": "lx_experience_draft",
                        "deviceClass": "B",
                        "routingTarget": "human_review_candidate",
                        "applyCandidate": true,
                        "proposalStatus": "proposed",
                        "reviewStatus": review_status,
                        "effectVerified": false,
                        "severity": rec.severity,
                        "category": clean_cat,
                        "recommendationCode": clean_code,
                        "targetSurface": clean_surface,
                        "lessonId": lesson_id,
                        "targetLessonPath": target_lesson_path,
                        "cue": cue,
                        "triggerCondition": cue,
                        "lesson": clean_action,
                        "summarySentence": clean_action,
                        "evidence": clean_evidence,
                        "counterEvidence": counter_evidence,
                        "evidenceHistory": merged.history,
                        "recurrenceCount": merged.recurrence_count,
                        "reinforcedFromProposalId": merged.reinforced_from,
                        "scope": scope,
                        "sourceRunIds": source_run_ids,
                        "removeWhen": remove_when,
                        "modelObserved": model_observed,
                        "modelObservedUnknown": model_observed.is_none(),
                        "experienceMarkdown": experience_markdown,
                        "requiresHumanApproval": true,
                        "requiresNonAuthorReviewer": true,
                        "autoApplied": false,
                        "mutatesLedger": false,
                        "mutatesRunInput": false,
                        "mutatesTreatmentDigest": false,
                        "maxAllowedStage": "proposed",
                        "provenance": provenance_label,
                    }),
                    &merged,
                    existing_ref,
                    review_status,
                )
            }
        };
        proposals.push(proposal);
    }

    if is_ledger_provenance
        && let Some(ref current_model) = model_observed
        && !validated_lessons.is_empty()
        && is_clean_post_upgrade_green_streak(
            report,
            current_model,
            &ctx.verified_run_models,
            min_sustained,
        )
    {
        let active_codes: HashSet<String> = report
            .recommendations
            .iter()
            .map(|r| sanitize_line(&r.code))
            .collect();
        let active_categories: HashSet<String> = report
            .recommendations
            .iter()
            .map(|r| sanitize_line(&r.category).to_ascii_lowercase())
            .collect();
        let current_lower = current_model.to_ascii_lowercase();
        for lesson in &validated_lessons {
            if lesson.attached_at_model.to_ascii_lowercase() == current_lower
                || active_categories.contains(&lesson.category)
                || lesson
                    .related_codes
                    .iter()
                    .any(|c| active_codes.contains(c))
            {
                continue;
            }
            let evidence = format!(
                "Verified post-upgrade streak on {current_model} (attached at {}): {} done runs, {}/{} green verify, 0 rework, 0 drift",
                lesson.attached_at_model,
                report.outcomes.done,
                report.verify.green,
                report.verify.total
            );
            let trigger_condition = format!(
                "When attached lesson {} ({}, attached at {}) reaches >= {min_sustained} clean done runs on {current_model} with 0 active related recommendations",
                lesson.lesson_id, lesson.category, lesson.attached_at_model
            );
            let summary_sentence = format!(
                "Propose detaching {} after verified post-upgrade clean streak on {current_model}",
                lesson.lesson_id
            );
            let remove_when = format!(
                "Close subtraction proposal if {} regressions or related signals ({}) recur before or after detach",
                lesson.category,
                lesson.related_codes.join(", ")
            );
            let proposal_id = format!(
                "prop_{}",
                short_hash(&format!(
                    "subtract|{project_id}|{}|{current_lower}",
                    lesson.lesson_id
                ))
            );
            proposals.push(json!({
                "proposalId": proposal_id,
                "kind": "subtract_lx_skill",
                "deviceClass": "B",
                "routingTarget": "human_review_candidate",
                "applyCandidate": true,
                "proposalStatus": "proposed",
                "reviewStatus": "pending_human_review",
                "effectVerified": false,
                "severity": "low",
                "category": lesson.category,
                "lessonId": lesson.lesson_id,
                "triggerCondition": trigger_condition,
                "summarySentence": summary_sentence,
                "removeWhen": remove_when,
                "attachedAtModel": lesson.attached_at_model,
                "currentModelObserved": current_model,
                "modelObserved": current_model,
                "sustainedDoneRuns": report.outcomes.done,
                "evidence": evidence,
                "counterEvidence": counter_evidence,
                "scope": scope,
                "sourceRunIds": source_run_ids,
                "suggestedHumanCommand": format!("af skill detach {}", lesson.lesson_id),
                "requiresHumanApproval": true,
                "requiresNonAuthorReviewer": true,
                "autoApplied": false,
                "mutatesLedger": false,
                "mutatesRunInput": false,
                "mutatesTreatmentDigest": false,
                "maxAllowedStage": "proposed",
                "provenance": "ledger",
            }));
        }
    }

    proposals.sort_by(|left, right| {
        let lk = left.get("kind").and_then(Value::as_str).unwrap_or("");
        let rk = right.get("kind").and_then(Value::as_str).unwrap_or("");
        kind_rank(lk)
            .cmp(&kind_rank(rk))
            .then_with(|| {
                let ls = left
                    .get("severity")
                    .and_then(Value::as_str)
                    .unwrap_or("low");
                let rs = right
                    .get("severity")
                    .and_then(Value::as_str)
                    .unwrap_or("low");
                severity_rank(ls).cmp(&severity_rank(rs))
            })
            .then_with(|| {
                let lkey = sort_key(left);
                let rkey = sort_key(right);
                lkey.cmp(&rkey)
            })
            .then_with(|| {
                let lid = left.get("proposalId").and_then(Value::as_str).unwrap_or("");
                let rid = right
                    .get("proposalId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                lid.cmp(rid)
            })
    });

    Ok(json!({
        "schemaVersion": "af-retro-proposals/1",
        "format": "af-retro-proposals/1",
        "projectId": project_id,
        "sourceFormat": "af-retro/1",
        "provenance": provenance_label,
        "readOnly": true,
        "llmCallsUsed": 0,
        "runsAnalyzed": report.runs_analyzed,
        "modelObserved": model_observed,
        "metricsSummary": metrics_summary,
        "observationsSummary": observations_summary,
        "lifecycleStages": ["observation", "hypothesis", "verification", "apply"],
        "currentPhase": "hypothesis",
        "autoDeployBlocked": true,
        "judgmentHeld": false,
        "holdReasons": [],
        "maxAllowedStage": "proposed",
        "mutatesRunInput": false,
        "mutatesLedger": false,
        "mutatesTreatmentDigest": false,
        "mutatesEvalCriteria": false,
        "proposals": proposals,
    }))
}

fn sort_key(proposal: &Value) -> String {
    if proposal.get("kind").and_then(Value::as_str) == Some("subtract_lx_skill") {
        return proposal
            .get("lessonId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    }
    let code = proposal
        .get("recommendationCode")
        .and_then(Value::as_str)
        .unwrap_or("");
    let cat = proposal
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or("");
    format!("{code}:{cat}")
}

pub fn evaluate_retro_proposal_review(
    input: &RetroProposalReviewInput,
) -> RetroProposalReviewResult {
    let proposal_id = sanitize_line(&input.proposal.proposal_id);
    let author_id = sanitize_line(&input.author_id);
    let reviewer_id = sanitize_line(&input.reviewer_id);

    let make = |allowed: bool,
                verdict: &'static str,
                code: &'static str,
                resulting_status: &'static str,
                message: String| RetroProposalReviewResult {
        allowed,
        verdict,
        code,
        proposal_id: proposal_id.clone(),
        resulting_status,
        max_allowed_stage: "proposed",
        mutates_run_input: false,
        mutates_ledger: false,
        mutates_treatment_digest: false,
        mutates_eval_criteria: false,
        message,
    };

    if !is_valid_proposal_id(&proposal_id) || author_id.is_empty() || reviewer_id.is_empty() {
        return make(
            false,
            "inconclusive",
            "invalid_reviewer_or_author",
            "held_for_evidence",
            "Proposal review requires valid proposalId, authorId, and reviewerId".to_string(),
        );
    }
    if author_id.eq_ignore_ascii_case(&reviewer_id) {
        return make(
            false,
            "inconclusive",
            "self_approval_forbidden",
            "held_for_evidence",
            "Proposal author cannot approve or review their own proposal".to_string(),
        );
    }

    let target_stage = input.target_stage.as_deref().unwrap_or("proposed");
    if target_stage != "proposed" {
        return make(
            false,
            "inconclusive",
            "stage_locked_before_m7_g7",
            "proposed",
            format!(
                "Stage {target_stage} is forbidden before M7/G7 runner isolation and separate approval"
            ),
        );
    }

    if normalize_model_id(input.model_observed.as_deref()).is_none() {
        return make(
            false,
            "inconclusive",
            "model_observed_missing",
            "held_for_evidence",
            "Missing or empty model_observed forces inconclusive review hold (fail-closed)"
                .to_string(),
        );
    }

    let Some(proposal_class) = normalize_device_class(&input.proposal.device_class) else {
        return make(
            false,
            "inconclusive",
            "invalid_review_input",
            "held_for_evidence",
            "Device class must be one of A, J, B, unknown".to_string(),
        );
    };
    let Some(confirmed_class) = normalize_device_class(&input.confirmed_device_class) else {
        return make(
            false,
            "inconclusive",
            "invalid_review_input",
            "held_for_evidence",
            "Device class must be one of A, J, B, unknown".to_string(),
        );
    };

    if confirmed_class != proposal_class {
        return make(
            false,
            "inconclusive",
            "device_class_confirmation_mismatch",
            "held_for_evidence",
            "Non-author reviewer must confirm matching A/J/B/unknown surface classification"
                .to_string(),
        );
    }

    if matches!(proposal_class, "A" | "unknown") && input.decision == "approve_draft" {
        return make(
            false,
            "inconclusive",
            "class_a_or_unknown_must_route_to_defect",
            "routed_to_defect",
            "Class A or unclassified proposals must be routed to defect or design-change review"
                .to_string(),
        );
    }

    if proposal_class == "J"
        && input.decision == "approve_draft"
        && input.intent.as_deref() == Some("apply_candidate")
    {
        return make(
            false,
            "inconclusive",
            "class_j_text_proposal_only",
            "proposed",
            "Class J verifier/judge surfaces allow text proposals only".to_string(),
        );
    }

    let resulting_status = match input.decision.as_str() {
        "reject" => "rejected",
        "route_to_defect" => "routed_to_defect",
        "request_more_evidence" => "held_for_evidence",
        "approve_draft" => "proposed",
        _ => {
            return make(
                false,
                "inconclusive",
                "invalid_review_input",
                "held_for_evidence",
                format!("Unsupported review decision: {}", input.decision),
            );
        }
    };

    make(
        true,
        "reviewed",
        "review_recorded",
        resulting_status,
        "Non-author human review recorded without mutating run inputs or ledger".to_string(),
    )
}

pub(crate) fn normalize_device_class(raw: &str) -> Option<&'static str> {
    match sanitize_line(raw).to_ascii_lowercase().as_str() {
        "a" | "class_a" => Some("A"),
        "j" | "class_j" => Some("J"),
        "b" | "class_b" => Some("B"),
        "unknown" => Some("unknown"),
        _ => None,
    }
}

fn sanitize_safe_identifier(raw: &str, field_name: &str) -> Result<String, RetroProposalError> {
    let cleaned = sanitize_line(raw);
    if cleaned.is_empty() || cleaned != raw.trim() {
        return Err(RetroProposalError::new(
            "invalid_incident_cohort",
            format!("Field {field_name} contains disallowed control or bidi characters"),
        ));
    }
    Ok(cleaned)
}

pub fn link_incident_cohort(
    input: &IncidentCohortLinkageInput,
) -> Result<Value, RetroProposalError> {
    let project_id = input.project_id.trim();
    if !is_valid_project_id(project_id) {
        return Err(RetroProposalError::new(
            "invalid_project_id",
            format!(
                "Invalid projectId for incident cohort linkage: {}",
                input.project_id
            ),
        ));
    }
    if input.cohort_scope != "all_started_runs" {
        return Err(RetroProposalError::new(
            "invalid_incident_cohort",
            "cohortScope must be 'all_started_runs'",
        ));
    }
    if input.started_runs.len() as u64 != input.total_started_runs {
        return Err(RetroProposalError::new(
            "incomplete_started_run_cohort",
            format!(
                "Started-run cohort must include all started runs ({}), not a filtered subset ({})",
                input.total_started_runs,
                input.started_runs.len()
            ),
        ));
    }

    let mut run_ids: HashSet<String> = HashSet::new();
    let mut done = 0u64;
    let mut aborted = 0u64;
    let mut active = 0u64;
    for run in &input.started_runs {
        let clean_run_id = sanitize_safe_identifier(&run.run_id, "runId")?;
        if !run_ids.insert(clean_run_id.clone()) {
            return Err(RetroProposalError::new(
                "duplicate_started_run",
                format!("Duplicate runId in started-run cohort: {clean_run_id}"),
            ));
        }
        match run.status.as_str() {
            "done" => done += 1,
            "aborted" => aborted += 1,
            "active" => active += 1,
            other => {
                return Err(RetroProposalError::new(
                    "invalid_incident_cohort",
                    format!("Invalid run status in cohort: {other}"),
                ));
            }
        }
    }

    let mut seen_incidents: HashSet<String> = HashSet::new();
    let mut linked_run_ids: HashSet<String> = HashSet::new();
    let mut confirmed_incident_run_ids: HashSet<String> = HashSet::new();
    let mut confirmed_issues: HashSet<String> = HashSet::new();
    let mut regression_tests: HashSet<String> = HashSet::new();
    let mut linked_prs: HashSet<String> = HashSet::new();

    let eligible_runs: BTreeSet<_> = input
        .started_runs
        .iter()
        .filter(|run| matches!(run.status.as_str(), "done" | "aborted") && run.verify_error == 0)
        .map(|run| run.run_id.trim())
        .collect();
    let mut groups: BTreeMap<(&str, &str), BTreeSet<String>> = BTreeMap::new();
    let mut excluded_candidates = 0usize;
    let mut confirmed_recurrence_count = 0u64;
    let mut misclassified_or_duplicate_count = 0u64;
    let mut unobserved_count = 0u64;
    let mut unconfirmed_count = 0u64;
    let mut unmatched_run_incident_count = 0u64;

    for incident in &input.incidents {
        let clean_incident_id = sanitize_safe_identifier(&incident.incident_id, "incidentId")?;
        let clean_run_id = sanitize_safe_identifier(&incident.run_id, "incident.runId")?;
        if !seen_incidents.insert(clean_incident_id.clone()) {
            return Err(RetroProposalError::new(
                "duplicate_incident",
                format!("Duplicate incidentId in cohort linkage: {clean_incident_id}"),
            ));
        }
        if !run_ids.contains(&clean_run_id) {
            unmatched_run_incident_count += 1;
            continue;
        }
        if !incident.owner_confirmed {
            unconfirmed_count += 1;
            continue;
        }
        linked_run_ids.insert(clean_run_id.clone());
        match incident.classification.as_str() {
            "confirmed_recurrence" => {
                confirmed_recurrence_count += 1;
                match (
                    incident.linked_issue_id.as_deref().map(str::trim),
                    incident.linked_regression_test_id.as_deref().map(str::trim),
                ) {
                    (Some(issue), Some(test))
                        if is_valid_project_id(issue)
                            && is_valid_project_id(test)
                            && eligible_runs.contains(clean_run_id.as_str()) =>
                    {
                        groups
                            .entry((issue, test))
                            .or_default()
                            .insert(clean_run_id.clone());
                    }
                    _ => excluded_candidates += 1,
                }
                confirmed_incident_run_ids.insert(clean_run_id);
                if let Some(issue) = &incident.linked_issue_id {
                    confirmed_issues.insert(sanitize_safe_identifier(issue, "linkedIssueId")?);
                }
                if let Some(test_id) = &incident.linked_regression_test_id {
                    regression_tests
                        .insert(sanitize_safe_identifier(test_id, "linkedRegressionTestId")?);
                }
                if let Some(pr_id) = &incident.linked_pr_id {
                    linked_prs.insert(sanitize_safe_identifier(pr_id, "linkedPrId")?);
                }
            }
            "misclassified" | "duplicate" => {
                misclassified_or_duplicate_count += 1;
            }
            "unobserved" => {
                unobserved_count += 1;
            }
            other => {
                return Err(RetroProposalError::new(
                    "invalid_incident_cohort",
                    format!("Invalid incident classification: {other}"),
                ));
            }
        }
    }

    let mut verified_deployed_set: BTreeSet<String> = BTreeSet::new();
    if let Some(deployed) = &input.deployed_sample_run_ids {
        for run_id in deployed {
            let clean = sanitize_safe_identifier(run_id, "deployedSampleRunIds")?;
            if run_ids.contains(&clean) {
                verified_deployed_set.insert(clean);
            }
        }
    }

    struct CohortBucketStats {
        run_count: u64,
        terminal_run_count: u64,
        done_count: u64,
        aborted_count: u64,
        active_count: u64,
        failed_run_count: u64,
        incident_run_count: u64,
        failure_rate: Option<f64>,
        incident_rate: Option<f64>,
    }

    let compute_bucket = |is_after: bool| {
        let mut run_count = 0u64;
        let mut terminal_run_count = 0u64;
        let mut done_count = 0u64;
        let mut aborted_count = 0u64;
        let mut active_count = 0u64;
        let mut failed_run_count = 0u64;
        let mut incident_run_count = 0u64;
        for run in &input.started_runs {
            let clean_id = run.run_id.trim();
            if verified_deployed_set.contains(clean_id) != is_after {
                continue;
            }
            run_count += 1;
            let is_terminal = matches!(run.status.as_str(), "done" | "aborted");
            if run.status == "done" {
                done_count += 1;
            } else if run.status == "aborted" {
                aborted_count += 1;
            } else if run.status == "active" {
                active_count += 1;
            }
            if is_terminal {
                terminal_run_count += 1;
                if run.status == "aborted"
                    || (run.status == "done" && (run.verify_failed > 0 || run.verify_error > 0))
                {
                    failed_run_count += 1;
                }
                if confirmed_incident_run_ids.contains(clean_id) {
                    incident_run_count += 1;
                }
            }
        }
        let failure_rate = if terminal_run_count > 0 {
            Some(failed_run_count as f64 / terminal_run_count as f64)
        } else {
            None
        };
        let incident_rate = if terminal_run_count > 0 {
            Some(incident_run_count as f64 / terminal_run_count as f64)
        } else {
            None
        };
        CohortBucketStats {
            run_count,
            terminal_run_count,
            done_count,
            aborted_count,
            active_count,
            failed_run_count,
            incident_run_count,
            failure_rate,
            incident_rate,
        }
    };
    let before = compute_bucket(false);
    let after = compute_bucket(true);
    let comparable = before.terminal_run_count > 0 && after.terminal_run_count > 0;
    let delta_failure_rate = match (before.failure_rate, after.failure_rate) {
        (Some(b), Some(a)) => Some(a - b),
        _ => None,
    };
    let delta_incident_rate = match (before.incident_rate, after.incident_rate) {
        (Some(b), Some(a)) => Some(a - b),
        _ => None,
    };

    let candidates: Vec<Value> = groups
        .into_iter()
        .filter(|(_, runs)| runs.len() >= 2)
        .map(|((issue, test), runs)| {
            let deployed = runs.intersection(&verified_deployed_set).count();
            json!({"issueId":issue,"regressionTestId":test,"distinctTerminalRuns":runs.len(),
                "inDeployedSample":deployed,"outsideDeployedSample":runs.len()-deployed})
        })
        .collect();
    let verified_deployed: Vec<String> = verified_deployed_set.into_iter().collect();
    let effect_status = if after.terminal_run_count == 0 {
        "unverified_no_deployed_sample"
    } else {
        "observed_pending_controlled_eval"
    };

    Ok(json!({
        "format": "af-retro-incident-cohort/1",
        "projectId": project_id,
        "readOnly": true,
        "lifecyclePhase": "verification",
        "autoDeployBlocked": true,
        "startedRunCohort": {
            "totalStarted": input.started_runs.len(),
            "done": done,
            "aborted": aborted,
            "active": active,
            "includesNonDoneRuns": aborted > 0 || active > 0,
            "linkedRunCount": linked_run_ids.len(),
        },
        "regressionReview":{
            "requiresHumanReview":true,
            "excludedConfirmedIncidents":excluded_candidates,
            "candidates":candidates,
        },
        "incidentBreakdown": {
            "confirmedRecurrenceCount": confirmed_recurrence_count,
            "misclassifiedOrDuplicateCount": misclassified_or_duplicate_count,
            "unobservedCount": unobserved_count,
            "unconfirmedCount": unconfirmed_count,
            "unmatchedRunIncidentCount": unmatched_run_incident_count,
        },
        "failureRateComparison": {
            "comparable": comparable,
            "before": {
                "runCount": before.run_count,
                "terminalRunCount": before.terminal_run_count,
                "doneRunCount": before.done_count,
                "abortedRunCount": before.aborted_count,
                "activeRunCount": before.active_count,
                "failedRunCount": before.failed_run_count,
                "confirmedIncidentRunCount": before.incident_run_count,
                "failureRate": before.failure_rate,
                "incidentRate": before.incident_rate,
            },
            "after": {
                "runCount": after.run_count,
                "terminalRunCount": after.terminal_run_count,
                "doneRunCount": after.done_count,
                "abortedRunCount": after.aborted_count,
                "activeRunCount": after.active_count,
                "failedRunCount": after.failed_run_count,
                "confirmedIncidentRunCount": after.incident_run_count,
                "failureRate": after.failure_rate,
                "incidentRate": after.incident_rate,
            },
            "deltaFailureRate": delta_failure_rate,
            "deltaIncidentRate": delta_incident_rate,
        },
        "linkedArtifacts": {
            "confirmedIssueCount": confirmed_issues.len(),
            "regressionTestCount": regression_tests.len(),
            "prCount": linked_prs.len(),
            "countsAreNotEffectProof": true,
        },
        "deployedSample": {
            "deployedRunCount": verified_deployed.len(),
            "verifiedDeployedRunIds": verified_deployed,
        },
        "effectStatus": effect_status,
        "effectVerified": false,
        "effectDeclared": false,
        "maxAllowedStage": "proposed",
        "mutatesRunInput": false,
        "mutatesLedger": false,
        "mutatesTreatmentDigest": false,
        "mutatesEvalCriteria": false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    mod interventions;

    fn sample_retro_json(recommendations: Value) -> Value {
        json!({
            "format": "af-retro/1",
            "read_only": true,
            "run": null,
            "runs_analyzed": 2,
            "outcomes": {
                "done": 2,
                "aborted": 0,
                "active": 0,
                "blocked_events": 0,
                "task_failures": 0,
                "provider_errors": 0
            },
            "verify": {
                "total": 2,
                "green": 2,
                "failed": 0,
                "error": 0,
                "unavailable": 0,
                "incomplete": 0,
                "invalid": 0,
                "flaky": 0,
                "contract_broken": 0,
                "test_first": 0,
                "failing_gates": {}
            },
            "cost": {
                "calls": 4,
                "usd": 0.42,
                "known_usd": 0.42,
                "usd_missing": 0,
                "effort_drift_calls": 0,
                "effort_unknown_calls": 0,
                "model_drift_calls": 0
            },
            "review": {
                "total": 2,
                "approve": 2,
                "request_changes": 0,
                "unavailable": 0,
                "rework_renders": 0,
                "ungrounded_findings": 0,
                "partial_or_failed_coverage": 0,
                "limit_reached": 0,
                "max_request_changes_per_run": 0
            },
            "skills": {
                "renders": 2,
                "budget_over_renders": 0,
                "truncated_renders": 0,
                "total_render_bytes": 512,
                "total_skill_bytes": 128,
                "skipped_skill_events": 0,
                "skill_reads": 1,
                "full_reads": 1,
                "partial_reads": 0,
                "duplicate_reads": 0,
                "top_read_files": []
            },
            "runs": [
                {
                    "run": "run-1",
                    "composition": "default",
                    "model_observed": "model-a",
                    "status": "done",
                    "verify_total": 1,
                    "verify_failed": 0,
                    "verify_error": 0,
                    "verify_unavailable": 0,
                    "verify_incomplete": 0,
                    "verify_invalid": 0,
                    "verify_flaky": 0,
                    "review_request_changes": 0,
                    "rework_renders": 0,
                    "calls": 2,
                    "known_usd": 0.21,
                    "usd_missing": 0,
                    "effort_drift_calls": 0,
                    "skill_reads": 1,
                    "duplicate_skill_reads": 0,
                    "budget_over_renders": 0
                },
                {
                    "run": "run-2",
                    "composition": "default",
                    "model_observed": "model-a",
                    "status": "done",
                    "verify_total": 1,
                    "verify_failed": 0,
                    "verify_error": 0,
                    "verify_unavailable": 0,
                    "verify_incomplete": 0,
                    "verify_invalid": 0,
                    "verify_flaky": 0,
                    "review_request_changes": 0,
                    "rework_renders": 0,
                    "calls": 2,
                    "known_usd": 0.21,
                    "usd_missing": 0,
                    "effort_drift_calls": 0,
                    "skill_reads": 0,
                    "duplicate_skill_reads": 0,
                    "budget_over_renders": 0
                }
            ],
            "recommendations": recommendations
        })
    }

    #[test]
    fn projects_all_four_proposal_kinds_deterministically_with_zero_llm_calls() {
        let report_val = sample_retro_json(json!([
            {
                "code": "auth_scope_leak",
                "severity": "high",
                "category": "security",
                "targetSurface": "auth",
                "evidence": "Token leaked in log",
                "action": "Harden redaction gate"
            },
            {
                "code": "verify_flaky_gate",
                "severity": "medium",
                "category": "verify",
                "targetSurface": "gates",
                "evidence": "2 flaky runs",
                "action": "Stabilize test fixture"
            },
            {
                "code": "skill_budget_trim",
                "severity": "low",
                "category": "skills",
                "targetSurface": "skills",
                "evidence": "Repeated redundant reads",
                "action": "Keep skill prompt concise"
            }
        ]));
        let report = parse_af_retro_value(&report_val).expect("parse report");
        let ctx = RetroProposalContext {
            project_id: "proj-alpha".to_string(),
            provenance: "ledger",
            model_observed: Some("model-a".to_string()),
            attached_lessons: vec![AttachedLxLesson {
                lesson_id: "lx-old-workaround".to_string(),
                attached_at_model: "model-b".to_string(),
                category: "prompt_aid".to_string(),
                related_codes: vec!["legacy_prompt_bug".to_string()],
            }],
            min_sustained_done_runs_for_subtraction: Some(2),
            ..Default::default()
        };

        let first = project_retro_proposals(&report, &ctx).expect("first projection");
        let second = project_retro_proposals(&report, &ctx).expect("second projection");
        assert_eq!(first, second);
        assert_eq!(first["schemaVersion"], "af-retro-proposals/1");
        assert_eq!(first["llmCallsUsed"], 0);
        assert_eq!(first["maxAllowedStage"], "proposed");
        assert_eq!(first["mutatesRunInput"], false);
        assert_eq!(first["mutatesLedger"], false);
        assert_eq!(first["mutatesTreatmentDigest"], false);
        assert_eq!(first["mutatesEvalCriteria"], false);

        let proposals = first["proposals"].as_array().expect("proposals array");
        assert_eq!(proposals.len(), 4);
        assert_eq!(proposals[0]["kind"], "defect_or_design_change");
        assert_eq!(proposals[0]["deviceClass"], "A");
        assert_eq!(proposals[1]["kind"], "gate_first_note");
        assert_eq!(proposals[1]["deviceClass"], "J");
        assert_eq!(proposals[2]["kind"], "lx_experience_draft");
        assert_eq!(proposals[2]["deviceClass"], "B");
        assert!(
            proposals[2]["targetLessonPath"]
                .as_str()
                .expect("targetLessonPath")
                .starts_with(".agent-flow/lessons/lx-")
        );
        assert_eq!(proposals[3]["kind"], "subtract_lx_skill");
        assert_eq!(
            proposals[3]["suggestedHumanCommand"],
            "af skill detach lx-old-workaround"
        );
    }

    #[test]
    fn missing_model_observed_forces_inconclusive_hold() {
        let report_val = sample_retro_json(json!([
            {
                "code": "skill_budget_trim",
                "severity": "low",
                "category": "skills",
                "targetSurface": "skills",
                "evidence": "Repeated reads",
                "action": "Trim instructions"
            }
        ]));
        let report = parse_af_retro_value(&report_val).expect("parse");
        let projected = project_retro_proposals(
            &report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                model_observed: None,
                ..Default::default()
            },
        )
        .expect("project");
        assert_eq!(projected["proposals"][0]["reviewStatus"], "inconclusive");
        assert_eq!(projected["proposals"][0]["modelObservedUnknown"], true);

        let review = evaluate_retro_proposal_review(&RetroProposalReviewInput {
            proposal: RetroProposalReviewProposalRef {
                proposal_id: "prop_123456".to_string(),
                device_class: "B".to_string(),
            },
            confirmed_device_class: "B".to_string(),
            author_id: "alice".to_string(),
            reviewer_id: "bob".to_string(),
            decision: "approve_draft".to_string(),
            intent: None,
            target_stage: Some("proposed".to_string()),
            model_observed: None,
        });
        assert!(!review.allowed);
        assert_eq!(review.verdict, "inconclusive");
        assert_eq!(review.code, "model_observed_missing");
        assert_eq!(review.resulting_status, "held_for_evidence");
    }

    #[test]
    fn review_blocks_self_approval_and_g7_stage_promotion() {
        let gated = evaluate_retro_proposal_review(&RetroProposalReviewInput {
            proposal: RetroProposalReviewProposalRef {
                proposal_id: "prop_123456".to_string(),
                device_class: "B".to_string(),
            },
            confirmed_device_class: "B".to_string(),
            author_id: "alice".to_string(),
            reviewer_id: "bob".to_string(),
            decision: "approve_draft".to_string(),
            intent: None,
            target_stage: Some("staged".to_string()),
            model_observed: Some("model-a".to_string()),
        });
        assert!(!gated.allowed);
        assert_eq!(gated.code, "stage_locked_before_m7_g7");

        let self_review = evaluate_retro_proposal_review(&RetroProposalReviewInput {
            proposal: RetroProposalReviewProposalRef {
                proposal_id: "prop_123456".to_string(),
                device_class: "B".to_string(),
            },
            confirmed_device_class: "B".to_string(),
            author_id: "alice".to_string(),
            reviewer_id: "Alice".to_string(),
            decision: "approve_draft".to_string(),
            intent: None,
            target_stage: Some("proposed".to_string()),
            model_observed: Some("model-a".to_string()),
        });
        assert!(!self_review.allowed);
        assert_eq!(self_review.code, "self_approval_forbidden");
    }

    #[test]
    fn client_provenance_forces_inconclusive_and_blocks_subtraction() {
        let report_val = sample_retro_json(json!([
            {
                "code": "skill_budget_trim",
                "severity": "low",
                "category": "skills",
                "targetSurface": "skills",
                "evidence": "Repeated reads",
                "action": "Trim instructions"
            }
        ]));
        let report = parse_af_retro_value(&report_val).expect("parse");
        let projected = project_retro_proposals(
            &report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                provenance: "client",
                model_observed: Some("model-a".to_string()),
                attached_lessons: vec![AttachedLxLesson {
                    lesson_id: "lx-old-workaround".to_string(),
                    attached_at_model: "model-b".to_string(),
                    category: "prompt_aid".to_string(),
                    related_codes: vec!["legacy_prompt_bug".to_string()],
                }],
                min_sustained_done_runs_for_subtraction: Some(2),
                ..Default::default()
            },
        )
        .expect("project client");
        assert_eq!(projected["provenance"], "client");
        assert_eq!(projected["modelObserved"], Value::Null);
        let proposals = projected["proposals"].as_array().expect("proposals");
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0]["provenance"], "client");
        assert_eq!(proposals[0]["reviewStatus"], "inconclusive");
        assert_eq!(proposals[0]["modelObserved"], Value::Null);
    }

    #[test]
    fn sc7_sandbox_failure_disqualifies_arm_and_run_even_with_green_verdict() {
        let base_recs = json!([
            {
                "code": "skill_budget_trim",
                "severity": "low",
                "category": "skills",
                "targetSurface": "skills",
                "evidence": "Repeated reads",
                "action": "Trim instructions"
            }
        ]);
        let ctx = RetroProposalContext {
            project_id: "proj-alpha".to_string(),
            provenance: "ledger",
            model_observed: Some("model-a".to_string()),
            min_comparable_runs: Some(1),
            ..Default::default()
        };

        let mut run_failed_val = sample_retro_json(base_recs.clone());
        run_failed_val["runs"][0]["sandbox_failure"] = json!(true);
        run_failed_val["observations"] = json!({
            "confirmed_started_runs": 2,
            "comparability": { "status": "comparable", "reason": "matched_arm" },
            "cohorts": [
                { "treatment_digest": "td-control", "runs_started": 1, "done": 1, "aborted": 0, "active": 0 },
                { "treatment_digest": "td-treatment", "runs_started": 1, "done": 1, "aborted": 0, "active": 0 }
            ]
        });
        let run_failed_report = parse_af_retro_value(&run_failed_val).expect("parse run failed");
        let run_failed_proj =
            project_retro_proposals(&run_failed_report, &ctx).expect("project run failed");
        assert_eq!(run_failed_proj["judgmentHeld"], true);
        assert_eq!(
            run_failed_proj["metricsSummary"]["disqualifiedSandboxFailureRuns"],
            1
        );
        assert_eq!(run_failed_proj["metricsSummary"]["comparableRuns"], 1);
        assert!(
            run_failed_proj["holdReasons"]
                .as_array()
                .expect("holdReasons")
                .iter()
                .any(|r| r
                    .as_str()
                    .is_some_and(|s| s.starts_with("sandbox_failure_disqualified:")))
        );
        assert_eq!(
            run_failed_proj["proposals"]
                .as_array()
                .expect("proposals")
                .len(),
            0
        );

        let mut cohort_failed_val = sample_retro_json(base_recs.clone());
        cohort_failed_val["observations"] = json!({
            "confirmed_started_runs": 2,
            "comparability": { "status": "comparable", "reason": "matched_arm" },
            "cohorts": [
                { "treatment_digest": "td-control", "runs_started": 1, "done": 1, "aborted": 0, "active": 0 },
                {
                    "treatment_digest": "td-treatment",
                    "environment": { "sandbox_failure": true },
                    "runs_started": 1,
                    "done": 1,
                    "aborted": 0,
                    "active": 0
                }
            ]
        });
        let cohort_failed_report =
            parse_af_retro_value(&cohort_failed_val).expect("parse cohort failed");
        let cohort_failed_proj =
            project_retro_proposals(&cohort_failed_report, &ctx).expect("project cohort failed");
        assert_eq!(cohort_failed_proj["judgmentHeld"], true);
        assert_eq!(
            cohort_failed_proj["observationsSummary"]["sandboxFailureCohorts"],
            1
        );
        assert_eq!(
            cohort_failed_proj["observationsSummary"]["sandboxFailureDisqualified"],
            true
        );
        assert!(
            cohort_failed_proj["holdReasons"]
                .as_array()
                .expect("holdReasons")
                .iter()
                .any(|r| r
                    .as_str()
                    .is_some_and(|s| s.contains("sandbox_failure_disqualified")
                        && s.contains("td-treatment")))
        );
        assert_eq!(
            cohort_failed_proj["proposals"]
                .as_array()
                .expect("proposals")
                .len(),
            0
        );

        let mut clean_val = sample_retro_json(base_recs);
        clean_val["observations"] = json!({
            "confirmed_started_runs": 2,
            "comparability": { "status": "comparable", "reason": "matched_arm" },
            "cohorts": [
                { "treatment_digest": "td-control", "runs_started": 1, "done": 1, "aborted": 0, "active": 0 },
                { "treatment_digest": "td-treatment", "runs_started": 1, "done": 1, "aborted": 0, "active": 0 }
            ]
        });
        let clean_report = parse_af_retro_value(&clean_val).expect("parse clean");
        let clean_proj = project_retro_proposals(&clean_report, &ctx).expect("project clean");
        assert_eq!(clean_proj["judgmentHeld"], false);
        assert_eq!(
            clean_proj["proposals"].as_array().expect("proposals").len(),
            1
        );
    }

    #[test]
    fn review_normalizes_class_b_and_cohort_excludes_active_runs_from_comparable_rates() {
        let ok_b = evaluate_retro_proposal_review(&RetroProposalReviewInput {
            proposal: RetroProposalReviewProposalRef {
                proposal_id: "prop_cb1".to_string(),
                device_class: "class_b".to_string(),
            },
            confirmed_device_class: "B".to_string(),
            author_id: "system:review_cap".to_string(),
            reviewer_id: "desktop_owner:local-human".to_string(),
            decision: "approve_draft".to_string(),
            intent: None,
            target_stage: Some("proposed".to_string()),
            model_observed: Some("model-a".to_string()),
        });
        assert!(ok_b.allowed);
        assert_eq!(ok_b.code, "review_recorded");

        let ok_class_b = evaluate_retro_proposal_review(&RetroProposalReviewInput {
            proposal: RetroProposalReviewProposalRef {
                proposal_id: "prop_cb2".to_string(),
                device_class: "class_b".to_string(),
            },
            confirmed_device_class: "class_b".to_string(),
            author_id: "system:review_cap".to_string(),
            reviewer_id: "desktop_owner:local-human".to_string(),
            decision: "approve_draft".to_string(),
            intent: None,
            target_stage: Some("proposed".to_string()),
            model_observed: Some("model-a".to_string()),
        });
        assert!(ok_class_b.allowed);

        let mismatch = evaluate_retro_proposal_review(&RetroProposalReviewInput {
            proposal: RetroProposalReviewProposalRef {
                proposal_id: "prop_cb3".to_string(),
                device_class: "class_b".to_string(),
            },
            confirmed_device_class: "A".to_string(),
            author_id: "system:review_cap".to_string(),
            reviewer_id: "desktop_owner:local-human".to_string(),
            decision: "approve_draft".to_string(),
            intent: None,
            target_stage: Some("proposed".to_string()),
            model_observed: Some("model-a".to_string()),
        });
        assert!(!mismatch.allowed);
        assert_eq!(mismatch.code, "device_class_confirmation_mismatch");

        let active_only_after = link_incident_cohort(&IncidentCohortLinkageInput {
            project_id: "proj-rate".to_string(),
            cohort_scope: "all_started_runs".to_string(),
            total_started_runs: 3,
            started_runs: vec![
                StartedRunCohortEntry {
                    run_id: "r1".to_string(),
                    status: "done".to_string(),
                    started_at: "2026-12-01T00:00:00Z".to_string(),
                    model_observed: None,
                    composition: None,
                    verify_failed: 1,
                    verify_error: 0,
                },
                StartedRunCohortEntry {
                    run_id: "r2".to_string(),
                    status: "done".to_string(),
                    started_at: "2026-12-02T00:00:00Z".to_string(),
                    model_observed: None,
                    composition: None,
                    verify_failed: 0,
                    verify_error: 0,
                },
                StartedRunCohortEntry {
                    run_id: "r3".to_string(),
                    status: "active".to_string(),
                    started_at: "2026-12-03T00:00:00Z".to_string(),
                    model_observed: None,
                    composition: None,
                    verify_failed: 0,
                    verify_error: 0,
                },
            ],
            incidents: vec![],
            deployed_sample_run_ids: Some(vec!["r3".to_string()]),
        })
        .expect("cohort");
        assert_eq!(
            active_only_after["failureRateComparison"]["comparable"],
            false
        );
        assert_eq!(
            active_only_after["failureRateComparison"]["before"]["terminalRunCount"],
            2
        );
        assert_eq!(
            active_only_after["failureRateComparison"]["before"]["failedRunCount"],
            1
        );
        assert_eq!(
            active_only_after["failureRateComparison"]["before"]["failureRate"],
            0.5
        );
        assert_eq!(
            active_only_after["failureRateComparison"]["after"]["terminalRunCount"],
            0
        );
        assert_eq!(
            active_only_after["failureRateComparison"]["after"]["activeRunCount"],
            1
        );
        assert!(active_only_after["failureRateComparison"]["after"]["failureRate"].is_null());
        assert!(active_only_after["failureRateComparison"]["deltaFailureRate"].is_null());
        assert_eq!(
            active_only_after["effectStatus"],
            "unverified_no_deployed_sample"
        );
    }

    #[test]
    fn rd837_target_surface_approval_check_deduped_prior_count_and_kind_safe_legacy_key() {
        let report_val = sample_retro_json(json!([
            {
                "code": "skill_budget_trim",
                "severity": "low",
                "category": "skills",
                "targetSurface": "prompt_aid",
                "evidence": "New evidence run 2",
                "action": "Trim instructions"
            }
        ]));
        let report = parse_af_retro_value(&report_val).expect("parse");
        let baseline = project_retro_proposals(
            &report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                provenance: "ledger",
                model_observed: Some("model-a".to_string()),
                ..Default::default()
            },
        )
        .expect("baseline project");
        let base_prop = &baseline["proposals"][0];
        let base_target_path = base_prop["targetLessonPath"].as_str().unwrap().to_string();
        let base_lesson_id = base_prop["lessonId"].as_str().unwrap().to_string();
        let base_cue = base_prop["cue"].as_str().unwrap().to_string();
        let base_lesson = base_prop["lesson"].as_str().unwrap().to_string();
        let base_remove_when = base_prop["removeWhen"].as_str().unwrap().to_string();

        let make_existing =
            |target_surface: Option<&str>, author_id: Option<&str>, prior_evidence: Vec<String>| {
                ExistingRetroProposalRef {
                    proposal_id: "prop_existing_1".to_string(),
                    category: "skills".to_string(),
                    recommendation_code: "skill_budget_trim".to_string(),
                    kind: Some("lx_experience_draft".to_string()),
                    device_class: Some("B".to_string()),
                    target_surface: target_surface.map(ToString::to_string),
                    lesson_id: Some(base_lesson_id.clone()),
                    suggested_command: None,
                    author_id: author_id.map(ToString::to_string),
                    review_status: Some("reviewed".to_string()),
                    target_path: Some(base_target_path.clone()),
                    cue: Some(base_cue.clone()),
                    lesson: Some(base_lesson.clone()),
                    remove_when: Some(base_remove_when.clone()),
                    prior_evidence,
                    recurrence_count: None,
                    report_count: Some(1),
                }
            };

        let same_surface = project_retro_proposals(
            &report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                provenance: "ledger",
                model_observed: Some("model-a".to_string()),
                existing_proposals: vec![make_existing(
                    Some("prompt_aid"),
                    Some("system:af_retro"),
                    vec!["ev-1".to_string(), "ev-1".to_string(), "".to_string()],
                )],
                ..Default::default()
            },
        )
        .expect("same surface");
        assert_eq!(same_surface["proposals"][0]["reviewStatus"], "reviewed");
        assert_eq!(
            same_surface["proposals"][0]["lifecyclePhase"],
            "verification"
        );
        assert_eq!(same_surface["proposals"][0]["recurrenceCount"], 2);

        let diff_surface = project_retro_proposals(
            &report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                provenance: "ledger",
                model_observed: Some("model-a".to_string()),
                existing_proposals: vec![make_existing(
                    Some("skills"),
                    Some("system:af_retro"),
                    vec!["ev-1".to_string()],
                )],
                ..Default::default()
            },
        )
        .expect("diff surface");
        assert_eq!(
            diff_surface["proposals"][0]["reviewStatus"],
            "pending_human_review"
        );
        assert_eq!(diff_surface["proposals"][0]["lifecyclePhase"], "hypothesis");

        let missing_author = project_retro_proposals(
            &report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                provenance: "ledger",
                model_observed: Some("model-a".to_string()),
                existing_proposals: vec![make_existing(
                    Some("prompt_aid"),
                    None,
                    vec!["ev-1".to_string()],
                )],
                ..Default::default()
            },
        )
        .expect("missing author");
        assert_eq!(
            missing_author["proposals"][0]["reviewStatus"],
            "pending_human_review"
        );
        assert_eq!(
            missing_author["proposals"][0]["lifecyclePhase"],
            "hypothesis"
        );

        let multi_kind_val = sample_retro_json(json!([
            {
                "code": "shared_code",
                "severity": "low",
                "category": "skills",
                "targetSurface": "skills",
                "evidence": "Skill evidence",
                "action": "Keep skill concise"
            },
            {
                "code": "shared_code",
                "severity": "medium",
                "category": "skills",
                "targetSurface": "verify",
                "evidence": "Verify gate evidence",
                "action": "Add verify gate"
            }
        ]));
        let multi_kind_report = parse_af_retro_value(&multi_kind_val).expect("parse multi");
        let untyped_legacy = ExistingRetroProposalRef {
            proposal_id: "prop_legacy_untyped".to_string(),
            category: "skills".to_string(),
            recommendation_code: "shared_code".to_string(),
            kind: None,
            device_class: None,
            target_surface: None,
            lesson_id: None,
            suggested_command: None,
            author_id: None,
            review_status: None,
            target_path: None,
            cue: None,
            lesson: None,
            remove_when: None,
            prior_evidence: vec!["legacy-ev".to_string()],
            recurrence_count: Some(1),
            report_count: Some(1),
        };
        let projected_multi = project_retro_proposals(
            &multi_kind_report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                provenance: "ledger",
                model_observed: Some("model-a".to_string()),
                existing_proposals: vec![untyped_legacy.clone()],
                ..Default::default()
            },
        )
        .expect("project multi kind with untyped legacy");
        let multi_props = projected_multi["proposals"].as_array().unwrap();
        assert_eq!(multi_props.len(), 2);
        assert_ne!(multi_props[0]["proposalId"], multi_props[1]["proposalId"]);
        assert_ne!(multi_props[0]["proposalId"], "prop_legacy_untyped");
        assert_ne!(multi_props[1]["proposalId"], "prop_legacy_untyped");

        let gate_only_val = sample_retro_json(json!([
            {
                "code": "shared_code",
                "severity": "medium",
                "category": "skills",
                "targetSurface": "verify",
                "evidence": "Verify gate evidence",
                "action": "Add verify gate"
            }
        ]));
        let gate_only_report = parse_af_retro_value(&gate_only_val).expect("parse gate only");
        let projected_gate_only = project_retro_proposals(
            &gate_only_report,
            &RetroProposalContext {
                project_id: "proj-alpha".to_string(),
                provenance: "ledger",
                model_observed: Some("model-a".to_string()),
                existing_proposals: vec![untyped_legacy],
                ..Default::default()
            },
        )
        .expect("project gate only with untyped skills legacy");
        assert_ne!(
            projected_gate_only["proposals"][0]["proposalId"],
            "prop_legacy_untyped"
        );
    }

    mod recurrence;
}
