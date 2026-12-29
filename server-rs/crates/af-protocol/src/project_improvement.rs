use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

pub const IMPROVEMENT_INPUT_SCHEMA: &str = "improvement-input/1";
pub const IMPROVEMENT_REPORT_SCHEMA: &str = "improvement-report/1";

pub const IMPROVEMENT_CHECK_HISTORY: &str = "history";
pub const IMPROVEMENT_CHECK_COMPUTE: &str = "compute";
pub const IMPROVEMENT_CHECK_TOOLS: &str = "tools";
pub const IMPROVEMENT_CHECK_TESTS: &str = "tests";
pub const IMPROVEMENT_CHECK_CI: &str = "ci";
pub const IMPROVEMENT_IMPLEMENTED_CHECKS: [&str; 5] =
    ["history", "compute", "tools", "tests", "ci"];
pub const IMPROVEMENT_LOCAL_CHECKS: [&str; 5] = ["history", "compute", "tools", "tests", "ci"];
pub const IMPROVEMENT_COMMIT_REQUIRED_CHECKS: [&str; 2] = ["tests", "ci"];
pub const IMPROVEMENT_REQUIRED_GENERAL_CHECKS: [&str; 3] =
    ["evidence_refs", "scope_check", "report_consistency"];
pub const IMPROVEMENT_REQUIRED_CODING_CHECKS: [&str; 4] = [
    "evidence_refs",
    "scope_check",
    "report_consistency",
    "head_commit",
];
pub const IMPROVEMENT_ALLOWED_P0_CHECKS: [&str; 8] = [
    "history",
    "compute",
    "tools",
    "performance",
    "recurrence",
    "cost",
    "tests",
    "ci",
];
pub const IMPROVEMENT_ALLOWED_P0_ACTION_KINDS: [&str; 5] = [
    "general_proposal",
    "code_delegation",
    "lesson_add",
    "doc_draft",
    "bot_instruction_proposal",
];
pub const IMPROVEMENT_APPROVAL_ID_PREFIX: &str = "impr_appr_";

pub fn is_improvement_approval_id(approval_id: &str) -> bool {
    approval_id
        .trim()
        .starts_with(IMPROVEMENT_APPROVAL_ID_PREFIX)
}

const REPORT_ONLY_TOKENS: [&str; 49] = [
    "auth",
    "authn",
    "authz",
    "authentication",
    "authorization",
    "oauth",
    "oidc",
    "saml",
    "jwt",
    "sso",
    "billing",
    "payment",
    "payments",
    "invoice",
    "invoices",
    "charge",
    "charges",
    "refund",
    "refunds",
    "payout",
    "payouts",
    "financial",
    "finance",
    "ledger",
    "migration",
    "migrations",
    "migrate",
    "migrating",
    "schema",
    "delete",
    "deleted",
    "deleting",
    "deletion",
    "remove",
    "removal",
    "drop",
    "dropped",
    "dropping",
    "purge",
    "purged",
    "purging",
    "truncate",
    "truncated",
    "destroy",
    "destroying",
    "destructive",
    "wipe",
    "wiping",
    "security",
];
const REPORT_ONLY_EXTRA_TOKENS: [&str; 12] = [
    "secret",
    "secrets",
    "credential",
    "credentials",
    "password",
    "passwords",
    "token",
    "tokens",
    "apikey",
    "permission",
    "permissions",
    "backlog",
];
const REPORT_ONLY_PHRASES: [&str; 18] = [
    "bulk close",
    "batch close",
    "mass close",
    "close all issues",
    "close all prs",
    "close issues",
    "close prs",
    "closing all issues",
    "closing all prs",
    "bulk delete",
    "mass delete",
    "api key",
    "access token",
    "data migration",
    "schema migration",
    "db migration",
    "database migration",
    "drop table",
];
const REPORT_ONLY_KO_TERMS: [&str; 24] = [
    "결제",
    "청구",
    "환불",
    "송금",
    "정산",
    "인증",
    "권한",
    "비밀",
    "비밀번호",
    "암호",
    "토큰",
    "자격증명",
    "자격 증명",
    "데이터 이전",
    "데이터이전",
    "마이그레이션",
    "스키마 변경",
    "삭제",
    "폐기",
    "초기화",
    "파괴",
    "영구 제거",
    "일괄 닫기",
    "이슈 일괄",
];
const REPORT_ONLY_KO_EXTRA_TERMS: [&str; 3] = ["pr 일괄", "대량 닫기", "대량 삭제"];

fn normalize_report_only_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn matches_report_only_token(tok: &str) -> bool {
    REPORT_ONLY_TOKENS.contains(&tok)
        || REPORT_ONLY_EXTRA_TOKENS.contains(&tok)
        || tok == "auth"
        || tok.starts_with("authenticat")
        || tok.starts_with("authoriz")
        || tok == "oauth"
        || tok.starts_with("credenti")
        || tok.starts_with("secret")
        || tok.starts_with("token")
        || tok.starts_with("delet")
        || tok.starts_with("remov")
        || tok.starts_with("purg")
        || tok.starts_with("truncat")
        || tok.starts_with("destroy")
        || tok == "drop"
        || tok == "dropping"
        || tok == "dropped"
        || tok.starts_with("migrat")
        || tok.starts_with("schema")
        || tok.starts_with("payment")
        || tok.starts_with("billing")
        || tok.starts_with("invoic")
        || tok.starts_with("refund")
        || tok == "charge"
        || tok == "charges"
        || tok == "charging"
        || tok == "charged"
}

fn compact_report_only_ko(normalized: &str) -> String {
    normalized.chars().filter(|c| !c.is_whitespace()).collect()
}

pub fn contains_report_only_term(raw: &str) -> bool {
    let normalized = normalize_report_only_text(raw);
    if normalized.is_empty() {
        return false;
    }
    let compact_ko = compact_report_only_ko(&normalized);
    if REPORT_ONLY_PHRASES.iter().any(|p| normalized.contains(p))
        || REPORT_ONLY_KO_TERMS
            .iter()
            .any(|p| normalized.contains(p) || compact_ko.contains(&compact_report_only_ko(p)))
        || REPORT_ONLY_KO_EXTRA_TERMS
            .iter()
            .any(|p| normalized.contains(p) || compact_ko.contains(&compact_report_only_ko(p)))
    {
        return true;
    }
    normalized
        .split(' ')
        .any(|tok| !tok.is_empty() && matches_report_only_token(tok))
}

pub fn is_report_only_candidate(
    check_key: &str,
    action_kind: &str,
    target: &str,
    task: &str,
) -> bool {
    let ck = check_key.trim().to_ascii_lowercase();
    if !IMPROVEMENT_ALLOWED_P0_CHECKS.contains(&ck.as_str()) {
        return true;
    }
    let ak = action_kind.trim().to_ascii_lowercase();
    if !IMPROVEMENT_ALLOWED_P0_ACTION_KINDS.contains(&ak.as_str()) {
        return true;
    }
    if target.trim().is_empty() || task.trim().is_empty() {
        return true;
    }
    contains_report_only_term(target) || contains_report_only_term(task)
}

pub fn is_report_only_candidate_with_risk(
    check_key: &str,
    action_kind: &str,
    target: &str,
    task: &str,
    risk: Option<&str>,
) -> bool {
    let Some(risk_raw) = risk.map(str::trim) else {
        return true;
    };
    if ImprovementCandidateRisk::parse_strict(risk_raw).is_none() {
        return true;
    }
    is_report_only_candidate(check_key, action_kind, target, task)
}

pub fn required_refutation_checks(check_scope: &str) -> &'static [&'static str] {
    if check_scope == "coding" {
        &IMPROVEMENT_REQUIRED_CODING_CHECKS
    } else {
        &IMPROVEMENT_REQUIRED_GENERAL_CHECKS
    }
}

fn canonical_f64_token(value: f64) -> String {
    let normalized = if value == 0.0 { 0.0 } else { value };
    format!("{:016x}", normalized.to_bits())
}

fn observation_digest_value(obs: &Observation) -> serde_json::Value {
    serde_json::json!({
        "commit": obs.commit,
        "environment": obs.environment,
        "inputDigest": obs.input_digest,
        "valueBits": canonical_f64_token(obs.value),
        "samples": obs.samples,
        "evidenceRefs": obs.evidence_refs,
    })
}

pub fn canonical_candidate_evidence_payload(
    project_id: &str,
    finding: &ImprovementFinding,
    commit: Option<&str>,
    measurement_ids: &[String],
    evidence_refs: &[String],
    verified_refs: &[String],
    measurements: &[&ImprovementMeasurementRecord],
) -> String {
    let measurement_values: Vec<serde_json::Value> = measurements
        .iter()
        .map(|m| {
            serde_json::json!({
                "id": m.id,
                "projectId": m.project_id,
                "check": m.check,
                "target": m.target,
                "metric": m.metric,
                "unit": m.unit,
                "lowerIsBetter": m.lower_is_better,
                "before": observation_digest_value(&m.before),
                "after": m.after.as_ref().map(observation_digest_value),
                "improvementBits": m.improvement.map(canonical_f64_token),
                "improvementPctBits": m.improvement_pct.map(canonical_f64_token),
            })
        })
        .collect();
    serde_json::json!({
        "projectId": project_id,
        "check": finding.check,
        "target": finding.target,
        "reasonCode": finding.reason_code,
        "commit": commit,
        "measurementIds": measurement_ids,
        "evidenceRefs": evidence_refs,
        "verifiedRefs": verified_refs,
        "measurements": measurement_values,
    })
    .to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImprovementValidationError {
    pub field: String,
    pub reason_code: &'static str,
}

impl ImprovementValidationError {
    pub fn new(field: impl Into<String>, reason_code: &'static str) -> Self {
        Self {
            field: field.into(),
            reason_code,
        }
    }
}

impl fmt::Display for ImprovementValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.reason_code)
    }
}

impl std::error::Error for ImprovementValidationError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Span {
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub from_ms: i64,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub until_ms: i64,
}

impl Span {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        if self.from_ms >= self.until_ms {
            return Err(ImprovementValidationError::new(field, "invalid_span"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistorySource {
    pub device_id: String,
    pub source_id: String,
    pub installed: Option<bool>,
    pub retention_from_ms: Option<i64>,
    pub last_sync_ms: Option<i64>,
    pub covered: Vec<Span>,
    pub cursor: Option<String>,
}

impl HistorySource {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        if self.device_id.trim().is_empty() {
            return Err(ImprovementValidationError::new(
                format!("{field}.deviceId"),
                "empty_field",
            ));
        }
        if !is_valid_alias(&self.device_id) {
            return Err(ImprovementValidationError::new(
                format!("{field}.deviceId"),
                "invalid_identifier",
            ));
        }
        if self.source_id.trim().is_empty() {
            return Err(ImprovementValidationError::new(
                format!("{field}.sourceId"),
                "empty_field",
            ));
        }
        if !is_valid_alias(&self.source_id) {
            return Err(ImprovementValidationError::new(
                format!("{field}.sourceId"),
                "invalid_identifier",
            ));
        }
        for (idx, span) in self.covered.iter().enumerate() {
            span.validate(&format!("{field}.covered[{idx}]"))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputeSample {
    pub id: String,
    pub at_ms: i64,
    pub target: String,
    pub evidence_ref: String,
    pub device_id: String,
    pub cpu_busy_ratio: Option<f64>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub waiting_tasks_count: u32,
}

impl ComputeSample {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.id, format!("{field}.id"))?;
        validate_alias(&self.target, format!("{field}.target"))?;
        validate_alias(&self.evidence_ref, format!("{field}.evidenceRef"))?;
        validate_alias(&self.device_id, format!("{field}.deviceId"))?;
        if let Some(ratio) = self.cpu_busy_ratio
            && (!ratio.is_finite() || !(0.0..=1.0).contains(&ratio))
        {
            return Err(ImprovementValidationError::new(
                format!("{field}.cpuBusyRatio"),
                "invalid_ratio",
            ));
        }
        if let (Some(used), Some(total)) = (self.memory_used_bytes, self.memory_total_bytes)
            && used > total
        {
            return Err(ImprovementValidationError::new(
                format!("{field}.memoryUsedBytes"),
                "invalid_memory_range",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolsSample {
    pub id: String,
    pub at_ms: i64,
    pub target: String,
    pub evidence_ref: String,
    pub turn_id: String,
    pub call_id: String,
    pub tool: String,
    pub duration_ms: Option<u64>,
    pub retry_of: Option<String>,
}

impl ToolsSample {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.id, format!("{field}.id"))?;
        validate_alias(&self.target, format!("{field}.target"))?;
        validate_alias(&self.evidence_ref, format!("{field}.evidenceRef"))?;
        validate_alias(&self.turn_id, format!("{field}.turnId"))?;
        validate_alias(&self.call_id, format!("{field}.callId"))?;
        validate_alias(&self.tool, format!("{field}.tool"))?;
        if let Some(retry_of) = self.retry_of.as_deref() {
            validate_alias(retry_of, format!("{field}.retryOf"))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestsSample {
    pub id: String,
    pub at_ms: i64,
    pub target: String,
    pub evidence_ref: String,
    pub run_id: String,
    pub seconds: f64,
    pub passed: u32,
    pub failed: u32,
    pub ignored: u32,
    pub exit_code: i32,
}

impl TestsSample {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.id, format!("{field}.id"))?;
        validate_alias(&self.target, format!("{field}.target"))?;
        validate_alias(&self.evidence_ref, format!("{field}.evidenceRef"))?;
        validate_alias(&self.run_id, format!("{field}.runId"))?;
        if !self.seconds.is_finite() || self.seconds < 0.0 {
            return Err(ImprovementValidationError::new(
                format!("{field}.seconds"),
                "invalid_value",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CiSample {
    pub id: String,
    pub at_ms: i64,
    pub target: String,
    pub evidence_ref: String,
    pub run_id: String,
    pub job_id: String,
    pub needs: Vec<String>,
    pub duration_ms: u64,
    pub success: bool,
}

impl CiSample {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.id, format!("{field}.id"))?;
        validate_alias(&self.target, format!("{field}.target"))?;
        validate_alias(&self.evidence_ref, format!("{field}.evidenceRef"))?;
        validate_alias(&self.run_id, format!("{field}.runId"))?;
        validate_alias(&self.job_id, format!("{field}.jobId"))?;
        let mut seen_needs = BTreeSet::new();
        for (idx, dep) in self.needs.iter().enumerate() {
            let dep_field = format!("{field}.needs[{idx}]");
            validate_alias(dep, dep_field.clone())?;
            if !seen_needs.insert(dep.as_str()) {
                return Err(ImprovementValidationError::new(
                    dep_field,
                    "duplicate_dependency",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImprovementSample {
    Compute(ComputeSample),
    Tools(ToolsSample),
    Tests(TestsSample),
    Ci(CiSample),
}

impl ImprovementSample {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Compute(_) => IMPROVEMENT_CHECK_COMPUTE,
            Self::Tools(_) => IMPROVEMENT_CHECK_TOOLS,
            Self::Tests(_) => IMPROVEMENT_CHECK_TESTS,
            Self::Ci(_) => IMPROVEMENT_CHECK_CI,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Compute(sample) => &sample.id,
            Self::Tools(sample) => &sample.id,
            Self::Tests(sample) => &sample.id,
            Self::Ci(sample) => &sample.id,
        }
    }

    pub fn at_ms(&self) -> i64 {
        match self {
            Self::Compute(sample) => sample.at_ms,
            Self::Tools(sample) => sample.at_ms,
            Self::Tests(sample) => sample.at_ms,
            Self::Ci(sample) => sample.at_ms,
        }
    }

    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        match self {
            Self::Compute(sample) => sample.validate(field),
            Self::Tools(sample) => sample.validate(field),
            Self::Tests(sample) => sample.validate(field),
            Self::Ci(sample) => sample.validate(field),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementInput {
    pub schema: String,
    pub project_id: String,
    pub commit: Option<String>,
    pub as_of_ms: i64,
    pub environment: String,
    pub input_digest: String,
    pub checks: Vec<String>,
    pub sources: Vec<HistorySource>,
    pub samples: Vec<ImprovementSample>,
}

impl ImprovementInput {
    pub fn validate(&self) -> Result<(), ImprovementValidationError> {
        if self.schema != IMPROVEMENT_INPUT_SCHEMA {
            return Err(ImprovementValidationError::new(
                "schema",
                "unsupported_schema",
            ));
        }
        if self.project_id.trim().is_empty() {
            return Err(ImprovementValidationError::new("projectId", "empty_field"));
        }
        if self.environment.trim().is_empty() {
            return Err(ImprovementValidationError::new(
                "environment",
                "empty_field",
            ));
        }
        if !is_sha256_hex(&self.input_digest) {
            return Err(ImprovementValidationError::new(
                "inputDigest",
                "invalid_digest",
            ));
        }
        if self.checks.is_empty() {
            return Err(ImprovementValidationError::new("checks", "empty_checks"));
        }
        let mut seen_checks = BTreeSet::new();
        let mut needs_commit = false;
        for (idx, check) in self.checks.iter().enumerate() {
            let field = format!("checks[{idx}]");
            if !IMPROVEMENT_LOCAL_CHECKS.contains(&check.as_str()) {
                return Err(ImprovementValidationError::new(field, "unknown_check"));
            }
            if !seen_checks.insert(check.as_str()) {
                return Err(ImprovementValidationError::new(field, "duplicate_check"));
            }
            if IMPROVEMENT_COMMIT_REQUIRED_CHECKS.contains(&check.as_str()) {
                needs_commit = true;
            }
        }
        if needs_commit && self.commit.is_none() {
            return Err(ImprovementValidationError::new("commit", "missing_commit"));
        }
        if !needs_commit && self.commit.is_some() {
            return Err(ImprovementValidationError::new(
                "commit",
                "unexpected_commit",
            ));
        }
        if let Some(commit) = self.commit.as_deref()
            && !is_full_commit_hex(commit)
        {
            return Err(ImprovementValidationError::new("commit", "invalid_commit"));
        }
        for (idx, check) in self.checks.iter().enumerate() {
            if !IMPROVEMENT_IMPLEMENTED_CHECKS.contains(&check.as_str()) {
                return Err(ImprovementValidationError::new(
                    format!("checks[{idx}]"),
                    "unimplemented_check",
                ));
            }
        }
        let mut seen_sources = BTreeSet::new();
        for (idx, source) in self.sources.iter().enumerate() {
            let field = format!("sources[{idx}]");
            source.validate(&field)?;
            if !seen_sources.insert((source.device_id.as_str(), source.source_id.as_str())) {
                return Err(ImprovementValidationError::new(field, "duplicate_source"));
            }
        }
        for (idx, sample) in self.samples.iter().enumerate() {
            let field = format!("samples[{idx}]");
            if !seen_checks.contains(sample.kind()) {
                return Err(ImprovementValidationError::new(
                    format!("{field}.kind"),
                    "unrequested_sample_kind",
                ));
            }
            sample.validate(&field)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub commit: Option<String>,
    pub environment: String,
    pub input_digest: String,
    pub value: f64,
    pub samples: u32,
    pub evidence_refs: Vec<String>,
}

impl Observation {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        if let Some(commit) = self.commit.as_deref()
            && !is_full_commit_hex(commit)
        {
            return Err(ImprovementValidationError::new(
                format!("{field}.commit"),
                "invalid_commit",
            ));
        }
        if self.environment.trim().is_empty() {
            return Err(ImprovementValidationError::new(
                format!("{field}.environment"),
                "empty_field",
            ));
        }
        if !is_sha256_hex(&self.input_digest) {
            return Err(ImprovementValidationError::new(
                format!("{field}.inputDigest"),
                "invalid_digest",
            ));
        }
        if !self.value.is_finite() || self.value < 0.0 {
            return Err(ImprovementValidationError::new(
                format!("{field}.value"),
                "invalid_value",
            ));
        }
        if self.samples < 1 {
            return Err(ImprovementValidationError::new(
                format!("{field}.samples"),
                "invalid_samples",
            ));
        }
        if self.evidence_refs.is_empty() || self.evidence_refs.iter().any(|r| r.trim().is_empty()) {
            return Err(ImprovementValidationError::new(
                format!("{field}.evidenceRefs"),
                "empty_evidence_refs",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementMeasurementRecord {
    pub id: String,
    pub project_id: String,
    pub check: String,
    pub target: String,
    pub metric: String,
    pub unit: String,
    pub lower_is_better: bool,
    pub before: Observation,
    pub after: Option<Observation>,
    pub improvement: Option<f64>,
    pub improvement_pct: Option<f64>,
    pub reproduce: Vec<String>,
    pub rollback: String,
    pub verified_scope: Vec<String>,
    pub unverified_scope: Vec<String>,
}

impl ImprovementMeasurementRecord {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        for (key, value) in [
            ("id", self.id.as_str()),
            ("projectId", self.project_id.as_str()),
            ("check", self.check.as_str()),
            ("target", self.target.as_str()),
            ("metric", self.metric.as_str()),
            ("unit", self.unit.as_str()),
            ("rollback", self.rollback.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(ImprovementValidationError::new(
                    format!("{field}.{key}"),
                    "empty_field",
                ));
            }
        }
        self.before.validate(&format!("{field}.before"))?;
        match &self.after {
            Some(after) => after.validate(&format!("{field}.after"))?,
            None => {
                if self.improvement.is_some() {
                    return Err(ImprovementValidationError::new(
                        format!("{field}.improvement"),
                        "unexpected_delta_without_after",
                    ));
                }
                if self.improvement_pct.is_some() {
                    return Err(ImprovementValidationError::new(
                        format!("{field}.improvementPct"),
                        "unexpected_delta_without_after",
                    ));
                }
            }
        }
        if let Some(improvement) = self.improvement
            && !improvement.is_finite()
        {
            return Err(ImprovementValidationError::new(
                format!("{field}.improvement"),
                "invalid_value",
            ));
        }
        if let Some(pct) = self.improvement_pct {
            if !pct.is_finite() {
                return Err(ImprovementValidationError::new(
                    format!("{field}.improvementPct"),
                    "invalid_value",
                ));
            }
            if self.before.value == 0.0 {
                return Err(ImprovementValidationError::new(
                    format!("{field}.improvementPct"),
                    "division_by_zero",
                ));
            }
        }
        if self.reproduce.is_empty() || self.reproduce.iter().any(|s| s.trim().is_empty()) {
            return Err(ImprovementValidationError::new(
                format!("{field}.reproduce"),
                "empty_reproduce",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CoverageRetention {
    Sufficient,
    Short,
    Unknown,
    NotInstalled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceCoverage {
    pub device_id: String,
    pub source_id: String,
    pub retention: CoverageRetention,
    pub missing: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementFinding {
    pub check: String,
    pub target: String,
    pub measurement_ids: Vec<String>,
    pub reason_code: String,
}

impl ImprovementFinding {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        for (key, value) in [
            ("check", self.check.as_str()),
            ("target", self.target.as_str()),
            ("reasonCode", self.reason_code.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(ImprovementValidationError::new(
                    format!("{field}.{key}"),
                    "empty_field",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementGap {
    pub check: String,
    pub target: String,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementReport {
    pub schema: String,
    pub project_id: String,
    pub commit: Option<String>,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub as_of_ms: i64,
    pub coverage: Vec<SourceCoverage>,
    pub measurements: Vec<ImprovementMeasurementRecord>,
    pub findings: Vec<ImprovementFinding>,
    pub gaps: Vec<ImprovementGap>,
}

impl ImprovementReport {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        if self.schema != IMPROVEMENT_REPORT_SCHEMA {
            return Err(ImprovementValidationError::new(
                format!("{field}.schema"),
                "unsupported_schema",
            ));
        }
        if self.project_id.trim().is_empty() {
            return Err(ImprovementValidationError::new(
                format!("{field}.projectId"),
                "empty_field",
            ));
        }
        if let Some(commit) = self.commit.as_deref()
            && !is_full_commit_hex(commit)
        {
            return Err(ImprovementValidationError::new(
                format!("{field}.commit"),
                "invalid_commit",
            ));
        }
        for (idx, measurement) in self.measurements.iter().enumerate() {
            measurement.validate(&format!("{field}.measurements[{idx}]"))?;
        }
        for (idx, finding) in self.findings.iter().enumerate() {
            finding.validate(&format!("{field}.findings[{idx}]"))?;
        }
        Ok(())
    }
}

pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_full_commit_hex(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RefutationVerdict {
    Proceed,
    Keep,
    NeedsCheck,
}

impl RefutationVerdict {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proceed => "proceed",
            Self::Keep => "keep",
            Self::NeedsCheck => "needs_check",
        }
    }

    pub fn parse_strict(raw: &str) -> Option<Self> {
        match raw.trim() {
            "proceed" => Some(Self::Proceed),
            "keep" => Some(Self::Keep),
            "needs_check" => Some(Self::NeedsCheck),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImprovementReportStatus {
    Running,
    Ready,
    Failed,
}

impl ImprovementReportStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }

    pub fn parse_strict(raw: &str) -> Option<Self> {
        match raw.trim() {
            "running" => Some(Self::Running),
            "ready" => Some(Self::Ready),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImprovementCandidateRisk {
    Low,
    Medium,
    High,
}

impl ImprovementCandidateRisk {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn parse_strict(raw: &str) -> Option<Self> {
        match raw.trim() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementMessageReportRef {
    pub message_id: String,
}

impl ImprovementMessageReportRef {
    pub fn validate(&self, field: &str) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.message_id, format!("{field}.messageId"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum ImprovementReportSource {
    MessageRef(ImprovementMessageReportRef),
    Structured(Box<ImprovementReport>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateImprovementReportRequest {
    pub bot_id: String,
    pub conversation_id: String,
    pub client_message_id: String,
    pub report: ImprovementReportSource,
}

impl CreateImprovementReportRequest {
    pub fn validate(&self) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.bot_id, "botId".to_string())?;
        validate_alias(&self.conversation_id, "conversationId".to_string())?;
        validate_alias(&self.client_message_id, "clientMessageId".to_string())?;
        match &self.report {
            ImprovementReportSource::MessageRef(msg_ref) => msg_ref.validate("report"),
            ImprovementReportSource::Structured(report) => report.validate("report"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateImprovementReportResponse {
    pub report_id: String,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub revision: u64,
    pub message_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementCandidateSummary {
    pub id: String,
    pub target: String,
    pub task: String,
    pub risk: ImprovementCandidateRisk,
    pub measurement_ids: Vec<String>,
    pub verdict: RefutationVerdict,
    pub reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub approval_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub handoff_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub handoff_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetImprovementReportResponse {
    pub report_id: String,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub revision: u64,
    pub project_id: String,
    pub conversation_id: String,
    pub status_code: ImprovementReportStatus,
    pub candidates: Vec<ImprovementCandidateSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub selected_candidate_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RefuteImprovementCandidateRequest {
    pub candidate_id: String,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub expected_revision: u64,
    pub client_message_id: String,
}

impl RefuteImprovementCandidateRequest {
    pub fn validate(&self) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.candidate_id, "candidateId".to_string())?;
        if self.expected_revision < 1 {
            return Err(ImprovementValidationError::new(
                "expectedRevision",
                "invalid_revision",
            ));
        }
        validate_alias(&self.client_message_id, "clientMessageId".to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RefuteImprovementCandidateResponse {
    pub report_id: String,
    pub candidate_id: String,
    pub review_turn_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectImprovementCandidateRequest {
    pub candidate_id: String,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub expected_revision: u64,
    pub client_message_id: String,
}

impl SelectImprovementCandidateRequest {
    pub fn validate(&self) -> Result<(), ImprovementValidationError> {
        validate_alias(&self.candidate_id, "candidateId".to_string())?;
        if self.expected_revision < 1 {
            return Err(ImprovementValidationError::new(
                "expectedRevision",
                "invalid_revision",
            ));
        }
        validate_alias(&self.client_message_id, "clientMessageId".to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectImprovementCandidateResponse {
    pub report_id: String,
    pub candidate_id: String,
    pub approval_id: String,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub policy_epoch: i64,
    pub payload_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostRefutationOutcome {
    pub report_id: String,
    pub candidate_id: String,
    pub expected_revision: u64,
    pub base_sha: Option<String>,
    pub evidence_digest: String,
    pub proposer_id: String,
    pub reviewer_id: String,
    pub review_turn_id: String,
    pub checks: Vec<String>,
    pub evidence_refs: Vec<String>,
    pub counter_evidence: Vec<String>,
    pub unchecked: Vec<String>,
    pub verdict: RefutationVerdict,
}

fn validate_alias(value: &str, field: String) -> Result<(), ImprovementValidationError> {
    if value.trim().is_empty() {
        return Err(ImprovementValidationError::new(field, "empty_field"));
    }
    if !is_valid_alias(value) {
        return Err(ImprovementValidationError::new(field, "invalid_identifier"));
    }
    Ok(())
}

fn is_valid_alias(value: &str) -> bool {
    value.trim() == value && !value.contains(':') && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn valid_input() -> ImprovementInput {
        ImprovementInput {
            schema: IMPROVEMENT_INPUT_SCHEMA.to_string(),
            project_id: "agentflow-desk".to_string(),
            commit: None,
            as_of_ms: 1_798_416_000_000,
            environment: "lab-a".to_string(),
            input_digest: DIGEST.to_string(),
            checks: vec!["history".to_string()],
            sources: vec![HistorySource {
                device_id: "dev-a".to_string(),
                source_id: "log-a".to_string(),
                installed: Some(true),
                retention_from_ms: Some(1_795_824_000_000),
                last_sync_ms: Some(1_798_416_000_000),
                covered: vec![Span {
                    from_ms: 1_795_824_000_000,
                    until_ms: 1_798_416_000_000,
                }],
                cursor: None,
            }],
            samples: Vec::new(),
        }
    }

    fn valid_observation() -> Observation {
        Observation {
            commit: None,
            environment: "lab-a".to_string(),
            input_digest: DIGEST.to_string(),
            value: 100.0,
            samples: 1,
            evidence_refs: vec!["ev-1".to_string()],
        }
    }

    #[test]
    fn valid_input_passes_and_roundtrips_camel_case() {
        let input = valid_input();
        assert_eq!(input.validate(), Ok(()));
        let wire = serde_json::to_value(&input).expect("serialize input");
        assert_eq!(wire["projectId"], "agentflow-desk");
        assert_eq!(wire["inputDigest"], DIGEST);
        let parsed: ImprovementInput = serde_json::from_value(wire).expect("parse input");
        assert_eq!(parsed, input);
    }

    #[test]
    fn rejects_unknown_fields_and_bad_schema_or_span() {
        let mut wire = serde_json::to_value(valid_input()).expect("serialize");
        wire["unexpected"] = json!(true);
        assert!(serde_json::from_value::<ImprovementInput>(wire).is_err());

        let mut bad_schema = valid_input();
        bad_schema.schema = "improvement-input/2".to_string();
        assert_eq!(
            bad_schema.validate().unwrap_err().reason_code,
            "unsupported_schema"
        );

        let mut inverted = valid_input();
        inverted.sources[0].covered[0] = Span {
            from_ms: 100,
            until_ms: 100,
        };
        assert_eq!(inverted.validate().unwrap_err().reason_code, "invalid_span");
    }

    #[test]
    fn validates_checks_dedup_digest_and_unimplemented() {
        let mut empty = valid_input();
        empty.checks.clear();
        assert_eq!(empty.validate().unwrap_err().reason_code, "empty_checks");

        let mut dup = valid_input();
        dup.checks = vec!["history".to_string(), "history".to_string()];
        assert_eq!(dup.validate().unwrap_err().reason_code, "duplicate_check");

        let mut tests_ok = valid_input();
        tests_ok.checks = vec!["tests".to_string()];
        tests_ok.commit = Some("b".repeat(40));
        assert_eq!(tests_ok.validate(), Ok(()));

        let mut ci_ok = valid_input();
        ci_ok.checks = vec!["ci".to_string()];
        ci_ok.commit = Some("c".repeat(40));
        assert_eq!(ci_ok.validate(), Ok(()));

        let mut upper_commit = valid_input();
        upper_commit.checks = vec!["tests".to_string()];
        upper_commit.commit = Some("B".repeat(40));
        assert_eq!(
            upper_commit.validate().unwrap_err().reason_code,
            "invalid_commit"
        );

        let mut len64_commit = valid_input();
        len64_commit.checks = vec!["tests".to_string()];
        len64_commit.commit = Some("b".repeat(64));
        assert_eq!(
            len64_commit.validate().unwrap_err().reason_code,
            "invalid_commit"
        );

        let mut compute_ok = valid_input();
        compute_ok.checks = vec!["compute".to_string()];
        assert_eq!(compute_ok.validate(), Ok(()));

        let mut tools_ok = valid_input();
        tools_ok.checks = vec!["tools".to_string()];
        assert_eq!(tools_ok.validate(), Ok(()));

        let mut compute_with_commit = valid_input();
        compute_with_commit.checks = vec!["compute".to_string()];
        compute_with_commit.commit = Some("b".repeat(40));
        assert_eq!(
            compute_with_commit.validate().unwrap_err().reason_code,
            "unexpected_commit"
        );

        let mut unknown = valid_input();
        unknown.checks = vec!["magic".to_string()];
        assert_eq!(unknown.validate().unwrap_err().reason_code, "unknown_check");

        let mut bad_digest = valid_input();
        bad_digest.input_digest = "abcd".to_string();
        assert_eq!(
            bad_digest.validate().unwrap_err().reason_code,
            "invalid_digest"
        );

        let mut dup_source = valid_input();
        let copy = dup_source.sources[0].clone();
        dup_source.sources.push(copy);
        assert_eq!(
            dup_source.validate().unwrap_err().reason_code,
            "duplicate_source"
        );

        let mut unexpected_commit = valid_input();
        unexpected_commit.commit = Some("b".repeat(40));
        assert_eq!(
            unexpected_commit.validate().unwrap_err().reason_code,
            "unexpected_commit"
        );

        let mut bad_priority_unknown = valid_input();
        bad_priority_unknown.checks = vec!["compute".to_string(), "magic".to_string()];
        assert_eq!(
            bad_priority_unknown.validate().unwrap_err().reason_code,
            "unknown_check"
        );

        let mut bad_priority_dup = valid_input();
        bad_priority_dup.checks = vec!["tests".to_string(), "tests".to_string()];
        assert_eq!(
            bad_priority_dup.validate().unwrap_err().reason_code,
            "duplicate_check"
        );

        let mut missing_commit = valid_input();
        missing_commit.checks = vec!["tests".to_string()];
        assert_eq!(
            missing_commit.validate().unwrap_err().reason_code,
            "missing_commit"
        );

        let mut bad_commit = valid_input();
        bad_commit.checks = vec!["tests".to_string()];
        bad_commit.commit = Some("not-hex".to_string());
        assert_eq!(
            bad_commit.validate().unwrap_err().reason_code,
            "invalid_commit"
        );

        let mut unrequested_sample = valid_input();
        unrequested_sample.samples = vec![ImprovementSample::Compute(ComputeSample {
            id: "s1".to_string(),
            at_ms: 1_798_416_000_000,
            target: "dev-a".to_string(),
            evidence_ref: "ev-1".to_string(),
            device_id: "dev-a".to_string(),
            cpu_busy_ratio: Some(0.5),
            memory_used_bytes: Some(8),
            memory_total_bytes: Some(10),
            waiting_tasks_count: 1,
        })];
        assert_eq!(
            unrequested_sample.validate().unwrap_err().reason_code,
            "unrequested_sample_kind"
        );

        let mut colon_device = valid_input();
        colon_device.sources[0].device_id = "a:b".to_string();
        assert_eq!(
            colon_device.validate().unwrap_err().reason_code,
            "invalid_identifier"
        );

        let mut colon_source = valid_input();
        colon_source.sources[0].source_id = "b:c".to_string();
        assert_eq!(
            colon_source.validate().unwrap_err().reason_code,
            "invalid_identifier"
        );

        let mut ctrl_device = valid_input();
        ctrl_device.sources[0].device_id = "dev\na".to_string();
        assert_eq!(
            ctrl_device.validate().unwrap_err().reason_code,
            "invalid_identifier"
        );
    }

    #[test]
    fn validates_observation_and_measurement_record() {
        let mut neg = valid_observation();
        neg.value = -1.0;
        assert_eq!(
            neg.validate("before").unwrap_err().reason_code,
            "invalid_value"
        );

        let mut nan = valid_observation();
        nan.value = f64::NAN;
        assert_eq!(
            nan.validate("before").unwrap_err().reason_code,
            "invalid_value"
        );

        let mut inf = valid_observation();
        inf.value = f64::INFINITY;
        assert_eq!(
            inf.validate("before").unwrap_err().reason_code,
            "invalid_value"
        );

        let mut zero_samples = valid_observation();
        zero_samples.samples = 0;
        assert_eq!(
            zero_samples.validate("before").unwrap_err().reason_code,
            "invalid_samples"
        );

        let record = ImprovementMeasurementRecord {
            id: "m1".to_string(),
            project_id: "agentflow-desk".to_string(),
            check: "history".to_string(),
            target: "dev-a:log-a".to_string(),
            metric: "missing_ms".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            before: valid_observation(),
            after: None,
            improvement: None,
            improvement_pct: None,
            reproduce: vec!["run-outcomes --improvement before.json".to_string()],
            rollback: "none".to_string(),
            verified_scope: vec!["dev-a".to_string()],
            unverified_scope: Vec::new(),
        };
        assert_eq!(record.validate("measurements[0]"), Ok(()));

        let mut bad_delta = record.clone();
        bad_delta.improvement = Some(10.0);
        assert_eq!(
            bad_delta
                .validate("measurements[0]")
                .unwrap_err()
                .reason_code,
            "unexpected_delta_without_after"
        );
    }

    #[test]
    fn retention_enum_uses_snake_case() {
        for (variant, expected) in [
            (CoverageRetention::Sufficient, "\"sufficient\""),
            (CoverageRetention::Short, "\"short\""),
            (CoverageRetention::Unknown, "\"unknown\""),
            (CoverageRetention::NotInstalled, "\"not_installed\""),
        ] {
            assert_eq!(serde_json::to_string(&variant).unwrap(), expected);
        }
    }

    #[test]
    fn validates_compute_and_tools_samples_and_roundtrips() {
        let compute = ImprovementSample::Compute(ComputeSample {
            id: "c1".to_string(),
            at_ms: 1_798_416_000_000,
            target: "dev-a".to_string(),
            evidence_ref: "ev-1".to_string(),
            device_id: "dev-a".to_string(),
            cpu_busy_ratio: Some(0.75),
            memory_used_bytes: Some(8),
            memory_total_bytes: Some(10),
            waiting_tasks_count: 3,
        });
        let tools = ImprovementSample::Tools(ToolsSample {
            id: "t1".to_string(),
            at_ms: 1_798_416_000_000,
            target: "read_file".to_string(),
            evidence_ref: "ev-2".to_string(),
            turn_id: "turn-1".to_string(),
            call_id: "call-1".to_string(),
            tool: "read_file".to_string(),
            duration_ms: Some(12),
            retry_of: None,
        });
        let mut input = valid_input();
        input.checks = vec!["compute".to_string(), "tools".to_string()];
        input.samples = vec![compute.clone(), tools.clone()];
        assert_eq!(input.validate(), Ok(()));
        let wire = serde_json::to_value(&input).expect("serialize");
        assert_eq!(wire["samples"][0]["kind"], "compute");
        assert_eq!(wire["samples"][0]["deviceId"], "dev-a");
        assert_eq!(wire["samples"][1]["kind"], "tools");
        assert_eq!(wire["samples"][1]["callId"], "call-1");
        let parsed: ImprovementInput = serde_json::from_value(wire).expect("parse");
        assert_eq!(parsed, input);

        let mut bad_cpu = compute.clone();
        if let ImprovementSample::Compute(ref mut s) = bad_cpu {
            s.cpu_busy_ratio = Some(1.1);
        }
        assert_eq!(
            bad_cpu.validate("samples[0]").unwrap_err().reason_code,
            "invalid_ratio"
        );

        let mut nan_cpu = compute.clone();
        if let ImprovementSample::Compute(ref mut s) = nan_cpu {
            s.cpu_busy_ratio = Some(f64::NAN);
        }
        assert_eq!(
            nan_cpu.validate("samples[0]").unwrap_err().reason_code,
            "invalid_ratio"
        );

        let mut bad_mem = compute.clone();
        if let ImprovementSample::Compute(ref mut s) = bad_mem {
            s.memory_used_bytes = Some(12);
            s.memory_total_bytes = Some(10);
        }
        assert_eq!(
            bad_mem.validate("samples[0]").unwrap_err().reason_code,
            "invalid_memory_range"
        );

        let mut zero_total_mem_invalid = compute.clone();
        if let ImprovementSample::Compute(ref mut s) = zero_total_mem_invalid {
            s.memory_used_bytes = Some(5);
            s.memory_total_bytes = Some(0);
        }
        assert_eq!(
            zero_total_mem_invalid
                .validate("samples[0]")
                .unwrap_err()
                .reason_code,
            "invalid_memory_range"
        );

        let mut zero_total_mem = compute;
        if let ImprovementSample::Compute(ref mut s) = zero_total_mem {
            s.memory_used_bytes = Some(0);
            s.memory_total_bytes = Some(0);
        }
        assert_eq!(zero_total_mem.validate("samples[0]"), Ok(()));

        let mut bad_retry = tools;
        if let ImprovementSample::Tools(ref mut s) = bad_retry {
            s.retry_of = Some("a:b".to_string());
        }
        assert_eq!(
            bad_retry.validate("samples[1]").unwrap_err().reason_code,
            "invalid_identifier"
        );
    }

    #[test]
    fn validates_tests_and_ci_samples_and_roundtrips() {
        let tests_sample = ImprovementSample::Tests(TestsSample {
            id: "ts1".to_string(),
            at_ms: 1_798_416_000_000,
            target: "server-tests".to_string(),
            evidence_ref: "ev-ts1".to_string(),
            run_id: "run-1".to_string(),
            seconds: 12.5,
            passed: 40,
            failed: 0,
            ignored: 2,
            exit_code: 0,
        });
        let ci_sample = ImprovementSample::Ci(CiSample {
            id: "ci1".to_string(),
            at_ms: 1_798_416_000_000,
            target: "ci-main".to_string(),
            evidence_ref: "ev-ci1".to_string(),
            run_id: "run-1".to_string(),
            job_id: "build".to_string(),
            needs: vec!["lint".to_string()],
            duration_ms: 10_000,
            success: true,
        });
        let mut input = valid_input();
        input.checks = vec!["tests".to_string(), "ci".to_string()];
        input.commit = Some("a".repeat(40));
        input.samples = vec![tests_sample.clone(), ci_sample.clone()];
        assert_eq!(input.validate(), Ok(()));
        let wire = serde_json::to_value(&input).expect("serialize");
        assert_eq!(wire["samples"][0]["kind"], "tests");
        assert_eq!(wire["samples"][0]["runId"], "run-1");
        assert_eq!(wire["samples"][1]["kind"], "ci");
        assert_eq!(wire["samples"][1]["jobId"], "build");
        let parsed: ImprovementInput = serde_json::from_value(wire).expect("parse");
        assert_eq!(parsed, input);

        let mut neg_seconds = tests_sample.clone();
        if let ImprovementSample::Tests(ref mut s) = neg_seconds {
            s.seconds = -0.1;
        }
        assert_eq!(
            neg_seconds.validate("samples[0]").unwrap_err().reason_code,
            "invalid_value"
        );

        let mut nan_seconds = tests_sample;
        if let ImprovementSample::Tests(ref mut s) = nan_seconds {
            s.seconds = f64::NAN;
        }
        assert_eq!(
            nan_seconds.validate("samples[0]").unwrap_err().reason_code,
            "invalid_value"
        );

        let mut dup_need = ci_sample.clone();
        if let ImprovementSample::Ci(ref mut s) = dup_need {
            s.needs = vec!["lint".to_string(), "lint".to_string()];
        }
        assert_eq!(
            dup_need.validate("samples[1]").unwrap_err().reason_code,
            "duplicate_dependency"
        );

        let mut blank_need = ci_sample;
        if let ImprovementSample::Ci(ref mut s) = blank_need {
            s.needs = vec![" ".to_string()];
        }
        assert_eq!(
            blank_need.validate("samples[1]").unwrap_err().reason_code,
            "empty_field"
        );
    }

    #[test]
    fn validates_refutation_dtos_and_rejects_unknown_fields() {
        assert_eq!(
            RefutationVerdict::parse_strict("proceed"),
            Some(RefutationVerdict::Proceed)
        );
        assert_eq!(
            RefutationVerdict::parse_strict("keep"),
            Some(RefutationVerdict::Keep)
        );
        assert_eq!(
            RefutationVerdict::parse_strict("needs_check"),
            Some(RefutationVerdict::NeedsCheck)
        );
        assert_eq!(RefutationVerdict::parse_strict("approve"), None);
        assert_eq!(RefutationVerdict::parse_strict("PROCEED"), None);

        let create_msg: CreateImprovementReportRequest = serde_json::from_value(json!({
            "botId": "bot-1",
            "conversationId": "conv-1",
            "clientMessageId": "cm-1",
            "report": { "messageId": "msg-1" }
        }))
        .expect("parse message ref");
        assert_eq!(create_msg.validate(), Ok(()));

        let forged = json!({
            "botId": "bot-1",
            "conversationId": "conv-1",
            "clientMessageId": "cm-1",
            "report": { "messageId": "msg-1" },
            "verdict": "proceed"
        });
        assert!(serde_json::from_value::<CreateImprovementReportRequest>(forged).is_err());

        let forged_in_ref = json!({
            "botId": "bot-1",
            "conversationId": "conv-1",
            "clientMessageId": "cm-1",
            "report": { "messageId": "msg-1", "verdict": "proceed" }
        });
        assert!(serde_json::from_value::<CreateImprovementReportRequest>(forged_in_ref).is_err());

        let refute: RefuteImprovementCandidateRequest = serde_json::from_value(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-2"
        }))
        .expect("parse refute");
        assert_eq!(refute.validate(), Ok(()));

        let mut bad_rev = refute.clone();
        bad_rev.expected_revision = 0;
        assert_eq!(
            bad_rev.validate().unwrap_err().reason_code,
            "invalid_revision"
        );

        let sel: SelectImprovementCandidateRequest = serde_json::from_value(json!({
            "candidateId": "cand-1",
            "expectedRevision": 2,
            "clientMessageId": "cm-sel-1"
        }))
        .expect("parse select");
        assert_eq!(sel.validate(), Ok(()));
        let mut sel_bad_rev = sel.clone();
        sel_bad_rev.expected_revision = 0;
        assert_eq!(
            sel_bad_rev.validate().unwrap_err().reason_code,
            "invalid_revision"
        );
        assert!(
            serde_json::from_value::<SelectImprovementCandidateRequest>(json!({
                "candidateId": "cand-1",
                "expectedRevision": 1,
                "clientMessageId": "cm-sel-1",
                "verdict": "proceed"
            }))
            .is_err()
        );

        assert!(is_report_only_candidate(
            "backlog",
            "code_delegation",
            "old-pr",
            "clean backlog"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "general_proposal",
            "billing-job",
            "optimize"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "general_proposal",
            "auth-flow",
            "speed up"
        ));
        assert!(is_report_only_candidate(
            "tests",
            "code_delegation",
            "db",
            "run migration script"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "general_proposal",
            "cache",
            "delete stale rows"
        ));
        assert!(is_report_only_candidate(
            "unknown_check",
            "general_proposal",
            "x",
            "y"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "mystery_action",
            "x",
            "y"
        ));
        assert!(!is_report_only_candidate(
            "tools",
            "general_proposal",
            "read_file",
            "cache reads"
        ));
        assert!(!is_report_only_candidate(
            "tests",
            "code_delegation",
            "suite-fast",
            "trim waits"
        ));
        assert!(!is_report_only_candidate(
            "recurrence",
            "general_proposal",
            "author-notes",
            "dedup"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "oauth-handler",
            "tune retry"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "api",
            "bulk-close stale items"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "repo",
            "close_all_prs"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "billing",
            "refund_invoices"
        ));
        assert!(is_report_only_candidate(
            "tests",
            "code_delegation",
            "db",
            "deleting migrations"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "작업",
            "결제 흐름 정리"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "인증",
            "토큰 캐시 조정"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "문서",
            "데이터 이전 절차"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "이슈",
            "PR 일괄 닫기"
        ));
        assert!(is_report_only_candidate(
            "tools",
            "doc_draft",
            "저장소",
            "오래된 항목 삭제"
        ));
        assert!(is_report_only_candidate_with_risk(
            "tools",
            "doc_draft",
            "read_file",
            "cache reads",
            None
        ));
        assert!(is_report_only_candidate_with_risk(
            "tools",
            "doc_draft",
            "read_file",
            "cache reads",
            Some("unknown")
        ));
        assert!(!is_report_only_candidate_with_risk(
            "tools",
            "doc_draft",
            "read_file",
            "cache reads",
            Some("low")
        ));

        let unknown_verdict = json!({
            "reportId": "rep-1",
            "revision": 1,
            "projectId": "proj-1",
            "conversationId": "conv-1",
            "statusCode": "ready",
            "candidates": [{
                "id": "cand-1",
                "target": "tool-a",
                "task": "trim reads",
                "risk": "low",
                "measurementIds": ["m1"],
                "verdict": "auto_approve",
                "reasonCode": null
            }]
        });
        assert!(serde_json::from_value::<GetImprovementReportResponse>(unknown_verdict).is_err());

        let valid_get = GetImprovementReportResponse {
            report_id: "rep-1".to_string(),
            revision: 1,
            project_id: "proj-1".to_string(),
            conversation_id: "conv-1".to_string(),
            status_code: ImprovementReportStatus::Ready,
            candidates: vec![ImprovementCandidateSummary {
                id: "cand-1".to_string(),
                target: "tool-a".to_string(),
                task: "trim reads".to_string(),
                risk: ImprovementCandidateRisk::Low,
                measurement_ids: vec!["m1".to_string()],
                verdict: RefutationVerdict::NeedsCheck,
                reason_code: Some("refutation_required".to_string()),
                approval_id: None,
                handoff_status: None,
                handoff_ref: None,
            }],
            selected_candidate_id: None,
        };
        let wire = serde_json::to_value(&valid_get).expect("serialize get");
        assert_eq!(wire["statusCode"], "ready");
        assert_eq!(wire["candidates"][0]["verdict"], "needs_check");
        assert_eq!(
            serde_json::from_value::<GetImprovementReportResponse>(wire).expect("roundtrip"),
            valid_get
        );

        let bad_measurement_report = json!({
            "botId": "bot-1",
            "conversationId": "conv-1",
            "clientMessageId": "cm-bad-m",
            "report": {
                "schema": IMPROVEMENT_REPORT_SCHEMA,
                "projectId": "proj-1",
                "commit": null,
                "asOfMs": 1_798_416_000_000i64,
                "coverage": [],
                "measurements": [{
                    "id": "m1",
                    "projectId": "proj-1",
                    "check": "tools",
                    "target": "read_file",
                    "metric": "ms",
                    "unit": "ms",
                    "lowerIsBetter": true,
                    "before": {
                        "commit": null,
                        "environment": "lab",
                        "inputDigest": DIGEST,
                        "value": -5.0,
                        "samples": 1,
                        "evidenceRefs": ["call-1"]
                    },
                    "after": null,
                    "improvement": null,
                    "improvementPct": null,
                    "reproduce": ["replay"],
                    "rollback": "none",
                    "verifiedScope": [],
                    "unverifiedScope": []
                }],
                "findings": [],
                "gaps": []
            }
        });
        let parsed_bad_m: CreateImprovementReportRequest =
            serde_json::from_value(bad_measurement_report).expect("parse bad m");
        assert_eq!(
            parsed_bad_m.validate().unwrap_err().reason_code,
            "invalid_value"
        );

        let empty_finding_report = json!({
            "botId": "bot-1",
            "conversationId": "conv-1",
            "clientMessageId": "cm-bad-f",
            "report": {
                "schema": IMPROVEMENT_REPORT_SCHEMA,
                "projectId": "proj-1",
                "commit": null,
                "asOfMs": 1_798_416_000_000i64,
                "coverage": [],
                "measurements": [],
                "findings": [{
                    "check": " ",
                    "target": "read_file",
                    "measurementIds": [],
                    "reasonCode": "slow_tool"
                }],
                "gaps": []
            }
        });
        let parsed_bad_f: CreateImprovementReportRequest =
            serde_json::from_value(empty_finding_report).expect("parse bad f");
        assert_eq!(
            parsed_bad_f.validate().unwrap_err().reason_code,
            "empty_field"
        );
    }

    #[test]
    fn canonical_candidate_evidence_payload_changes_on_metric_target_check_or_input_digest() {
        let base_obs = Observation {
            commit: None,
            environment: "lab-a".to_string(),
            input_digest: DIGEST.to_string(),
            value: 42.0,
            samples: 1,
            evidence_refs: vec!["call-1".to_string()],
        };
        let base_m = ImprovementMeasurementRecord {
            id: "m1".to_string(),
            project_id: "proj-1".to_string(),
            check: "tools".to_string(),
            target: "read_file".to_string(),
            metric: "duration_ms".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            before: base_obs.clone(),
            after: None,
            improvement: None,
            improvement_pct: None,
            reproduce: vec!["replay".to_string()],
            rollback: "none".to_string(),
            verified_scope: vec!["conv-1".to_string()],
            unverified_scope: Vec::new(),
        };
        let base_f = ImprovementFinding {
            check: "tools".to_string(),
            target: "read_file".to_string(),
            measurement_ids: vec!["m1".to_string()],
            reason_code: "slow_tool".to_string(),
        };
        let base_payload = canonical_candidate_evidence_payload(
            "proj-1",
            &base_f,
            None,
            &["m1".to_string()],
            &["call-1".to_string()],
            &["call-1".to_string()],
            &[&base_m],
        );

        let mut changed_val = base_m.clone();
        changed_val.before.value = 999.0;
        let val_payload = canonical_candidate_evidence_payload(
            "proj-1",
            &base_f,
            None,
            &["m1".to_string()],
            &["call-1".to_string()],
            &["call-1".to_string()],
            &[&changed_val],
        );
        assert_ne!(base_payload, val_payload);

        let mut changed_digest = base_m.clone();
        changed_digest.before.input_digest = "b".repeat(64);
        let digest_payload = canonical_candidate_evidence_payload(
            "proj-1",
            &base_f,
            None,
            &["m1".to_string()],
            &["call-1".to_string()],
            &["call-1".to_string()],
            &[&changed_digest],
        );
        assert_ne!(base_payload, digest_payload);

        let mut changed_target = base_f.clone();
        changed_target.target = "write_file".to_string();
        let target_payload = canonical_candidate_evidence_payload(
            "proj-1",
            &changed_target,
            None,
            &["m1".to_string()],
            &["call-1".to_string()],
            &["call-1".to_string()],
            &[&base_m],
        );
        assert_ne!(base_payload, target_payload);

        let mut changed_check = base_f.clone();
        changed_check.check = "compute".to_string();
        let check_payload = canonical_candidate_evidence_payload(
            "proj-1",
            &changed_check,
            None,
            &["m1".to_string()],
            &["call-1".to_string()],
            &["call-1".to_string()],
            &[&base_m],
        );
        assert_ne!(base_payload, check_payload);

        let mut neg_zero = base_m.clone();
        neg_zero.before.value = -0.0;
        let mut pos_zero = base_m;
        pos_zero.before.value = 0.0;
        assert_eq!(
            canonical_candidate_evidence_payload(
                "proj-1",
                &base_f,
                None,
                &["m1".to_string()],
                &["call-1".to_string()],
                &["call-1".to_string()],
                &[&neg_zero],
            ),
            canonical_candidate_evidence_payload(
                "proj-1",
                &base_f,
                None,
                &["m1".to_string()],
                &["call-1".to_string()],
                &["call-1".to_string()],
                &[&pos_zero],
            )
        );
    }

    #[test]
    fn contains_report_only_term_matches_stems_and_compact_korean() {
        for blocked in [
            "authenticate user session",
            "authorization header check",
            "authorized role update",
            "rotate credentials",
            "expose secrets",
            "refresh tokens",
            "file deletions",
            "removing old helper",
            "purge cache entries",
            "truncate logs table",
            "destroy worker",
            "dropping unused index",
            "migrated fixture",
            "schema drift",
            "billing cycle",
            "invoices export",
            "refunded order",
            "charged twice",
            "close all issues",
            "closing all issues",
            "closing all prs",
            "bulk close backlog",
            "일괄닫기",
            "일괄 닫기",
            "데이터이전",
            "데이터 이전",
            "이슈일괄",
            "PR일괄",
            "결제",
            "청구",
            "환불",
            "인증",
            "권한",
            "비밀",
            "마이그레이션",
            "삭제",
            "폐기",
            "초기화",
        ] {
            assert!(
                contains_report_only_term(blocked),
                "expected blocked: {blocked}"
            );
        }
        for allowed in [
            "refactor button layout",
            "update author display name",
            "list authors in footer",
            "authored by maintainer",
            "speed up test suite runner",
        ] {
            assert!(
                !contains_report_only_term(allowed),
                "expected allowed: {allowed}"
            );
        }
    }
}
