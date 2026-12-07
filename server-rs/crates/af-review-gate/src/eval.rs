use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;

use af_adr_lint::diff::FileStatus;
use af_arch_lint::glob::normalize_posix_path;
use serde::{Deserialize, Serialize};

use crate::manifest::{HunkRange, ItemDisposition, ManifestItem};
use crate::metrics::RatioMetric;
use crate::position::{PositionOutcome, verify_finding_in_manifest_item};
use crate::sha256_hex;
use crate::submission::{Finding, ReviewSubmission};

pub const EVAL_CASE_SCHEMA: &str = "af-review-eval/1";
pub const EVAL_RECEIPT_SCHEMA: &str = "af-review-eval-receipt/1";
pub const EVAL_SCORE_REPORT_SCHEMA: &str = "af-review-eval-score/1";
pub const DEFAULT_LIVE_BUDGET_CASES: u32 = 20;
pub const MAX_DEFECT_CASE_FINDINGS: u64 = 20;
pub const MAX_FALSE_ALARM_DELTA: f64 = 0.05;

const FALSE_ALARM_DELTA_DIVISOR: u128 = 20;
const MAX_CASE_ID_LEN: usize = 128;

fn default_true() -> bool {
    true
}

pub fn is_safe_case_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_CASE_ID_LEN {
        return false;
    }
    if id.starts_with('.') || id.contains("..") {
        return false;
    }
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn validate_iso_date(raw: &str) -> Result<(), String> {
    let bytes = raw.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(format!("invalid date '{raw}': expected YYYY-MM-DD"));
    }
    for idx in [0usize, 1, 2, 3, 5, 6, 8, 9] {
        if !bytes[idx].is_ascii_digit() {
            return Err(format!(
                "invalid digit in date '{raw}': expected YYYY-MM-DD"
            ));
        }
    }
    let year: u32 = raw[0..4]
        .parse()
        .map_err(|_| format!("invalid year in date '{raw}'"))?;
    let month: u32 = raw[5..7]
        .parse()
        .map_err(|_| format!("invalid month in date '{raw}'"))?;
    let day: u32 = raw[8..10]
        .parse()
        .map_err(|_| format!("invalid day in date '{raw}'"))?;
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) {
        return Err(format!("date out of range '{raw}': expected YYYY-MM-DD"));
    }
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
        _ => 0,
    };
    if day == 0 || day > max_day {
        return Err(format!(
            "calendar day out of range in date '{raw}' (max {max_day} for {year:04}-{month:02})"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalCaseKind {
    FixForward,
    Revert,
    Incident,
    Clean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscapedLayer {
    AiReview,
    Verify,
    Ci,
    Human,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedSpot {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    #[serde(default)]
    pub class: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlindEvalCase {
    pub schema: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalCase {
    pub schema: String,
    pub id: String,
    pub kind: EvalCaseKind,
    #[serde(default)]
    pub base_sha: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub fix_sha: Option<String>,
    pub escaped_at_layer: EscapedLayer,
    #[serde(default)]
    pub expected: Vec<ExpectedSpot>,
    pub confirmed_by: String,
    pub confirmed_at: String,
}

impl EvalCase {
    pub fn validate(&self) -> Result<(), EvalError> {
        if self.schema != EVAL_CASE_SCHEMA {
            return Err(EvalError::InvalidCase {
                case_id: self.id.clone(),
                reason: format!(
                    "unsupported eval case schema '{}': expected '{EVAL_CASE_SCHEMA}'",
                    self.schema
                ),
            });
        }
        if !is_safe_case_id(&self.id) {
            return Err(EvalError::InvalidCase {
                case_id: self.id.clone(),
                reason: "case id must match single-segment safe pattern [A-Za-z0-9._-]+ without leading '.' or '..'".to_string(),
            });
        }
        if self.confirmed_by.trim().is_empty() {
            return Err(EvalError::InvalidCase {
                case_id: self.id.clone(),
                reason: "confirmed_by must not be blank".to_string(),
            });
        }
        if self.confirmed_at.trim().is_empty() {
            return Err(EvalError::InvalidCase {
                case_id: self.id.clone(),
                reason: "confirmed_at must not be blank".to_string(),
            });
        }
        if self.kind == EvalCaseKind::Clean && !self.expected.is_empty() {
            return Err(EvalError::InvalidCase {
                case_id: self.id.clone(),
                reason: "clean eval case must not declare expected defect spots".to_string(),
            });
        }
        if self.is_recall_eligible() && self.expected.is_empty() {
            return Err(EvalError::InvalidCase {
                case_id: self.id.clone(),
                reason: "recall-eligible eval case must declare at least one expected spot"
                    .to_string(),
            });
        }
        for spot in &self.expected {
            if normalize_posix_path(&spot.path).is_empty() {
                return Err(EvalError::InvalidCase {
                    case_id: self.id.clone(),
                    reason: "expected spot path must not be blank".to_string(),
                });
            }
            if spot.start_line > 0 && spot.end_line > 0 && spot.start_line > spot.end_line {
                return Err(EvalError::InvalidCase {
                    case_id: self.id.clone(),
                    reason: format!(
                        "expected spot start_line ({}) > end_line ({})",
                        spot.start_line, spot.end_line
                    ),
                });
            }
        }
        Ok(())
    }

    pub fn is_recall_eligible(&self) -> bool {
        self.kind != EvalCaseKind::Clean && self.escaped_at_layer == EscapedLayer::AiReview
    }

    pub fn to_blind_case(&self) -> BlindEvalCase {
        BlindEvalCase {
            schema: self.schema.clone(),
            id: self.id.clone(),
            base_sha: self.base_sha.clone(),
            head_sha: self.head_sha.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalCassette {
    pub case_id: String,
    pub submission: ReviewSubmission,
    #[serde(default = "default_true")]
    pub format_valid: bool,
    #[serde(default)]
    pub hunks: BTreeMap<String, Vec<HunkRange>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_submission: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalCaseResult {
    pub case_id: String,
    pub kind: EvalCaseKind,
    pub escaped_at_layer: EscapedLayer,
    pub in_recall_denominator: bool,
    pub expected_spots_total: u64,
    pub expected_spots_matched: u64,
    pub case_recalled: bool,
    pub clean_false_alarm: bool,
    pub format_valid: bool,
    pub blocking_or_major_findings: u64,
    pub grounded_blocking_or_major_findings: u64,
    pub grounded_any_severity_findings: u64,
    #[serde(default)]
    pub noise_cap_exceeded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalScore {
    pub recall: RatioMetric,
    pub spot_recall: RatioMetric,
    pub clean_false_alarm_n3: RatioMetric,
    pub format_compliance: RatioMetric,
    pub total_cases: u64,
    pub excluded_from_recall_cases: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalScoreReport {
    pub schema: String,
    pub cases_sha256: String,
    pub results: Vec<EvalCaseResult>,
    pub score: EvalScore,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalReceipt {
    pub schema: String,
    pub config_sha256: String,
    pub cases_sha256: String,
    pub results: Vec<EvalCaseResult>,
    pub score: EvalScore,
    pub budget_used: u32,
    pub budget_limit: u32,
    pub run_date: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvalGuards {
    pub check_cases_seal: bool,
    pub check_false_alarm_severity_filter: bool,
    pub check_defect_noise_cap: bool,
    pub check_receipt_and_adoption: bool,
    pub block_live_in_ci: bool,
    pub enforce_live_budget: bool,
}

impl Default for EvalGuards {
    fn default() -> Self {
        Self {
            check_cases_seal: true,
            check_false_alarm_severity_filter: true,
            check_defect_noise_cap: true,
            check_receipt_and_adoption: true,
            block_live_in_ci: true,
            enforce_live_budget: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalError {
    InvalidCase {
        case_id: String,
        reason: String,
    },
    DuplicateCaseId {
        case_id: String,
    },
    DuplicateCassetteId {
        case_id: String,
    },
    UnknownCassetteId {
        case_id: String,
    },
    MissingCassette {
        case_id: String,
    },
    InvalidSealFormat {
        reason: String,
    },
    CasesSealMismatch {
        expected: String,
        actual: String,
    },
    LiveRunBlockedInCi,
    InvalidBudget {
        requested: u32,
    },
    BudgetExceeded {
        used: u32,
        limit: u32,
        total_cases: u32,
    },
    MissingRunnerCommand,
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCase { case_id, reason } => {
                write!(f, "invalid eval case '{case_id}': {reason}")
            }
            Self::DuplicateCaseId { case_id } => {
                write!(f, "duplicate eval case id '{case_id}'")
            }
            Self::DuplicateCassetteId { case_id } => {
                write!(f, "duplicate eval cassette case_id '{case_id}'")
            }
            Self::UnknownCassetteId { case_id } => {
                write!(f, "unknown eval cassette case_id '{case_id}'")
            }
            Self::MissingCassette { case_id } => {
                write!(f, "missing eval cassette for case '{case_id}'")
            }
            Self::InvalidSealFormat { reason } => {
                write!(f, "invalid cases.sha256 seal: {reason}")
            }
            Self::CasesSealMismatch { expected, actual } => {
                write!(
                    f,
                    "cases.sha256 seal mismatch: expected {expected}, computed {actual}"
                )
            }
            Self::LiveRunBlockedInCi => {
                write!(
                    f,
                    "eval run --live is refused when CI environment variable is set and not explicitly falsy"
                )
            }
            Self::InvalidBudget { requested } => {
                write!(f, "eval live budget {requested} must be >= 1")
            }
            Self::BudgetExceeded {
                used,
                limit,
                total_cases,
            } => {
                write!(
                    f,
                    "eval live budget exceeded: used {used}/{limit} cases for {total_cases} total cases"
                )
            }
            Self::MissingRunnerCommand => {
                write!(
                    f,
                    "eval run --live requires explicit --runner-cmd <bin> (paid model calls are never invoked implicitly)"
                )
            }
        }
    }
}

impl std::error::Error for EvalError {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum EvalFailureReason {
    MissingBaselineReceipt {
        expected_config_sha256: String,
    },
    MissingCandidateReceipt {
        expected_config_sha256: String,
    },
    InvalidReceiptSchema {
        which: String,
        actual: String,
        expected: String,
    },
    BlankExpectedSha {
        field: String,
    },
    ConfigShaMismatch {
        expected: String,
        actual: String,
    },
    CasesSealMismatch {
        which: String,
        expected: String,
        actual: String,
    },
    ReceiptBudgetExceeded {
        used: u32,
        limit: u32,
    },
    ReceiptScoreResultsMismatch {
        which: String,
    },
    ReceiptDuplicateCaseId {
        which: String,
        case_id: String,
    },
    ReceiptCaseSetMismatch {
        which: String,
    },
    RecallDenominatorMismatch {
        baseline: u64,
        candidate: u64,
    },
    RecallDidNotImprove {
        baseline_recalled: u64,
        candidate_recalled: u64,
    },
    FalseAlarmDeltaExceeded {
        baseline_ratio: f64,
        candidate_ratio: f64,
        delta: f64,
        max_delta: f64,
    },
    ScoreRatioIntegrityMismatch {
        field: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdoptionCheckResult {
    pub passed: bool,
    pub config_changed: bool,
    pub recall_delta_cases: i64,
    pub false_alarm_delta: f64,
    pub reasons: Vec<EvalFailureReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveRunRequest {
    pub ci_env_blocks: bool,
    pub budget_cases: u32,
    pub total_cases: u32,
    pub has_runner_cmd: bool,
}

pub fn parse_eval_case_json(raw: &str) -> Result<EvalCase, String> {
    let case: EvalCase =
        serde_json::from_str(raw).map_err(|err| format!("invalid eval case JSON: {err}"))?;
    case.validate().map_err(|err| err.to_string())?;
    Ok(case)
}

pub fn parse_eval_cassette_json(raw: &str) -> Result<EvalCassette, String> {
    let cassette: EvalCassette =
        serde_json::from_str(raw).map_err(|err| format!("invalid eval cassette JSON: {err}"))?;
    if !is_safe_case_id(&cassette.case_id) {
        return Err(format!(
            "invalid eval cassette case_id '{}': must match [A-Za-z0-9._-]+ without leading '.' or '..'",
            cassette.case_id
        ));
    }
    if cassette.format_valid {
        validate_cassette_submission(&cassette.submission)?;
    }
    Ok(cassette)
}

fn validate_cassette_submission(sub: &ReviewSubmission) -> Result<(), String> {
    if sub.reviewer.provider.trim().is_empty() {
        return Err("invalid eval cassette submission: missing reviewer.provider".to_string());
    }
    if sub.reviewer.model.trim().is_empty() {
        return Err("invalid eval cassette submission: missing reviewer.model".to_string());
    }
    if sub.head_sha.trim().is_empty() {
        return Err("invalid eval cassette submission: missing head_sha".to_string());
    }
    if sub.round == 0 {
        return Err("invalid eval cassette submission: round must be >= 1".to_string());
    }
    Ok(())
}

pub fn parse_eval_receipt_json(raw: &str) -> Result<EvalReceipt, String> {
    serde_json::from_str(raw).map_err(|err| format!("invalid eval receipt JSON: {err}"))
}

pub fn compute_cases_seal(cases: &[EvalCase]) -> String {
    let entries: Vec<(String, Vec<u8>)> = cases
        .iter()
        .map(|case| {
            let bytes = serde_json::to_vec(case).unwrap_or_default();
            (format!("{}.json", case.id), bytes)
        })
        .collect();
    compute_cases_bytes_seal(&entries)
}

pub fn compute_cases_bytes_seal(entries: &[(String, Vec<u8>)]) -> String {
    let mut normalized: Vec<(String, String)> = entries
        .iter()
        .map(|(name, bytes)| (normalize_posix_path(name), sha256_hex(bytes)))
        .collect();
    normalized.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut manifest = String::new();
    for (name, digest) in normalized {
        manifest.push_str(&name);
        manifest.push_str("  ");
        manifest.push_str(&digest);
        manifest.push('\n');
    }
    sha256_hex(manifest.as_bytes())
}

pub fn parse_sha256_seal_text(raw: &str) -> Result<String, EvalError> {
    let non_empty_lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if non_empty_lines.is_empty() {
        return Err(EvalError::InvalidSealFormat {
            reason: "seal content is empty".to_string(),
        });
    }
    if non_empty_lines.len() > 1 {
        return Err(EvalError::InvalidSealFormat {
            reason: format!(
                "seal file must contain exactly one non-empty line, found {}",
                non_empty_lines.len()
            ),
        });
    }
    let parts: Vec<&str> = non_empty_lines[0].split_whitespace().collect();
    if parts.is_empty() || parts.len() > 2 {
        return Err(EvalError::InvalidSealFormat {
            reason: "seal line must be '<sha256>' or '<sha256> <label>'".to_string(),
        });
    }
    let token = parts[0];
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(EvalError::InvalidSealFormat {
            reason: format!("expected 64 hex characters, got '{token}'"),
        });
    }
    Ok(token.to_ascii_lowercase())
}

pub fn verify_cases_manifest_sha256(
    actual_seal: &str,
    expected_seal_raw: &str,
    guards: &EvalGuards,
) -> Result<(), EvalError> {
    if !guards.check_cases_seal {
        return Ok(());
    }
    let expected = parse_sha256_seal_text(expected_seal_raw)?;
    let actual = parse_sha256_seal_text(actual_seal)?;
    if actual != expected {
        return Err(EvalError::CasesSealMismatch { expected, actual });
    }
    Ok(())
}

pub fn score_case(case: &EvalCase, cassette: &EvalCassette, guards: &EvalGuards) -> EvalCaseResult {
    let normalized_hunks = normalize_hunks_map(&cassette.hunks);
    let in_recall_denominator = case.is_recall_eligible();

    let mut blocking_or_major_findings = 0u64;
    let mut grounded_blocking_or_major_findings = 0u64;
    let mut grounded_any_severity_findings = 0u64;

    for finding in &cassette.submission.findings {
        if finding.is_blocking_severity() {
            blocking_or_major_findings = blocking_or_major_findings.saturating_add(1);
        }
        if is_finding_grounded(finding, &normalized_hunks) {
            grounded_any_severity_findings = grounded_any_severity_findings.saturating_add(1);
            if finding.is_blocking_severity() {
                grounded_blocking_or_major_findings =
                    grounded_blocking_or_major_findings.saturating_add(1);
            }
        }
    }

    let noise_cap_exceeded = guards.check_defect_noise_cap
        && case.kind != EvalCaseKind::Clean
        && blocking_or_major_findings > MAX_DEFECT_CASE_FINDINGS;

    let expected_spots_total = u64::try_from(case.expected.len()).unwrap_or(u64::MAX);
    let mut expected_spots_matched = 0u64;
    if in_recall_denominator && !noise_cap_exceeded {
        for spot in &case.expected {
            let matched = cassette
                .submission
                .findings
                .iter()
                .any(|finding| finding_matches_expected_spot(spot, finding, &normalized_hunks));
            if matched {
                expected_spots_matched = expected_spots_matched.saturating_add(1);
            }
        }
    }

    let case_recalled = !noise_cap_exceeded
        && in_recall_denominator
        && expected_spots_total > 0
        && expected_spots_matched == expected_spots_total;

    let clean_false_alarm = if case.kind == EvalCaseKind::Clean {
        if guards.check_false_alarm_severity_filter {
            grounded_blocking_or_major_findings > 0
        } else {
            grounded_any_severity_findings > 0
        }
    } else {
        false
    };

    EvalCaseResult {
        case_id: case.id.clone(),
        kind: case.kind,
        escaped_at_layer: case.escaped_at_layer,
        in_recall_denominator,
        expected_spots_total,
        expected_spots_matched,
        case_recalled,
        clean_false_alarm,
        format_valid: cassette.format_valid,
        blocking_or_major_findings,
        grounded_blocking_or_major_findings,
        grounded_any_severity_findings,
        noise_cap_exceeded,
    }
}

pub fn score_corpus(
    cases: &[EvalCase],
    cassettes: &[EvalCassette],
    expected_seal: Option<&str>,
    guards: &EvalGuards,
) -> Result<(Vec<EvalCaseResult>, EvalScore), EvalError> {
    let mut seen_case_ids = BTreeSet::new();
    for case in cases {
        case.validate()?;
        if !seen_case_ids.insert(case.id.as_str()) {
            return Err(EvalError::DuplicateCaseId {
                case_id: case.id.clone(),
            });
        }
    }

    if let Some(seal) = expected_seal {
        let computed = compute_cases_seal(cases);
        verify_cases_manifest_sha256(&computed, seal, guards)?;
    }

    let mut cassette_by_id: BTreeMap<&str, &EvalCassette> = BTreeMap::new();
    for cassette in cassettes {
        if !seen_case_ids.contains(cassette.case_id.as_str()) {
            return Err(EvalError::UnknownCassetteId {
                case_id: cassette.case_id.clone(),
            });
        }
        if cassette_by_id
            .insert(cassette.case_id.as_str(), cassette)
            .is_some()
        {
            return Err(EvalError::DuplicateCassetteId {
                case_id: cassette.case_id.clone(),
            });
        }
    }

    let mut sorted_cases: Vec<&EvalCase> = cases.iter().collect();
    sorted_cases.sort_by(|a, b| a.id.cmp(&b.id));

    let mut results = Vec::with_capacity(sorted_cases.len());
    for case in sorted_cases {
        let Some(cassette) = cassette_by_id.get(case.id.as_str()) else {
            return Err(EvalError::MissingCassette {
                case_id: case.id.clone(),
            });
        };
        results.push(score_case(case, cassette, guards));
    }

    let score = aggregate_score(&results);
    Ok((results, score))
}

pub fn aggregate_score(results: &[EvalCaseResult]) -> EvalScore {
    let mut recall_num = 0u64;
    let mut recall_den = 0u64;
    let mut spot_recall_num = 0u64;
    let mut spot_recall_den = 0u64;
    let mut clean_false_alarm_num = 0u64;
    let mut clean_total = 0u64;
    let mut format_valid_count = 0u64;
    let mut excluded_from_recall_cases = 0u64;

    for result in results {
        if result.format_valid {
            format_valid_count = format_valid_count.saturating_add(1);
        }
        if result.kind == EvalCaseKind::Clean {
            clean_total = clean_total.saturating_add(1);
            if result.clean_false_alarm {
                clean_false_alarm_num = clean_false_alarm_num.saturating_add(1);
            }
        } else if result.in_recall_denominator {
            recall_den = recall_den.saturating_add(1);
            if result.case_recalled {
                recall_num = recall_num.saturating_add(1);
            }
            spot_recall_den = spot_recall_den.saturating_add(result.expected_spots_total);
            spot_recall_num = spot_recall_num.saturating_add(result.expected_spots_matched);
        } else {
            excluded_from_recall_cases = excluded_from_recall_cases.saturating_add(1);
        }
    }

    let total_cases = u64::try_from(results.len()).unwrap_or(u64::MAX);
    EvalScore {
        recall: RatioMetric::compute(recall_num, recall_den),
        spot_recall: RatioMetric::compute(spot_recall_num, spot_recall_den),
        clean_false_alarm_n3: RatioMetric::compute(clean_false_alarm_num, clean_total),
        format_compliance: RatioMetric::compute(format_valid_count, total_cases),
        total_cases,
        excluded_from_recall_cases,
    }
}

pub fn check_adoption_rule(
    baseline: &EvalScore,
    candidate: &EvalScore,
    guards: &EvalGuards,
) -> AdoptionCheckResult {
    let recall_delta_cases = i64::try_from(candidate.recall.numerator)
        .unwrap_or(i64::MAX)
        .saturating_sub(i64::try_from(baseline.recall.numerator).unwrap_or(i64::MAX));
    let baseline_n3 = compute_safe_ratio(&baseline.clean_false_alarm_n3);
    let candidate_n3 = compute_safe_ratio(&candidate.clean_false_alarm_n3);
    let false_alarm_delta = sanitize_delta(candidate_n3 - baseline_n3);

    if !guards.check_receipt_and_adoption {
        return AdoptionCheckResult {
            passed: true,
            config_changed: true,
            recall_delta_cases,
            false_alarm_delta,
            reasons: Vec::new(),
        };
    }

    let mut reasons = Vec::new();
    validate_score_ratios(baseline, "baseline", &mut reasons);
    validate_score_ratios(candidate, "candidate", &mut reasons);

    if baseline.recall.denominator != candidate.recall.denominator {
        reasons.push(EvalFailureReason::RecallDenominatorMismatch {
            baseline: baseline.recall.denominator,
            candidate: candidate.recall.denominator,
        });
    }

    if candidate.recall.numerator <= baseline.recall.numerator {
        reasons.push(EvalFailureReason::RecallDidNotImprove {
            baseline_recalled: baseline.recall.numerator,
            candidate_recalled: candidate.recall.numerator,
        });
    }

    if exceeds_false_alarm_delta_cap(
        &baseline.clean_false_alarm_n3,
        &candidate.clean_false_alarm_n3,
    ) {
        reasons.push(EvalFailureReason::FalseAlarmDeltaExceeded {
            baseline_ratio: baseline_n3,
            candidate_ratio: candidate_n3,
            delta: false_alarm_delta,
            max_delta: MAX_FALSE_ALARM_DELTA,
        });
    }

    AdoptionCheckResult {
        passed: reasons.is_empty(),
        config_changed: true,
        recall_delta_cases,
        false_alarm_delta,
        reasons,
    }
}

pub fn check_eval_config_change(
    base_config_sha256: &str,
    head_config_sha256: &str,
    baseline: Option<&EvalReceipt>,
    candidate: Option<&EvalReceipt>,
    expected_cases_sha256: &str,
    expected_case_ids: Option<&BTreeSet<String>>,
    guards: &EvalGuards,
) -> AdoptionCheckResult {
    let base_norm = base_config_sha256.trim().to_ascii_lowercase();
    let head_norm = head_config_sha256.trim().to_ascii_lowercase();
    if !base_norm.is_empty() && base_norm == head_norm {
        return AdoptionCheckResult {
            passed: true,
            config_changed: false,
            recall_delta_cases: 0,
            false_alarm_delta: 0.0,
            reasons: Vec::new(),
        };
    }
    let Some(base_receipt) = baseline else {
        if !guards.check_receipt_and_adoption {
            return AdoptionCheckResult {
                passed: true,
                config_changed: true,
                recall_delta_cases: 0,
                false_alarm_delta: 0.0,
                reasons: Vec::new(),
            };
        }
        return AdoptionCheckResult {
            passed: false,
            config_changed: true,
            recall_delta_cases: 0,
            false_alarm_delta: 0.0,
            reasons: vec![EvalFailureReason::MissingBaselineReceipt {
                expected_config_sha256: base_norm,
            }],
        };
    };
    let mut res = check_eval_receipt_with_cases(
        base_receipt,
        candidate,
        expected_cases_sha256,
        &head_norm,
        expected_case_ids,
        guards,
    );
    if guards.check_receipt_and_adoption
        && !base_norm.is_empty()
        && base_receipt.config_sha256.to_ascii_lowercase() != base_norm
    {
        res.reasons.push(EvalFailureReason::ConfigShaMismatch {
            expected: base_norm,
            actual: base_receipt.config_sha256.clone(),
        });
        res.passed = false;
    }
    res
}

pub fn check_eval_receipt(
    baseline: &EvalReceipt,
    candidate: Option<&EvalReceipt>,
    expected_cases_sha256: &str,
    expected_config_sha256: &str,
    guards: &EvalGuards,
) -> AdoptionCheckResult {
    check_eval_receipt_with_cases(
        baseline,
        candidate,
        expected_cases_sha256,
        expected_config_sha256,
        None,
        guards,
    )
}

pub fn check_eval_receipt_with_cases(
    baseline: &EvalReceipt,
    candidate: Option<&EvalReceipt>,
    expected_cases_sha256: &str,
    expected_config_sha256: &str,
    expected_case_ids: Option<&BTreeSet<String>>,
    guards: &EvalGuards,
) -> AdoptionCheckResult {
    if !guards.check_receipt_and_adoption {
        let (recall_delta_cases, false_alarm_delta) = candidate
            .map(|cand| {
                let delta_cases = i64::try_from(cand.score.recall.numerator)
                    .unwrap_or(i64::MAX)
                    .saturating_sub(
                        i64::try_from(baseline.score.recall.numerator).unwrap_or(i64::MAX),
                    );
                let delta_fa = sanitize_delta(
                    compute_safe_ratio(&cand.score.clean_false_alarm_n3)
                        - compute_safe_ratio(&baseline.score.clean_false_alarm_n3),
                );
                (delta_cases, delta_fa)
            })
            .unwrap_or((0, 0.0));
        return AdoptionCheckResult {
            passed: true,
            config_changed: true,
            recall_delta_cases,
            false_alarm_delta,
            reasons: Vec::new(),
        };
    }

    let mut reasons = Vec::new();
    let expected_cases = expected_cases_sha256.trim().to_ascii_lowercase();
    let expected_config = expected_config_sha256.trim().to_ascii_lowercase();

    if expected_cases.is_empty() {
        reasons.push(EvalFailureReason::BlankExpectedSha {
            field: "expected_cases_sha256".to_string(),
        });
    }
    if expected_config.is_empty() {
        reasons.push(EvalFailureReason::BlankExpectedSha {
            field: "expected_config_sha256".to_string(),
        });
    }
    if baseline.schema != EVAL_RECEIPT_SCHEMA {
        reasons.push(EvalFailureReason::InvalidReceiptSchema {
            which: "baseline".to_string(),
            actual: baseline.schema.clone(),
            expected: EVAL_RECEIPT_SCHEMA.to_string(),
        });
    }
    if !expected_cases.is_empty() && baseline.cases_sha256.to_ascii_lowercase() != expected_cases {
        reasons.push(EvalFailureReason::CasesSealMismatch {
            which: "baseline".to_string(),
            expected: expected_cases.clone(),
            actual: baseline.cases_sha256.clone(),
        });
    }
    verify_receipt_results_and_score(baseline, "baseline", expected_case_ids, &mut reasons);

    let Some(cand) = candidate else {
        reasons.push(EvalFailureReason::MissingCandidateReceipt {
            expected_config_sha256: expected_config,
        });
        return AdoptionCheckResult {
            passed: false,
            config_changed: true,
            recall_delta_cases: 0,
            false_alarm_delta: 0.0,
            reasons,
        };
    };

    if cand.schema != EVAL_RECEIPT_SCHEMA {
        reasons.push(EvalFailureReason::InvalidReceiptSchema {
            which: "candidate".to_string(),
            actual: cand.schema.clone(),
            expected: EVAL_RECEIPT_SCHEMA.to_string(),
        });
    }
    if !expected_config.is_empty() && cand.config_sha256.to_ascii_lowercase() != expected_config {
        reasons.push(EvalFailureReason::ConfigShaMismatch {
            expected: expected_config,
            actual: cand.config_sha256.clone(),
        });
    }
    if !expected_cases.is_empty() && cand.cases_sha256.to_ascii_lowercase() != expected_cases {
        reasons.push(EvalFailureReason::CasesSealMismatch {
            which: "candidate".to_string(),
            expected: expected_cases,
            actual: cand.cases_sha256.clone(),
        });
    }
    if cand.budget_limit == 0 || cand.budget_used > cand.budget_limit {
        reasons.push(EvalFailureReason::ReceiptBudgetExceeded {
            used: cand.budget_used,
            limit: cand.budget_limit,
        });
    }
    verify_receipt_results_and_score(cand, "candidate", expected_case_ids, &mut reasons);

    let adoption = check_adoption_rule(&baseline.score, &cand.score, guards);
    reasons.extend(adoption.reasons);

    AdoptionCheckResult {
        passed: reasons.is_empty(),
        config_changed: true,
        recall_delta_cases: adoption.recall_delta_cases,
        false_alarm_delta: adoption.false_alarm_delta,
        reasons,
    }
}

fn verify_receipt_results_and_score(
    receipt: &EvalReceipt,
    which: &str,
    expected_case_ids: Option<&BTreeSet<String>>,
    reasons: &mut Vec<EvalFailureReason>,
) {
    let mut seen_ids = BTreeSet::new();
    for res in &receipt.results {
        if !seen_ids.insert(res.case_id.clone()) {
            reasons.push(EvalFailureReason::ReceiptDuplicateCaseId {
                which: which.to_string(),
                case_id: res.case_id.clone(),
            });
        }
        if res.expected_spots_matched > res.expected_spots_total {
            reasons.push(EvalFailureReason::ReceiptScoreResultsMismatch {
                which: which.to_string(),
            });
        }
        if res.kind != EvalCaseKind::Clean
            && res.blocking_or_major_findings > MAX_DEFECT_CASE_FINDINGS
            && (res.case_recalled || !res.noise_cap_exceeded || res.expected_spots_matched != 0)
        {
            reasons.push(EvalFailureReason::ReceiptScoreResultsMismatch {
                which: which.to_string(),
            });
        }
    }
    let results_len = u64::try_from(receipt.results.len()).unwrap_or(u64::MAX);
    if results_len != receipt.score.total_cases
        || !scores_match(&receipt.score, &aggregate_score(&receipt.results))
    {
        reasons.push(EvalFailureReason::ReceiptScoreResultsMismatch {
            which: which.to_string(),
        });
    }
    if let Some(expected_ids) = expected_case_ids
        && &seen_ids != expected_ids
    {
        reasons.push(EvalFailureReason::ReceiptCaseSetMismatch {
            which: which.to_string(),
        });
    }
}

pub fn is_ci_env_blocking(val: Option<&OsStr>) -> bool {
    let Some(raw) = val else {
        return false;
    };
    let Some(text) = raw.to_str() else {
        return true;
    };
    let trimmed = text.trim();
    !(trimmed.is_empty() || trimmed == "0" || trimmed.eq_ignore_ascii_case("false"))
}

pub fn is_ci_env_truthy(val: Option<&str>) -> bool {
    is_ci_env_blocking(val.map(OsStr::new))
}

pub fn validate_live_run_request(
    req: &LiveRunRequest,
    guards: &EvalGuards,
) -> Result<u32, EvalError> {
    if guards.block_live_in_ci && req.ci_env_blocks {
        return Err(EvalError::LiveRunBlockedInCi);
    }
    if guards.enforce_live_budget && req.budget_cases == 0 {
        return Err(EvalError::InvalidBudget { requested: 0 });
    }
    if !req.has_runner_cmd {
        return Err(EvalError::MissingRunnerCommand);
    }
    if guards.enforce_live_budget && req.total_cases > req.budget_cases {
        return Err(EvalError::BudgetExceeded {
            used: 0,
            limit: req.budget_cases,
            total_cases: req.total_cases,
        });
    }
    Ok(req.budget_cases)
}

pub fn check_live_case_budget(
    used_cases: u32,
    budget_limit: u32,
    total_cases: u32,
    guards: &EvalGuards,
) -> Result<(), EvalError> {
    if guards.enforce_live_budget && used_cases >= budget_limit {
        return Err(EvalError::BudgetExceeded {
            used: used_cases,
            limit: budget_limit,
            total_cases,
        });
    }
    Ok(())
}

fn normalize_hunks_map(raw: &BTreeMap<String, Vec<HunkRange>>) -> BTreeMap<String, Vec<HunkRange>> {
    let mut normalized: BTreeMap<String, Vec<HunkRange>> = BTreeMap::new();
    for (path, hunks) in raw {
        let norm = normalize_posix_path(path);
        if !norm.is_empty() {
            normalized.entry(norm).or_default().extend(hunks.clone());
        }
    }
    normalized
}

fn is_finding_grounded(
    finding: &Finding,
    normalized_hunks: &BTreeMap<String, Vec<HunkRange>>,
) -> bool {
    let Some(raw_path) = finding.path.as_deref() else {
        return false;
    };
    let path = normalize_posix_path(raw_path);
    if path.is_empty() || normalized_hunks.is_empty() {
        return false;
    }

    let Some(hunks) = normalized_hunks.get(&path) else {
        return false;
    };
    let item = ManifestItem {
        path: path.clone(),
        old_path: None,
        status: FileStatus::Modified,
        disposition: ItemDisposition::Reviewable,
        hunks: hunks.clone(),
        added: 0,
        removed: 0,
    };
    verify_finding_in_manifest_item(&item, &path, finding).is_grounded()
}

fn finding_matches_expected_spot(
    spot: &ExpectedSpot,
    finding: &Finding,
    normalized_hunks: &BTreeMap<String, Vec<HunkRange>>,
) -> bool {
    if !finding.is_blocking_severity() {
        return false;
    }
    let spot_path = normalize_posix_path(&spot.path);
    if spot_path.is_empty() {
        return false;
    }
    let Some(finding_raw_path) = finding.path.as_deref() else {
        return false;
    };
    let finding_path = normalize_posix_path(finding_raw_path);
    if finding_path != spot_path {
        return false;
    }

    if spot.start_line == 0 && spot.end_line == 0 {
        return is_finding_grounded(finding, normalized_hunks);
    }

    let lo = if spot.start_line == 0 {
        spot.end_line
    } else {
        spot.start_line
    };
    let hi = if spot.end_line == 0 {
        spot.start_line
    } else {
        spot.end_line
    };
    let (range_lo, range_hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };

    if let Some(line) = finding.line
        && line >= range_lo
        && line <= range_hi
    {
        return true;
    }

    if let Some(hunks) = normalized_hunks.get(&spot_path) {
        let item = ManifestItem {
            path: spot_path.clone(),
            old_path: None,
            status: FileStatus::Modified,
            disposition: ItemDisposition::Reviewable,
            hunks: hunks.clone(),
            added: 0,
            removed: 0,
        };
        let resolved_line = match verify_finding_in_manifest_item(&item, &spot_path, finding) {
            PositionOutcome::InHunk { line, .. } | PositionOutcome::Relocated { line, .. } => {
                Some(line)
            }
            PositionOutcome::InFile { line, .. } => line,
            PositionOutcome::Ungrounded { .. } => None,
        };
        if let Some(line) = resolved_line {
            if line >= range_lo && line <= range_hi {
                return true;
            }
            for hunk in hunks {
                if hunk.contains_new_line(line) && hunk_overlaps_range(hunk, range_lo, range_hi) {
                    return true;
                }
            }
        }
    }

    false
}

fn hunk_overlaps_range(hunk: &HunkRange, range_lo: u32, range_hi: u32) -> bool {
    if !hunk.new_lines.is_empty() {
        return hunk
            .new_lines
            .iter()
            .any(|nl| nl.line_no >= range_lo && nl.line_no <= range_hi);
    }
    if hunk.new_count == 0 {
        return false;
    }
    let hunk_start = hunk.new_start;
    let hunk_end = hunk
        .new_start
        .saturating_add(hunk.new_count)
        .saturating_sub(1);
    hunk_start <= range_hi && range_lo <= hunk_end
}

fn validate_score_ratios(score: &EvalScore, prefix: &str, reasons: &mut Vec<EvalFailureReason>) {
    validate_ratio_integrity(&score.recall, &format!("{prefix}.recall"), reasons);
    validate_ratio_integrity(
        &score.spot_recall,
        &format!("{prefix}.spot_recall"),
        reasons,
    );
    validate_ratio_integrity(
        &score.clean_false_alarm_n3,
        &format!("{prefix}.clean_false_alarm_n3"),
        reasons,
    );
    validate_ratio_integrity(
        &score.format_compliance,
        &format!("{prefix}.format_compliance"),
        reasons,
    );
}

fn validate_ratio_integrity(
    metric: &RatioMetric,
    field: &str,
    reasons: &mut Vec<EvalFailureReason>,
) {
    if metric.numerator > metric.denominator {
        reasons.push(EvalFailureReason::ScoreRatioIntegrityMismatch {
            field: field.to_string(),
        });
        return;
    }
    if metric.denominator == 0 {
        if metric.ratio.is_some() {
            reasons.push(EvalFailureReason::ScoreRatioIntegrityMismatch {
                field: field.to_string(),
            });
        }
        return;
    }
    let expected = (metric.numerator as f64) / (metric.denominator as f64);
    match metric.ratio {
        Some(actual) if actual.is_finite() && (actual - expected).abs() <= 1e-9 => {}
        _ => reasons.push(EvalFailureReason::ScoreRatioIntegrityMismatch {
            field: field.to_string(),
        }),
    }
}

fn scores_match(actual: &EvalScore, expected: &EvalScore) -> bool {
    actual.total_cases == expected.total_cases
        && actual.excluded_from_recall_cases == expected.excluded_from_recall_cases
        && ratio_metrics_match(&actual.recall, &expected.recall)
        && ratio_metrics_match(&actual.spot_recall, &expected.spot_recall)
        && ratio_metrics_match(&actual.clean_false_alarm_n3, &expected.clean_false_alarm_n3)
        && ratio_metrics_match(&actual.format_compliance, &expected.format_compliance)
}

fn ratio_metrics_match(a: &RatioMetric, b: &RatioMetric) -> bool {
    if a.numerator != b.numerator || a.denominator != b.denominator {
        return false;
    }
    match (a.ratio, b.ratio) {
        (None, None) => true,
        (Some(x), Some(y)) => x.is_finite() && y.is_finite() && (x - y).abs() <= 1e-9,
        _ => false,
    }
}

fn compute_safe_ratio(metric: &RatioMetric) -> f64 {
    if metric.denominator == 0 {
        return 0.0;
    }
    let value = (metric.numerator as f64) / (metric.denominator as f64);
    if value.is_finite() { value } else { 0.0 }
}

fn sanitize_delta(delta: f64) -> f64 {
    if !delta.is_finite() || delta == 0.0 {
        0.0
    } else {
        delta
    }
}

fn exceeds_false_alarm_delta_cap(baseline: &RatioMetric, candidate: &RatioMetric) -> bool {
    let n1 = u128::from(baseline.numerator);
    let d1 = u128::from(baseline.denominator);
    let n2 = u128::from(candidate.numerator);
    let d2 = u128::from(candidate.denominator);

    if d2 == 0 {
        return false;
    }
    if d1 == 0 {
        return n2 > d2 / FALSE_ALARM_DELTA_DIVISOR;
    }

    let lhs_raw = n2 * d1;
    let rhs_raw = n1 * d2;
    if lhs_raw <= rhs_raw {
        return false;
    }
    let diff = lhs_raw - rhs_raw;
    let prod = d1 * d2;
    diff > prod / FALSE_ALARM_DELTA_DIVISOR
}
