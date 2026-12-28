pub mod additional_signals;
pub mod backlog_signal;
pub mod coding_helpers;
pub mod coding_signals;
pub mod report_builder;
pub mod scope_guard;
pub mod universal_signals;

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use af_protocol::ImprovementInput;
use serde::{Deserialize, Serialize};

use crate::improvement_collectors::additional_signals::{
    AdditionalInput, collect_additional_signals,
};
use crate::improvement_collectors::coding_signals::{
    CodingInput, collect_coding_signals, load_scoped_code_files,
};
use crate::improvement_collectors::report_builder::{
    EvidenceVerificationContext, ReportTarget, build_unified_report,
};
use crate::improvement_collectors::scope_guard::{ByteBudget, ScopeGuard};
use crate::improvement_collectors::universal_signals::collect_universal_signals;
use crate::run_outcomes::improvement;

const USAGE: &str = "Usage: af-desk-tools collect-improvement-signals --input <request.json> [--format json|markdown|html]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImprovementScope {
    General,
    Mixed,
    Coding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateScope {
    General,
    Coding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalFamily {
    Universal,
    Coding,
    Additional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalStatus {
    Ok,
    Skipped,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    FileLine,
    DocLine,
    RunId,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRef {
    pub kind: EvidenceKind,
    pub reference: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactLevel {
    Low,
    Medium,
    High,
}

impl ImpactLevel {
    pub fn rank(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High => 3,
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Low => "낮음",
            Self::Medium => "중간",
            Self::High => "높음",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStrength {
    Speculative,
    WorthExploring,
    Strong,
}

impl EvidenceStrength {
    pub fn rank(self) -> u8 {
        match self {
            Self::Speculative => 1,
            Self::WorthExploring => 2,
            Self::Strong => 3,
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Speculative => "탐색 필요",
            Self::WorthExploring => "검토 가치 있음",
            Self::Strong => "강함",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Speculative => "Speculative",
            Self::WorthExploring => "Worth exploring",
            Self::Strong => "Strong",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffortLevel {
    Low,
    Medium,
    High,
}

impl EffortLevel {
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Low => "낮음",
            Self::Medium => "중간",
            Self::High => "높음",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectorLimits {
    pub max_files: usize,
    #[serde(default = "default_max_entries")]
    pub max_entries: usize,
    pub max_file_bytes: usize,
    pub max_total_bytes: usize,
    pub max_depth: usize,
    pub oversized_file_lines: usize,
    pub stale_doc_days: i64,
    pub stale_backlog_days: i64,
    pub slow_test_seconds: f64,
    pub slow_tool_ms: u64,
    pub slow_wait_ms: u64,
}

fn default_max_entries() -> usize {
    5_000
}

impl Default for CollectorLimits {
    fn default() -> Self {
        Self {
            max_files: 500,
            max_entries: default_max_entries(),
            max_file_bytes: 256 * 1024,
            max_total_bytes: 4 * 1024 * 1024,
            max_depth: 8,
            oversized_file_lines: 1000,
            stale_doc_days: 90,
            stale_backlog_days: 14,
            slow_test_seconds: 30.0,
            slow_tool_ms: 500,
            slow_wait_ms: 10_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySessionRecord {
    pub session_id: String,
    pub status: String,
    #[serde(default)]
    pub retry_count: usize,
    #[serde(default)]
    pub unresolved_questions: usize,
    #[serde(default)]
    pub issue_key: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunOutcomeEntry {
    pub run_id: String,
    #[serde(default = "default_run_category")]
    pub category: String,
    pub status: String,
    #[serde(default)]
    pub error_signature: Option<String>,
    #[serde(default)]
    pub retries: usize,
}

fn default_run_category() -> String {
    "run".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageEntryRecord {
    pub run_id: String,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub retries: usize,
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklogItemRecord {
    pub id: String,
    pub title: String,
    #[serde(default = "default_open_status")]
    pub status: String,
    #[serde(default = "default_general_scope")]
    pub scope: CandidateScope,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub next_action: Option<String>,
    #[serde(default)]
    pub created_at_ms: Option<i64>,
    #[serde(default)]
    pub last_activity_ms: Option<i64>,
}

fn default_open_status() -> String {
    "open".to_string()
}

fn default_general_scope() -> CandidateScope {
    CandidateScope::General
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImprovementCollectorInput {
    pub project_name: String,
    pub project_root: PathBuf,
    pub improvement_scope: ImprovementScope,
    #[serde(default)]
    pub code_scope_globs: Vec<String>,
    pub as_of_ms: i64,
    #[serde(default)]
    pub limits: CollectorLimits,
    #[serde(default)]
    pub history_sessions: Vec<HistorySessionRecord>,
    #[serde(default)]
    pub run_outcomes: Vec<RunOutcomeEntry>,
    #[serde(default)]
    pub board_json: Option<String>,
    #[serde(default)]
    pub run_summaries_json: BTreeMap<String, String>,
    #[serde(default)]
    pub run_events_jsonl: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub run_costs_json: BTreeMap<String, String>,
    #[serde(default)]
    pub improvement_input: Option<ImprovementInput>,
    #[serde(default)]
    pub usage_entries: Vec<UsageEntryRecord>,
    #[serde(default)]
    pub usage_csv: Option<String>,
    #[serde(default)]
    pub backlog_items: Vec<BacklogItemRecord>,
    #[serde(default)]
    pub extra_candidates: Vec<RawCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawCandidate {
    pub id: String,
    pub signal_key: String,
    pub scope: CandidateScope,
    pub title: String,
    pub action_kind: String,
    pub impact: ImpactLevel,
    pub recurrence_count: usize,
    pub evidence_strength: EvidenceStrength,
    pub effort: EffortLevel,
    pub evidence: Vec<EvidenceRef>,
    pub summary: String,
    pub verification: String,
    pub rollback: String,
    pub refutation_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalOutcome {
    pub key: String,
    pub family: SignalFamily,
    pub scope: CandidateScope,
    pub status: SignalStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    pub finding_count: usize,
    pub metrics: BTreeMap<String, f64>,
    pub summary_ko: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImprovementCandidate {
    pub rank: usize,
    pub id: String,
    pub signal_key: String,
    pub scope: CandidateScope,
    pub title: String,
    pub action_kind: String,
    pub impact: ImpactLevel,
    pub recurrence_count: usize,
    pub evidence_strength: EvidenceStrength,
    pub effort: EffortLevel,
    pub evidence: Vec<EvidenceRef>,
    pub summary: String,
    pub verification: String,
    pub rollback: String,
    pub refutation_verdict: String,
    pub refutation_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DroppedCandidate {
    pub id: String,
    pub signal_key: String,
    pub reason_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeBoundary {
    pub verified_scope: Vec<String>,
    pub unverified_scope: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImprovementCollectorReport {
    pub schema: String,
    pub project_name: String,
    pub as_of_ms: i64,
    pub improvement_scope: ImprovementScope,
    pub code_scope_globs: Vec<String>,
    pub read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_notice: Option<String>,
    pub summary_ko: String,
    pub requires_owner_selection: bool,
    pub max_candidates: usize,
    pub signals: Vec<SignalOutcome>,
    pub candidates: Vec<ImprovementCandidate>,
    pub dropped_candidates: Vec<DroppedCandidate>,
    pub scope_boundary: ScopeBoundary,
    pub markdown_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectorError {
    pub message: String,
}

impl CollectorError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for CollectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for CollectorError {}

pub fn collect_improvement_signals(
    input: &ImprovementCollectorInput,
) -> Result<ImprovementCollectorReport, CollectorError> {
    if input.project_name.trim().is_empty() {
        return Err(CollectorError::new("projectName: empty_field"));
    }
    let guard = ScopeGuard::new(
        input.improvement_scope,
        &input.project_root,
        &input.code_scope_globs,
        input.limits.clone(),
    )
    .map_err(CollectorError::new)?;

    let mut signals = Vec::new();
    let mut raw_candidates = Vec::new();
    let mut verified_scope = Vec::new();
    let mut unverified_scope = Vec::new();
    let mut evidence_ctx = EvidenceVerificationContext::default();
    let mut byte_budget = ByteBudget::new(guard.limits().max_total_bytes);

    let validated_improvement = if guard.allows_coding_signal() {
        match input.improvement_input.as_ref() {
            Some(imp) => match improvement::build_report(imp) {
                Ok(report) => Some((imp, report)),
                Err(err) => {
                    unverified_scope.push(format!("improvement 입력 검증 실패: {err}"));
                    None
                }
            },
            None => None,
        }
    } else {
        None
    };

    let universal = collect_universal_signals(
        &guard,
        &input.history_sessions,
        &input.backlog_items,
        input.as_of_ms,
        &mut byte_budget,
    );
    signals.extend(universal.signals);
    raw_candidates.extend(universal.candidates);
    verified_scope.extend(universal.verified_scope);
    unverified_scope.extend(universal.unverified_scope);
    evidence_ctx
        .observed_general_run_ids
        .extend(universal.observed_general_run_ids);
    evidence_ctx
        .verified_line_counts
        .extend(universal.verified_line_counts);

    let (code_files, code_verified, code_unverified) = if guard.allows_coding_signal() {
        load_scoped_code_files(
            &guard,
            &mut byte_budget,
            &mut evidence_ctx.verified_line_counts,
        )
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };
    verified_scope.extend(code_verified);
    unverified_scope.extend(code_unverified);

    if guard.allows_coding_signal() {
        let coding = collect_coding_signals(
            &guard,
            &code_files,
            &CodingInput {
                run_outcomes: &input.run_outcomes,
                board_json: input.board_json.as_deref(),
                run_summaries_json: &input.run_summaries_json,
                run_events_jsonl: &input.run_events_jsonl,
                run_costs_json: &input.run_costs_json,
                validated_improvement: validated_improvement
                    .as_ref()
                    .map(|(imp, report)| (*imp, report)),
            },
        );
        signals.extend(coding.signals);
        raw_candidates.extend(coding.candidates);
        verified_scope.extend(coding.verified_scope);
        unverified_scope.extend(coding.unverified_scope);
        evidence_ctx
            .observed_coding_run_ids
            .extend(coding.observed_run_ids);
    }

    let additional = collect_additional_signals(
        &guard,
        &AdditionalInput {
            code_files: &code_files,
            history_sessions: &input.history_sessions,
            run_outcomes: &input.run_outcomes,
            usage_entries: &input.usage_entries,
            usage_csv: input.usage_csv.as_deref(),
            backlog_items: &input.backlog_items,
            validated_improvement: validated_improvement.as_ref().map(|(imp, _)| *imp),
            as_of_ms: input.as_of_ms,
        },
    );
    signals.extend(additional.signals);
    raw_candidates.extend(additional.candidates);
    unverified_scope.extend(additional.unverified_scope);
    evidence_ctx
        .observed_general_run_ids
        .extend(additional.observed_general_run_ids);
    evidence_ctx
        .observed_coding_run_ids
        .extend(additional.observed_coding_run_ids);

    raw_candidates.extend(input.extra_candidates.clone());

    Ok(build_unified_report(
        ReportTarget {
            project_name: &input.project_name,
            as_of_ms: input.as_of_ms,
        },
        &guard,
        signals,
        raw_candidates,
        ScopeBoundary {
            verified_scope,
            unverified_scope,
        },
        &mut evidence_ctx,
        &mut byte_budget,
    ))
}

pub fn collect_from_json(raw: &str) -> Result<ImprovementCollectorReport, CollectorError> {
    let input: ImprovementCollectorInput = serde_json::from_str(raw)
        .map_err(|err| CollectorError::new(format!("input_json: {err}")))?;
    collect_improvement_signals(&input)
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut input_path: Option<String> = None;
    let mut format = "json".to_string();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                let _ = writeln!(stdout, "{USAGE}");
                return 0;
            }
            "--input" => {
                let Some(value) = args.get(i + 1).filter(|v| !v.is_empty()) else {
                    let _ = writeln!(stderr, "ERROR: --input 값이 필요하다");
                    let _ = writeln!(stderr, "{USAGE}");
                    return 2;
                };
                if input_path.replace(value.clone()).is_some() {
                    let _ = writeln!(stderr, "ERROR: --input 중복 지정");
                    return 2;
                }
                i += 2;
            }
            "--format" => {
                let Some(value) = args.get(i + 1).filter(|v| !v.is_empty()) else {
                    let _ = writeln!(stderr, "ERROR: --format 값이 필요하다");
                    let _ = writeln!(stderr, "{USAGE}");
                    return 2;
                };
                if !matches!(value.as_str(), "json" | "markdown" | "html") {
                    let _ = writeln!(stderr, "ERROR: --format은 json|markdown|html 이어야 한다");
                    return 2;
                }
                format = value.clone();
                i += 2;
            }
            other => {
                let _ = writeln!(stderr, "ERROR: 알 수 없는 인자: {other}");
                let _ = writeln!(stderr, "{USAGE}");
                return 2;
            }
        }
    }

    let Some(path) = input_path else {
        let _ = writeln!(stderr, "ERROR: --input 값이 필요하다");
        let _ = writeln!(stderr, "{USAGE}");
        return 2;
    };

    let raw = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {path}: {err}");
            return 2;
        }
    };

    let report = match collect_from_json(&raw) {
        Ok(report) => report,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            return 2;
        }
    };

    match format.as_str() {
        "markdown" => {
            let _ = stdout.write_all(report.markdown_summary.as_bytes());
        }
        "html" => {
            let html = report_builder::render_offline_html(&report);
            let _ = stdout.write_all(html.as_bytes());
        }
        _ => match serde_json::to_string(&report) {
            Ok(json) => {
                let _ = writeln!(stdout, "{json}");
            }
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: serialize_error: {err}");
                return 2;
            }
        },
    }
    0
}
