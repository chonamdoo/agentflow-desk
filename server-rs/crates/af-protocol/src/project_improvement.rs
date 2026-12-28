use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const IMPROVEMENT_INPUT_SCHEMA: &str = "improvement-input/1";
pub const IMPROVEMENT_REPORT_SCHEMA: &str = "improvement-report/1";

pub const IMPROVEMENT_CHECK_HISTORY: &str = "history";
pub const IMPROVEMENT_LOCAL_CHECKS: [&str; 5] = ["history", "compute", "tools", "tests", "ci"];
pub const IMPROVEMENT_COMMIT_REQUIRED_CHECKS: [&str; 2] = ["tests", "ci"];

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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Span {
    pub from_ms: i64,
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
pub struct ImprovementInput {
    pub schema: String,
    pub project_id: String,
    pub commit: Option<String>,
    pub as_of_ms: i64,
    pub environment: String,
    pub input_digest: String,
    pub checks: Vec<String>,
    pub sources: Vec<HistorySource>,
    pub samples: Vec<Value>,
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
            if check != IMPROVEMENT_CHECK_HISTORY {
                return Err(ImprovementValidationError::new(
                    format!("checks[{idx}]"),
                    "unimplemented_check",
                ));
            }
        }
        if !self.samples.is_empty() {
            return Err(ImprovementValidationError::new(
                "samples",
                "unsupported_samples",
            ));
        }
        let mut seen_sources = BTreeSet::new();
        for (idx, source) in self.sources.iter().enumerate() {
            let field = format!("sources[{idx}]");
            source.validate(&field)?;
            if !seen_sources.insert((source.device_id.as_str(), source.source_id.as_str())) {
                return Err(ImprovementValidationError::new(field, "duplicate_source"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[serde(rename_all = "snake_case")]
pub enum CoverageRetention {
    Sufficient,
    Short,
    Unknown,
    NotInstalled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceCoverage {
    pub device_id: String,
    pub source_id: String,
    pub retention: CoverageRetention,
    pub missing: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementFinding {
    pub check: String,
    pub target: String,
    pub measurement_ids: Vec<String>,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementGap {
    pub check: String,
    pub target: String,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImprovementReport {
    pub schema: String,
    pub project_id: String,
    pub commit: Option<String>,
    pub as_of_ms: i64,
    pub coverage: Vec<SourceCoverage>,
    pub measurements: Vec<ImprovementMeasurementRecord>,
    pub findings: Vec<ImprovementFinding>,
    pub gaps: Vec<ImprovementGap>,
}

pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_full_commit_hex(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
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

        let mut unimpl = valid_input();
        unimpl.checks = vec!["compute".to_string()];
        assert_eq!(
            unimpl.validate().unwrap_err().reason_code,
            "unimplemented_check"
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

        let mut with_samples = valid_input();
        with_samples.samples = vec![json!({"kind": "compute"})];
        assert_eq!(
            with_samples.validate().unwrap_err().reason_code,
            "unsupported_samples"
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
}
