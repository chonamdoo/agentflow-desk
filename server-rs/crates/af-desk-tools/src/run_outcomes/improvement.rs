use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;

use af_protocol::{
    CiSample, ComputeSample, CoverageRetention, HistorySource, IMPROVEMENT_CHECK_CI,
    IMPROVEMENT_CHECK_COMPUTE, IMPROVEMENT_CHECK_HISTORY, IMPROVEMENT_CHECK_TESTS,
    IMPROVEMENT_CHECK_TOOLS, IMPROVEMENT_REPORT_SCHEMA, ImprovementFinding, ImprovementGap,
    ImprovementInput, ImprovementMeasurementRecord, ImprovementReport, ImprovementSample,
    ImprovementValidationError, Observation, SourceCoverage, Span, TestsSample, ToolsSample,
};
use chrono::{DateTime, Months};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

const MAX_JSON_DEPTH: usize = 64;
const MAX_FINDINGS: usize = 3;
const ROOT_KEYS: [&str; 9] = [
    "schema",
    "projectId",
    "commit",
    "asOfMs",
    "environment",
    "inputDigest",
    "checks",
    "sources",
    "samples",
];
const SOURCE_KEYS: [&str; 7] = [
    "deviceId",
    "sourceId",
    "installed",
    "retentionFromMs",
    "lastSyncMs",
    "covered",
    "cursor",
];
const SPAN_KEYS: [&str; 2] = ["fromMs", "untilMs"];
const COMPUTE_SAMPLE_KEYS: [&str; 10] = [
    "kind",
    "id",
    "atMs",
    "target",
    "evidenceRef",
    "deviceId",
    "cpuBusyRatio",
    "memoryUsedBytes",
    "memoryTotalBytes",
    "waitingTasksCount",
];
const TOOLS_SAMPLE_KEYS: [&str; 10] = [
    "kind",
    "id",
    "atMs",
    "target",
    "evidenceRef",
    "turnId",
    "callId",
    "tool",
    "durationMs",
    "retryOf",
];
const TESTS_SAMPLE_KEYS: [&str; 11] = [
    "kind",
    "id",
    "atMs",
    "target",
    "evidenceRef",
    "runId",
    "seconds",
    "passed",
    "failed",
    "ignored",
    "exitCode",
];
const CI_SAMPLE_KEYS: [&str; 10] = [
    "kind",
    "id",
    "atMs",
    "target",
    "evidenceRef",
    "runId",
    "jobId",
    "needs",
    "durationMs",
    "success",
];

pub struct ImprovementRun {
    pub json_line: String,
    pub exit_code: i32,
}

fn finalize_report(
    report: ImprovementReport,
) -> Result<ImprovementRun, ImprovementValidationError> {
    let mut json_line = serde_json::to_string(&report)
        .map_err(|_| ImprovementValidationError::new("report", "serialize_error"))?;
    json_line.push('\n');
    let exit_code = if report.gaps.is_empty() { 0 } else { 1 };
    Ok(ImprovementRun {
        json_line,
        exit_code,
    })
}

pub fn run_file(path: &str) -> Result<ImprovementRun, ImprovementValidationError> {
    let raw = fs::read_to_string(path)
        .map_err(|_| ImprovementValidationError::new("improvement", "file_read_error"))?;
    let report = build_report_from_json(&raw)?;
    finalize_report(report)
}

pub fn run_compare_files(
    before_path: &str,
    after_path: &str,
) -> Result<ImprovementRun, ImprovementValidationError> {
    let before_raw = fs::read_to_string(before_path)
        .map_err(|_| ImprovementValidationError::new("improvement", "file_read_error"))?;
    let after_raw = fs::read_to_string(after_path)
        .map_err(|_| ImprovementValidationError::new("compare", "file_read_error"))?;
    let report = build_compare_report_from_json(&before_raw, &after_raw)?;
    finalize_report(report)
}

fn parse_input_from_json(raw: &str) -> Result<ImprovementInput, ImprovementValidationError> {
    let value = parse_json_no_duplicate_keys(raw)?;
    validate_input_shape(&value)?;
    serde_json::from_value(value).map_err(map_serde_error)
}

pub fn build_report_from_json(raw: &str) -> Result<ImprovementReport, ImprovementValidationError> {
    let input = parse_input_from_json(raw)?;
    build_report(&input)
}

pub fn build_compare_report_from_json(
    before_raw: &str,
    after_raw: &str,
) -> Result<ImprovementReport, ImprovementValidationError> {
    let before = parse_input_from_json(before_raw)?;
    let after = parse_input_from_json(after_raw)?;
    build_compare_report(&before, &after)
}

#[derive(Default)]
struct TestTargetMeta {
    passed_set: BTreeSet<u32>,
    ignored_set: BTreeSet<u32>,
}

struct ReportBuildResult {
    report: ImprovementReport,
    candidates_by_check: BTreeMap<&'static str, Vec<RankedFinding>>,
    test_meta: BTreeMap<String, TestTargetMeta>,
    exact_values: BTreeMap<String, (u128, bool)>,
}

pub fn build_report(
    input: &ImprovementInput,
) -> Result<ImprovementReport, ImprovementValidationError> {
    Ok(build_report_with_meta(input)?.report)
}

fn build_report_with_meta(
    input: &ImprovementInput,
) -> Result<ReportBuildResult, ImprovementValidationError> {
    input.validate()?;
    let target_from_ms = subtract_six_utc_months(input.as_of_ms)?;
    let target = Span {
        from_ms: target_from_ms,
        until_ms: input.as_of_ms,
    };

    let mut coverage = Vec::with_capacity(input.sources.len());
    let mut gaps = Vec::new();
    let has_history = input.checks.iter().any(|c| c == IMPROVEMENT_CHECK_HISTORY);
    let has_compute = input.checks.iter().any(|c| c == IMPROVEMENT_CHECK_COMPUTE);
    let has_tools = input.checks.iter().any(|c| c == IMPROVEMENT_CHECK_TOOLS);
    let has_tests = input.checks.iter().any(|c| c == IMPROVEMENT_CHECK_TESTS);
    let has_ci = input.checks.iter().any(|c| c == IMPROVEMENT_CHECK_CI);

    for (idx, source) in input.sources.iter().enumerate() {
        if let Some(retention_from_ms) = source.retention_from_ms {
            if DateTime::from_timestamp_millis(retention_from_ms).is_none() {
                return Err(ImprovementValidationError::new(
                    format!("sources[{idx}].retentionFromMs"),
                    "invalid_timestamp",
                ));
            }
            if retention_from_ms > input.as_of_ms {
                return Err(ImprovementValidationError::new(
                    format!("sources[{idx}].retentionFromMs"),
                    "invalid_range",
                ));
            }
        }
        if let Some(last_sync_ms) = source.last_sync_ms
            && DateTime::from_timestamp_millis(last_sync_ms).is_none()
        {
            return Err(ImprovementValidationError::new(
                format!("sources[{idx}].lastSyncMs"),
                "invalid_timestamp",
            ));
        }
        for (span_idx, span) in source.covered.iter().enumerate() {
            if DateTime::from_timestamp_millis(span.from_ms).is_none() {
                return Err(ImprovementValidationError::new(
                    format!("sources[{idx}].covered[{span_idx}].fromMs"),
                    "invalid_timestamp",
                ));
            }
            if DateTime::from_timestamp_millis(span.until_ms).is_none() {
                return Err(ImprovementValidationError::new(
                    format!("sources[{idx}].covered[{span_idx}].untilMs"),
                    "invalid_timestamp",
                ));
            }
        }
        if has_history {
            let (source_coverage, source_gaps) = evaluate_source(source, target);
            coverage.push(source_coverage);
            gaps.extend(source_gaps);
        }
    }
    if has_history && input.sources.is_empty() {
        gaps.push(ImprovementGap {
            check: IMPROVEMENT_CHECK_HISTORY.to_string(),
            target: "*".to_string(),
            reason_code: "no_sources".to_string(),
        });
    }

    let (compute_samples, tools_samples, tests_samples, ci_samples) =
        deduplicate_samples(&input.samples)?;
    let mut measurements: Vec<ImprovementMeasurementRecord> = Vec::new();
    let mut candidates_by_check: BTreeMap<&'static str, Vec<RankedFinding>> = BTreeMap::new();
    let mut test_meta: BTreeMap<String, TestTargetMeta> = BTreeMap::new();
    let mut exact_values: BTreeMap<String, (u128, bool)> = BTreeMap::new();

    if has_compute {
        let agg = aggregate_compute(input, &compute_samples)?;
        measurements.extend(agg.measurements);
        gaps.extend(agg.gaps);
        candidates_by_check.insert(IMPROVEMENT_CHECK_COMPUTE, agg.candidates);
        exact_values.extend(agg.exact_values);
    }
    if has_tools {
        let agg = aggregate_tools(input, &tools_samples)?;
        measurements.extend(agg.measurements);
        gaps.extend(agg.gaps);
        candidates_by_check.insert(IMPROVEMENT_CHECK_TOOLS, agg.candidates);
        exact_values.extend(agg.exact_values);
    }
    if has_tests {
        let (agg, meta) = aggregate_tests(input, &tests_samples)?;
        measurements.extend(agg.measurements);
        gaps.extend(agg.gaps);
        candidates_by_check.insert(IMPROVEMENT_CHECK_TESTS, agg.candidates);
        exact_values.extend(agg.exact_values);
        test_meta = meta;
    }
    if has_ci {
        let agg = aggregate_ci(input, &ci_samples)?;
        measurements.extend(agg.measurements);
        gaps.extend(agg.gaps);
        candidates_by_check.insert(IMPROVEMENT_CHECK_CI, agg.candidates);
        exact_values.extend(agg.exact_values);
    }

    let findings = rank_findings(&input.checks, &candidates_by_check);

    coverage.sort_by(|a, b| (&a.device_id, &a.source_id).cmp(&(&b.device_id, &b.source_id)));
    measurements
        .sort_by(|a, b| (&a.check, &a.target, &a.metric).cmp(&(&b.check, &b.target, &b.metric)));
    gaps.sort_by(|a, b| {
        (&a.check, &a.target, &a.reason_code).cmp(&(&b.check, &b.target, &b.reason_code))
    });
    gaps.dedup();

    Ok(ReportBuildResult {
        report: ImprovementReport {
            schema: IMPROVEMENT_REPORT_SCHEMA.to_string(),
            project_id: input.project_id.clone(),
            commit: input.commit.clone(),
            as_of_ms: input.as_of_ms,
            coverage,
            measurements,
            findings,
            gaps,
        },
        candidates_by_check,
        test_meta,
        exact_values,
    })
}

pub fn build_compare_report(
    before: &ImprovementInput,
    after: &ImprovementInput,
) -> Result<ImprovementReport, ImprovementValidationError> {
    let before_built = build_report_with_meta(before)?;
    let after_built = build_report_with_meta(after)?;

    if before.project_id != after.project_id {
        return Err(ImprovementValidationError::new(
            "compare.projectId",
            "project_mismatch",
        ));
    }
    let before_checks: BTreeSet<&str> = before.checks.iter().map(String::as_str).collect();
    let after_checks: BTreeSet<&str> = after.checks.iter().map(String::as_str).collect();
    if before_checks != after_checks {
        return Err(ImprovementValidationError::new(
            "compare.checks",
            "checks_mismatch",
        ));
    }

    let reproduce_cmd =
        vec!["run-outcomes --improvement before.json --compare after.json".to_string()];
    let rollback = if after.commit.is_some() {
        "revert_to_before_commit"
    } else {
        "read_only_no_change"
    };

    let mut gaps = after_built.report.gaps;
    for gap in before_built.report.gaps {
        if gap.check != IMPROVEMENT_CHECK_HISTORY {
            gaps.push(gap);
        }
    }

    let before_map: BTreeMap<(&str, &str, &str), &ImprovementMeasurementRecord> = before_built
        .report
        .measurements
        .iter()
        .map(|m| ((m.check.as_str(), m.target.as_str(), m.metric.as_str()), m))
        .collect();
    let after_map: BTreeMap<(&str, &str, &str), &ImprovementMeasurementRecord> = after_built
        .report
        .measurements
        .iter()
        .map(|m| ((m.check.as_str(), m.target.as_str(), m.metric.as_str()), m))
        .collect();

    let mut all_keys: BTreeSet<(&str, &str, &str)> = BTreeSet::new();
    all_keys.extend(before_map.keys().copied());
    all_keys.extend(after_map.keys().copied());

    let mut measurements = Vec::new();
    for key in all_keys {
        match (before_map.get(&key).copied(), after_map.get(&key).copied()) {
            (Some(b), Some(a)) => {
                let mut unverified: BTreeSet<String> = BTreeSet::new();
                if b.unit != a.unit {
                    unverified.insert("unit_mismatch".to_string());
                }
                if b.lower_is_better != a.lower_is_better {
                    unverified.insert("direction_mismatch".to_string());
                }
                if b.before.environment != a.before.environment {
                    unverified.insert("environment_mismatch".to_string());
                }
                if b.before.input_digest != a.before.input_digest {
                    unverified.insert("input_digest_mismatch".to_string());
                }
                if b.before.samples != a.before.samples {
                    unverified.insert("sample_count_mismatch".to_string());
                }
                unverified.extend(b.unverified_scope.iter().cloned());
                unverified.extend(a.unverified_scope.iter().cloned());
                if b.check == IMPROVEMENT_CHECK_TESTS {
                    let b_meta = before_built.test_meta.get(&b.target);
                    let a_meta = after_built.test_meta.get(&a.target);
                    match (b_meta, a_meta) {
                        (Some(bm), Some(am)) => {
                            if bm.passed_set.len() != 1
                                || am.passed_set.len() != 1
                                || bm.passed_set != am.passed_set
                            {
                                unverified.insert("passed_count_mismatch".to_string());
                            }
                            if bm.ignored_set.len() != 1
                                || am.ignored_set.len() != 1
                                || bm.ignored_set != am.ignored_set
                            {
                                unverified.insert("ignored_count_mismatch".to_string());
                            }
                        }
                        _ => {
                            unverified.insert("test_counts_unavailable".to_string());
                        }
                    }
                }

                let (improvement, improvement_pct) = if unverified.is_empty() {
                    let raw_delta = match (
                        before_built.exact_values.get(&b.id),
                        after_built.exact_values.get(&a.id),
                    ) {
                        (Some(&bv), Some(&av)) => exact_half_diff_f64(bv, av, b.lower_is_better),
                        _ => {
                            if b.lower_is_better {
                                b.before.value - a.before.value
                            } else {
                                a.before.value - b.before.value
                            }
                        }
                    };
                    let delta = canonical_f64(raw_delta);
                    let pct = if b.before.value > 0.0 {
                        let raw_pct = canonical_f64((delta / b.before.value) * 100.0);
                        raw_pct.is_finite().then_some(raw_pct)
                    } else {
                        None
                    };
                    (Some(delta), pct)
                } else {
                    for reason in &unverified {
                        gaps.push(ImprovementGap {
                            check: b.check.clone(),
                            target: b.target.clone(),
                            reason_code: reason.clone(),
                        });
                    }
                    (None, None)
                };

                let record = ImprovementMeasurementRecord {
                    id: a.id.clone(),
                    project_id: a.project_id.clone(),
                    check: a.check.clone(),
                    target: a.target.clone(),
                    metric: a.metric.clone(),
                    unit: a.unit.clone(),
                    lower_is_better: a.lower_is_better,
                    before: b.before.clone(),
                    after: Some(a.before.clone()),
                    improvement,
                    improvement_pct,
                    reproduce: reproduce_cmd.clone(),
                    rollback: rollback.to_string(),
                    verified_scope: a.verified_scope.clone(),
                    unverified_scope: unverified.into_iter().collect(),
                };
                record.validate(&format!("measurements[{}]", record.id))?;
                measurements.push(record);
            }
            (Some(b), None) => {
                let mut unverified: BTreeSet<String> = b.unverified_scope.iter().cloned().collect();
                unverified.insert("after_missing".to_string());
                gaps.push(ImprovementGap {
                    check: b.check.clone(),
                    target: b.target.clone(),
                    reason_code: "after_missing".to_string(),
                });
                let record = ImprovementMeasurementRecord {
                    id: b.id.clone(),
                    project_id: b.project_id.clone(),
                    check: b.check.clone(),
                    target: b.target.clone(),
                    metric: b.metric.clone(),
                    unit: b.unit.clone(),
                    lower_is_better: b.lower_is_better,
                    before: b.before.clone(),
                    after: None,
                    improvement: None,
                    improvement_pct: None,
                    reproduce: reproduce_cmd.clone(),
                    rollback: rollback.to_string(),
                    verified_scope: b.verified_scope.clone(),
                    unverified_scope: unverified.into_iter().collect(),
                };
                record.validate(&format!("measurements[{}]", record.id))?;
                measurements.push(record);
            }
            (None, Some(a)) => {
                gaps.push(ImprovementGap {
                    check: a.check.clone(),
                    target: a.target.clone(),
                    reason_code: "before_missing".to_string(),
                });
            }
            (None, None) => {}
        }
    }

    let emitted_ids: BTreeSet<&str> = measurements.iter().map(|m| m.id.as_str()).collect();
    let filtered_candidates: BTreeMap<&'static str, Vec<RankedFinding>> = after_built
        .candidates_by_check
        .into_iter()
        .map(|(check, list)| {
            let kept = list
                .into_iter()
                .filter_map(|mut item| {
                    let rep_id = format!(
                        "{}:{}:{}",
                        item.finding.check, item.finding.target, item.finding.reason_code
                    );
                    item.finding
                        .measurement_ids
                        .retain(|id| emitted_ids.contains(id.as_str()));
                    if item.finding.measurement_ids.is_empty()
                        || !emitted_ids.contains(rep_id.as_str())
                    {
                        None
                    } else {
                        Some(item)
                    }
                })
                .collect();
            (check, kept)
        })
        .collect();

    let findings = rank_findings(&after.checks, &filtered_candidates);

    measurements
        .sort_by(|a, b| (&a.check, &a.target, &a.metric).cmp(&(&b.check, &b.target, &b.metric)));
    gaps.sort_by(|a, b| {
        (&a.check, &a.target, &a.reason_code).cmp(&(&b.check, &b.target, &b.reason_code))
    });
    gaps.dedup();

    Ok(ImprovementReport {
        schema: IMPROVEMENT_REPORT_SCHEMA.to_string(),
        project_id: after.project_id.clone(),
        commit: after.commit.clone(),
        as_of_ms: after.as_of_ms,
        coverage: after_built.report.coverage,
        measurements,
        findings,
        gaps,
    })
}

struct DeduplicatedCompute<'a> {
    sample: &'a ComputeSample,
    evidence_refs: BTreeSet<&'a str>,
}

struct DeduplicatedTools<'a> {
    sample: &'a ToolsSample,
    evidence_refs: BTreeSet<&'a str>,
}

struct DeduplicatedTests<'a> {
    sample: &'a TestsSample,
    evidence_refs: BTreeSet<&'a str>,
}

struct DeduplicatedCi<'a> {
    sample: &'a CiSample,
    evidence_refs: BTreeSet<&'a str>,
}

#[derive(Clone, Copy)]
enum FindingRank {
    Integer(u128),
    HalfInteger(u128, bool),
    Float(f64),
}

impl FindingRank {
    fn cmp_desc(&self, other: &Self) -> std::cmp::Ordering {
        match (*self, *other) {
            (Self::Integer(a), Self::Integer(b)) => b.cmp(&a),
            (Self::HalfInteger(aw, ah), Self::HalfInteger(bw, bh)) => (bw, bh).cmp(&(aw, ah)),
            (Self::Float(a), Self::Float(b)) => b.total_cmp(&a),
            _ => std::cmp::Ordering::Equal,
        }
    }
}

struct RankedFinding {
    representative: FindingRank,
    target: String,
    finding: ImprovementFinding,
}

struct CheckAggregation {
    measurements: Vec<ImprovementMeasurementRecord>,
    gaps: Vec<ImprovementGap>,
    candidates: Vec<RankedFinding>,
    exact_values: BTreeMap<String, (u128, bool)>,
}

struct MeasurementSpec<'a> {
    check: &'a str,
    target: &'a str,
    metric: &'a str,
    unit: &'a str,
    value: f64,
    samples: usize,
    evidence_refs: BTreeSet<&'a str>,
    unverified_scope: Vec<String>,
}

fn canonical_f64(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn canonical_opt_f64_bits(value: Option<f64>) -> Option<u64> {
    value.map(|v| canonical_f64(v).to_bits())
}

fn same_sample_content(a: &ImprovementSample, b: &ImprovementSample) -> bool {
    match (a, b) {
        (ImprovementSample::Compute(x), ImprovementSample::Compute(y)) => {
            x.id == y.id
                && x.at_ms == y.at_ms
                && x.target == y.target
                && x.evidence_ref == y.evidence_ref
                && x.device_id == y.device_id
                && canonical_opt_f64_bits(x.cpu_busy_ratio)
                    == canonical_opt_f64_bits(y.cpu_busy_ratio)
                && x.memory_used_bytes == y.memory_used_bytes
                && x.memory_total_bytes == y.memory_total_bytes
                && x.waiting_tasks_count == y.waiting_tasks_count
        }
        (ImprovementSample::Tools(x), ImprovementSample::Tools(y)) => x == y,
        (ImprovementSample::Tests(x), ImprovementSample::Tests(y)) => {
            x.id == y.id
                && x.at_ms == y.at_ms
                && x.target == y.target
                && x.evidence_ref == y.evidence_ref
                && x.run_id == y.run_id
                && canonical_f64(x.seconds).to_bits() == canonical_f64(y.seconds).to_bits()
                && x.passed == y.passed
                && x.failed == y.failed
                && x.ignored == y.ignored
                && x.exit_code == y.exit_code
        }
        (ImprovementSample::Ci(x), ImprovementSample::Ci(y)) => x == y,
        _ => false,
    }
}

fn same_compute_measurement(a: &ComputeSample, b: &ComputeSample) -> bool {
    a.target == b.target
        && canonical_opt_f64_bits(a.cpu_busy_ratio) == canonical_opt_f64_bits(b.cpu_busy_ratio)
        && a.memory_used_bytes == b.memory_used_bytes
        && a.memory_total_bytes == b.memory_total_bytes
        && a.waiting_tasks_count == b.waiting_tasks_count
}

fn same_tools_measurement(a: &ToolsSample, b: &ToolsSample) -> bool {
    a.target == b.target
        && a.at_ms == b.at_ms
        && a.tool == b.tool
        && a.duration_ms == b.duration_ms
        && a.retry_of == b.retry_of
}

fn same_tests_measurement(a: &TestsSample, b: &TestsSample) -> bool {
    a.target == b.target
        && a.at_ms == b.at_ms
        && canonical_f64(a.seconds).to_bits() == canonical_f64(b.seconds).to_bits()
        && a.passed == b.passed
        && a.failed == b.failed
        && a.ignored == b.ignored
        && a.exit_code == b.exit_code
}

fn same_ci_measurement(a: &CiSample, b: &CiSample) -> bool {
    a.target == b.target
        && a.at_ms == b.at_ms
        && a.needs == b.needs
        && a.duration_ms == b.duration_ms
        && a.success == b.success
}

type DeduplicatedSamples<'a> = (
    Vec<DeduplicatedCompute<'a>>,
    Vec<DeduplicatedTools<'a>>,
    Vec<DeduplicatedTests<'a>>,
    Vec<DeduplicatedCi<'a>>,
);

fn deduplicate_samples<'a>(
    samples: &'a [ImprovementSample],
) -> Result<DeduplicatedSamples<'a>, ImprovementValidationError> {
    let mut by_id: BTreeMap<&'a str, &'a ImprovementSample> = BTreeMap::new();
    let mut compute_by_key: BTreeMap<(&'a str, i64), DeduplicatedCompute<'a>> = BTreeMap::new();
    let mut tools_by_key: BTreeMap<(&'a str, &'a str), DeduplicatedTools<'a>> = BTreeMap::new();
    let mut tests_by_key: BTreeMap<&'a str, DeduplicatedTests<'a>> = BTreeMap::new();
    let mut ci_by_key: BTreeMap<(&'a str, &'a str), DeduplicatedCi<'a>> = BTreeMap::new();

    for (idx, sample) in samples.iter().enumerate() {
        let sample_path = format!("samples[{idx}]");
        if DateTime::from_timestamp_millis(sample.at_ms()).is_none() {
            return Err(ImprovementValidationError::new(
                format!("{sample_path}.atMs"),
                "invalid_timestamp",
            ));
        }
        if let Some(existing) = by_id.get(sample.id()) {
            if same_sample_content(existing, sample) {
                continue;
            }
            return Err(ImprovementValidationError::new(
                format!("{sample_path}.id"),
                "duplicate_sample_conflict",
            ));
        }
        by_id.insert(sample.id(), sample);

        match sample {
            ImprovementSample::Compute(item) => {
                let key = (item.device_id.as_str(), item.at_ms);
                if let Some(existing) = compute_by_key.get_mut(&key) {
                    if !same_compute_measurement(existing.sample, item) {
                        return Err(ImprovementValidationError::new(
                            sample_path,
                            "duplicate_sample_conflict",
                        ));
                    }
                    existing.evidence_refs.insert(item.evidence_ref.as_str());
                } else {
                    let mut evidence_refs = BTreeSet::new();
                    evidence_refs.insert(item.evidence_ref.as_str());
                    compute_by_key.insert(
                        key,
                        DeduplicatedCompute {
                            sample: item,
                            evidence_refs,
                        },
                    );
                }
            }
            ImprovementSample::Tools(item) => {
                let key = (item.turn_id.as_str(), item.call_id.as_str());
                if let Some(existing) = tools_by_key.get_mut(&key) {
                    if !same_tools_measurement(existing.sample, item) {
                        return Err(ImprovementValidationError::new(
                            sample_path,
                            "duplicate_sample_conflict",
                        ));
                    }
                    existing.evidence_refs.insert(item.evidence_ref.as_str());
                } else {
                    let mut evidence_refs = BTreeSet::new();
                    evidence_refs.insert(item.evidence_ref.as_str());
                    tools_by_key.insert(
                        key,
                        DeduplicatedTools {
                            sample: item,
                            evidence_refs,
                        },
                    );
                }
            }
            ImprovementSample::Tests(item) => {
                let key = item.run_id.as_str();
                if let Some(existing) = tests_by_key.get_mut(&key) {
                    if !same_tests_measurement(existing.sample, item) {
                        return Err(ImprovementValidationError::new(
                            sample_path,
                            "duplicate_sample_conflict",
                        ));
                    }
                    existing.evidence_refs.insert(item.evidence_ref.as_str());
                } else {
                    let mut evidence_refs = BTreeSet::new();
                    evidence_refs.insert(item.evidence_ref.as_str());
                    tests_by_key.insert(
                        key,
                        DeduplicatedTests {
                            sample: item,
                            evidence_refs,
                        },
                    );
                }
            }
            ImprovementSample::Ci(item) => {
                let key = (item.run_id.as_str(), item.job_id.as_str());
                if let Some(existing) = ci_by_key.get_mut(&key) {
                    if !same_ci_measurement(existing.sample, item) {
                        return Err(ImprovementValidationError::new(
                            sample_path,
                            "duplicate_sample_conflict",
                        ));
                    }
                    existing.evidence_refs.insert(item.evidence_ref.as_str());
                } else {
                    let mut evidence_refs = BTreeSet::new();
                    evidence_refs.insert(item.evidence_ref.as_str());
                    ci_by_key.insert(
                        key,
                        DeduplicatedCi {
                            sample: item,
                            evidence_refs,
                        },
                    );
                }
            }
        }
    }

    Ok((
        compute_by_key.into_values().collect(),
        tools_by_key.into_values().collect(),
        tests_by_key.into_values().collect(),
        ci_by_key.into_values().collect(),
    ))
}

fn build_measurement(
    input: &ImprovementInput,
    spec: MeasurementSpec<'_>,
) -> Result<ImprovementMeasurementRecord, ImprovementValidationError> {
    let sample_count = u32::try_from(spec.samples)
        .map_err(|_| ImprovementValidationError::new("samples", "sample_count_overflow"))?;
    let record = ImprovementMeasurementRecord {
        id: format!("{}:{}:{}", spec.check, spec.target, spec.metric),
        project_id: input.project_id.clone(),
        check: spec.check.to_string(),
        target: spec.target.to_string(),
        metric: spec.metric.to_string(),
        unit: spec.unit.to_string(),
        lower_is_better: true,
        before: Observation {
            commit: input.commit.clone(),
            environment: input.environment.clone(),
            input_digest: input.input_digest.clone(),
            value: canonical_f64(spec.value),
            samples: sample_count,
            evidence_refs: spec.evidence_refs.into_iter().map(str::to_string).collect(),
        },
        after: None,
        improvement: None,
        improvement_pct: None,
        reproduce: vec![format!("run-outcomes --improvement {}", spec.check)],
        rollback: "read_only_no_change".to_string(),
        verified_scope: vec![format!("{}:{}", spec.check, spec.target)],
        unverified_scope: spec.unverified_scope,
    };
    record.validate(&format!("measurements[{}]", record.id))?;
    Ok(record)
}

#[derive(Default)]
struct ComputeAccumulator<'a> {
    all_count: usize,
    all_refs: BTreeSet<&'a str>,
    cpu_count: usize,
    cpu_refs: BTreeSet<&'a str>,
    cpu_peak: Option<f64>,
    missing_cpu: bool,
    ram_count: usize,
    ram_refs: BTreeSet<&'a str>,
    ram_peak: Option<f64>,
    missing_memory: bool,
    memory_total_zero: bool,
    waiting_peak: u32,
}

fn aggregate_compute(
    input: &ImprovementInput,
    samples: &[DeduplicatedCompute<'_>],
) -> Result<CheckAggregation, ImprovementValidationError> {
    let mut measurements = Vec::new();
    let mut gaps = Vec::new();
    let mut candidates = Vec::new();
    let mut exact_values = BTreeMap::new();

    if samples.is_empty() {
        gaps.push(ImprovementGap {
            check: IMPROVEMENT_CHECK_COMPUTE.to_string(),
            target: "*".to_string(),
            reason_code: "no_samples".to_string(),
        });
        return Ok(CheckAggregation {
            measurements,
            gaps,
            candidates,
            exact_values,
        });
    }

    let mut by_device: BTreeMap<&str, ComputeAccumulator<'_>> = BTreeMap::new();
    for entry in samples {
        let sample = entry.sample;
        let acc = by_device.entry(sample.device_id.as_str()).or_default();
        acc.all_count += 1;
        acc.all_refs.extend(entry.evidence_refs.iter().copied());
        acc.waiting_peak = acc.waiting_peak.max(sample.waiting_tasks_count);

        match sample.cpu_busy_ratio {
            Some(ratio) => {
                let normalized = canonical_f64(ratio);
                acc.cpu_count += 1;
                acc.cpu_refs.extend(entry.evidence_refs.iter().copied());
                acc.cpu_peak = Some(match acc.cpu_peak {
                    Some(prev) => prev.max(normalized),
                    None => normalized,
                });
            }
            None => acc.missing_cpu = true,
        }

        match (sample.memory_used_bytes, sample.memory_total_bytes) {
            (Some(used), Some(total)) if total > 0 => {
                let ratio = used as f64 / total as f64;
                acc.ram_count += 1;
                acc.ram_refs.extend(entry.evidence_refs.iter().copied());
                acc.ram_peak = Some(match acc.ram_peak {
                    Some(prev) => prev.max(ratio),
                    None => ratio,
                });
            }
            (_, Some(0)) => acc.memory_total_zero = true,
            _ => acc.missing_memory = true,
        }
    }

    for (device_id, acc) in by_device {
        let mut measurement_ids = Vec::new();

        if acc.missing_cpu {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_COMPUTE.to_string(),
                target: device_id.to_string(),
                reason_code: "missing_cpu".to_string(),
            });
        }
        if acc.missing_memory {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_COMPUTE.to_string(),
                target: device_id.to_string(),
                reason_code: "missing_memory".to_string(),
            });
        }
        if acc.memory_total_zero {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_COMPUTE.to_string(),
                target: device_id.to_string(),
                reason_code: "memory_total_zero".to_string(),
            });
        }

        if let Some(cpu_peak) = acc.cpu_peak {
            let unverified = if acc.missing_cpu {
                vec!["missing_cpu".to_string()]
            } else {
                Vec::new()
            };
            let record = build_measurement(
                input,
                MeasurementSpec {
                    check: IMPROVEMENT_CHECK_COMPUTE,
                    target: device_id,
                    metric: "cpu_peak",
                    unit: "ratio",
                    value: cpu_peak,
                    samples: acc.cpu_count,
                    evidence_refs: acc.cpu_refs,
                    unverified_scope: unverified,
                },
            )?;
            measurement_ids.push(record.id.clone());
            measurements.push(record);
        }

        if let Some(ram_peak) = acc.ram_peak {
            let mut unverified = Vec::new();
            if acc.memory_total_zero {
                unverified.push("memory_total_zero".to_string());
            }
            if acc.missing_memory {
                unverified.push("missing_memory".to_string());
            }
            let record = build_measurement(
                input,
                MeasurementSpec {
                    check: IMPROVEMENT_CHECK_COMPUTE,
                    target: device_id,
                    metric: "ram_peak",
                    unit: "ratio",
                    value: ram_peak,
                    samples: acc.ram_count,
                    evidence_refs: acc.ram_refs,
                    unverified_scope: unverified,
                },
            )?;
            measurement_ids.push(record.id.clone());
            measurements.push(record);
        }

        let waiting_record = build_measurement(
            input,
            MeasurementSpec {
                check: IMPROVEMENT_CHECK_COMPUTE,
                target: device_id,
                metric: "waiting_peak",
                unit: "count",
                value: acc.waiting_peak as f64,
                samples: acc.all_count,
                evidence_refs: acc.all_refs,
                unverified_scope: Vec::new(),
            },
        )?;
        measurement_ids.push(waiting_record.id.clone());
        exact_values.insert(
            waiting_record.id.clone(),
            (u128::from(acc.waiting_peak), false),
        );
        measurements.push(waiting_record);
        measurement_ids.sort();

        candidates.push(RankedFinding {
            representative: FindingRank::Integer(u128::from(acc.waiting_peak)),
            target: device_id.to_string(),
            finding: ImprovementFinding {
                check: IMPROVEMENT_CHECK_COMPUTE.to_string(),
                target: device_id.to_string(),
                measurement_ids,
                reason_code: "waiting_peak".to_string(),
            },
        });
    }

    candidates.sort_by(|a, b| {
        a.representative
            .cmp_desc(&b.representative)
            .then_with(|| a.target.cmp(&b.target))
    });
    Ok(CheckAggregation {
        measurements,
        gaps,
        candidates,
        exact_values,
    })
}

#[derive(Default)]
struct ToolsAccumulator<'a> {
    calls: usize,
    all_refs: BTreeSet<&'a str>,
    durations: Vec<u64>,
    duration_refs: BTreeSet<&'a str>,
    missing_duration_count: u64,
    retries: usize,
}

fn nearest_rank_p95(sorted: &[u64]) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = ((sorted.len() as u128) * 19).div_ceil(20) as usize;
    sorted.get(rank - 1).copied()
}

fn aggregate_tools(
    input: &ImprovementInput,
    samples: &[DeduplicatedTools<'_>],
) -> Result<CheckAggregation, ImprovementValidationError> {
    let mut measurements = Vec::new();
    let mut gaps = Vec::new();
    let mut candidates = Vec::new();
    let mut exact_values = BTreeMap::new();

    if samples.is_empty() {
        gaps.push(ImprovementGap {
            check: IMPROVEMENT_CHECK_TOOLS.to_string(),
            target: "*".to_string(),
            reason_code: "no_samples".to_string(),
        });
        return Ok(CheckAggregation {
            measurements,
            gaps,
            candidates,
            exact_values,
        });
    }

    let known_calls: BTreeSet<(&str, &str)> = samples
        .iter()
        .map(|entry| (entry.sample.turn_id.as_str(), entry.sample.call_id.as_str()))
        .collect();

    let mut by_tool: BTreeMap<&str, ToolsAccumulator<'_>> = BTreeMap::new();
    for entry in samples {
        let sample = entry.sample;
        let acc = by_tool.entry(sample.tool.as_str()).or_default();
        acc.calls += 1;
        acc.all_refs.extend(entry.evidence_refs.iter().copied());
        match sample.duration_ms {
            Some(duration_ms) => {
                acc.durations.push(duration_ms);
                acc.duration_refs
                    .extend(entry.evidence_refs.iter().copied());
            }
            None => acc.missing_duration_count += 1,
        }
        if let Some(retry_of) = sample.retry_of.as_deref()
            && retry_of != sample.call_id
            && known_calls.contains(&(sample.turn_id.as_str(), retry_of))
        {
            acc.retries += 1;
        }
    }

    for (tool, mut acc) in by_tool {
        let mut measurement_ids = Vec::new();
        let missing_reason = (acc.missing_duration_count > 0)
            .then(|| format!("missing_duration:count={}", acc.missing_duration_count));
        if let Some(reason_code) = &missing_reason {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_TOOLS.to_string(),
                target: tool.to_string(),
                reason_code: reason_code.clone(),
            });
        }

        let calls_record = build_measurement(
            input,
            MeasurementSpec {
                check: IMPROVEMENT_CHECK_TOOLS,
                target: tool,
                metric: "calls",
                unit: "count",
                value: acc.calls as f64,
                samples: acc.calls,
                evidence_refs: acc.all_refs.clone(),
                unverified_scope: Vec::new(),
            },
        )?;
        measurement_ids.push(calls_record.id.clone());
        exact_values.insert(calls_record.id.clone(), (acc.calls as u128, false));
        measurements.push(calls_record);

        let retries_record = build_measurement(
            input,
            MeasurementSpec {
                check: IMPROVEMENT_CHECK_TOOLS,
                target: tool,
                metric: "retries",
                unit: "count",
                value: acc.retries as f64,
                samples: acc.calls,
                evidence_refs: acc.all_refs,
                unverified_scope: Vec::new(),
            },
        )?;
        measurement_ids.push(retries_record.id.clone());
        exact_values.insert(retries_record.id.clone(), (acc.retries as u128, false));
        measurements.push(retries_record);

        let mut duration_sum_for_rank = None;
        if !acc.durations.is_empty() {
            acc.durations.sort_unstable();
            let sum_u128: u128 = acc.durations.iter().map(|&d| u128::from(d)).sum();
            let sum_f64 = sum_u128 as f64;
            let p95_u64 = nearest_rank_p95(&acc.durations).unwrap_or(0);
            let p95 = p95_u64 as f64;
            let unverified = missing_reason.into_iter().collect::<Vec<_>>();

            let sum_record = build_measurement(
                input,
                MeasurementSpec {
                    check: IMPROVEMENT_CHECK_TOOLS,
                    target: tool,
                    metric: "duration_sum",
                    unit: "ms",
                    value: sum_f64,
                    samples: acc.durations.len(),
                    evidence_refs: acc.duration_refs.clone(),
                    unverified_scope: unverified.clone(),
                },
            )?;
            measurement_ids.push(sum_record.id.clone());
            exact_values.insert(sum_record.id.clone(), (sum_u128, false));
            measurements.push(sum_record);

            let p95_record = build_measurement(
                input,
                MeasurementSpec {
                    check: IMPROVEMENT_CHECK_TOOLS,
                    target: tool,
                    metric: "duration_p95",
                    unit: "ms",
                    value: p95,
                    samples: acc.durations.len(),
                    evidence_refs: acc.duration_refs,
                    unverified_scope: unverified,
                },
            )?;
            measurement_ids.push(p95_record.id.clone());
            exact_values.insert(p95_record.id.clone(), (u128::from(p95_u64), false));
            measurements.push(p95_record);

            duration_sum_for_rank = Some(sum_u128);
        }

        if let Some(duration_sum) = duration_sum_for_rank {
            measurement_ids.sort();
            candidates.push(RankedFinding {
                representative: FindingRank::Integer(duration_sum),
                target: tool.to_string(),
                finding: ImprovementFinding {
                    check: IMPROVEMENT_CHECK_TOOLS.to_string(),
                    target: tool.to_string(),
                    measurement_ids,
                    reason_code: "duration_sum".to_string(),
                },
            });
        }
    }

    candidates.sort_by(|a, b| {
        a.representative
            .cmp_desc(&b.representative)
            .then_with(|| a.target.cmp(&b.target))
    });
    Ok(CheckAggregation {
        measurements,
        gaps,
        candidates,
        exact_values,
    })
}

fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let len = values.len();
    if len % 2 == 1 {
        values[len / 2]
    } else {
        let a = values[len / 2 - 1];
        let b = values[len / 2];
        canonical_f64(a + (b - a) / 2.0)
    }
}

fn exact_half_diff_f64(a: (u128, bool), b: (u128, bool), lower_is_better: bool) -> f64 {
    let (lhs, rhs) = if lower_is_better { (a, b) } else { (b, a) };
    let (neg, hi, lo) = if lhs >= rhs {
        (false, lhs, rhs)
    } else {
        (true, rhs, lhs)
    };
    let (whole_diff, half_diff) = match (hi.1, lo.1) {
        (true, true) | (false, false) => (hi.0 - lo.0, false),
        (true, false) => (hi.0 - lo.0, true),
        (false, true) => (hi.0 - lo.0 - 1, true),
    };
    let mag = half_u128_to_f64(whole_diff, half_diff);
    canonical_f64(if neg { -mag } else { mag })
}

fn median_u128_half(values: &mut [u128]) -> (u128, bool) {
    values.sort_unstable();
    let len = values.len();
    if len % 2 == 1 {
        (values[len / 2], false)
    } else {
        let a = values[len / 2 - 1];
        let b = values[len / 2];
        let rem = (a % 2) + (b % 2);
        ((a / 2) + (b / 2) + (rem / 2), rem % 2 == 1)
    }
}

fn half_u128_to_f64(whole: u128, has_half: bool) -> f64 {
    let base = whole as f64;
    if has_half { base + 0.5 } else { base }
}

#[derive(Default)]
struct TestsAccumulator<'a> {
    successful_ms: Vec<f64>,
    successful_refs: BTreeSet<&'a str>,
    passed_set: BTreeSet<u32>,
    ignored_set: BTreeSet<u32>,
    failed_count: u64,
}

fn aggregate_tests(
    input: &ImprovementInput,
    samples: &[DeduplicatedTests<'_>],
) -> Result<(CheckAggregation, BTreeMap<String, TestTargetMeta>), ImprovementValidationError> {
    let mut measurements = Vec::new();
    let mut gaps = Vec::new();
    let mut candidates = Vec::new();
    let mut meta_by_target = BTreeMap::new();

    if samples.is_empty() {
        gaps.push(ImprovementGap {
            check: IMPROVEMENT_CHECK_TESTS.to_string(),
            target: "*".to_string(),
            reason_code: "no_samples".to_string(),
        });
        return Ok((
            CheckAggregation {
                measurements,
                gaps,
                candidates,
                exact_values: BTreeMap::new(),
            },
            meta_by_target,
        ));
    }

    let mut by_target: BTreeMap<&str, TestsAccumulator<'_>> = BTreeMap::new();
    for entry in samples {
        let sample = entry.sample;
        let acc = by_target.entry(sample.target.as_str()).or_default();
        if sample.exit_code == 0 && sample.failed == 0 {
            let ms = canonical_f64(sample.seconds * 1000.0);
            if !ms.is_finite() {
                return Err(ImprovementValidationError::new("samples", "invalid_value"));
            }
            acc.successful_ms.push(ms);
            acc.successful_refs
                .extend(entry.evidence_refs.iter().copied());
            acc.passed_set.insert(sample.passed);
            acc.ignored_set.insert(sample.ignored);
        } else {
            acc.failed_count += 1;
        }
    }

    for (target, mut acc) in by_target {
        let mut unverified = Vec::new();
        if acc.failed_count > 0 {
            let reason = format!("failed_runs:count={}", acc.failed_count);
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_TESTS.to_string(),
                target: target.to_string(),
                reason_code: reason.clone(),
            });
            unverified.push(reason);
        }

        if acc.successful_ms.is_empty() {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_TESTS.to_string(),
                target: target.to_string(),
                reason_code: "no_successful_runs".to_string(),
            });
            meta_by_target.insert(
                target.to_string(),
                TestTargetMeta {
                    passed_set: acc.passed_set,
                    ignored_set: acc.ignored_set,
                },
            );
            continue;
        }

        if acc.passed_set.len() > 1 {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_TESTS.to_string(),
                target: target.to_string(),
                reason_code: "passed_count_mismatch".to_string(),
            });
            unverified.push("passed_count_mismatch".to_string());
        }
        if acc.ignored_set.len() > 1 {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_TESTS.to_string(),
                target: target.to_string(),
                reason_code: "ignored_count_mismatch".to_string(),
            });
            unverified.push("ignored_count_mismatch".to_string());
        }

        let median_ms = median_f64(&mut acc.successful_ms);
        let record = build_measurement(
            input,
            MeasurementSpec {
                check: IMPROVEMENT_CHECK_TESTS,
                target,
                metric: "test_total",
                unit: "ms",
                value: median_ms,
                samples: acc.successful_ms.len(),
                evidence_refs: acc.successful_refs,
                unverified_scope: unverified,
            },
        )?;
        let measurement_id = record.id.clone();
        measurements.push(record);
        candidates.push(RankedFinding {
            representative: FindingRank::Float(median_ms),
            target: target.to_string(),
            finding: ImprovementFinding {
                check: IMPROVEMENT_CHECK_TESTS.to_string(),
                target: target.to_string(),
                measurement_ids: vec![measurement_id],
                reason_code: "test_total".to_string(),
            },
        });
        meta_by_target.insert(
            target.to_string(),
            TestTargetMeta {
                passed_set: acc.passed_set,
                ignored_set: acc.ignored_set,
            },
        );
    }

    candidates.sort_by(|a, b| {
        a.representative
            .cmp_desc(&b.representative)
            .then_with(|| a.target.cmp(&b.target))
    });
    Ok((
        CheckAggregation {
            measurements,
            gaps,
            candidates,
            exact_values: BTreeMap::new(),
        },
        meta_by_target,
    ))
}

#[derive(Default)]
struct CiTargetAccumulator<'a> {
    critical_paths: Vec<u128>,
    successful_refs: BTreeSet<&'a str>,
    failed_runs: u64,
    has_missing_dep: bool,
}

fn aggregate_ci(
    input: &ImprovementInput,
    samples: &[DeduplicatedCi<'_>],
) -> Result<CheckAggregation, ImprovementValidationError> {
    let mut measurements = Vec::new();
    let mut gaps = Vec::new();
    let mut candidates = Vec::new();
    let mut exact_values = BTreeMap::new();

    if samples.is_empty() {
        gaps.push(ImprovementGap {
            check: IMPROVEMENT_CHECK_CI.to_string(),
            target: "*".to_string(),
            reason_code: "no_samples".to_string(),
        });
        return Ok(CheckAggregation {
            measurements,
            gaps,
            candidates,
            exact_values,
        });
    }

    let mut by_run: BTreeMap<&str, Vec<&DeduplicatedCi<'_>>> = BTreeMap::new();
    for entry in samples {
        by_run
            .entry(entry.sample.run_id.as_str())
            .or_default()
            .push(entry);
    }

    let mut by_target: BTreeMap<&str, CiTargetAccumulator<'_>> = BTreeMap::new();
    for jobs in by_run.into_values() {
        let run_target = jobs[0].sample.target.as_str();
        if jobs.iter().any(|j| j.sample.target != run_target) {
            return Err(ImprovementValidationError::new(
                "samples",
                "inconsistent_run_target",
            ));
        }

        let mut job_map: BTreeMap<&str, &DeduplicatedCi<'_>> = BTreeMap::new();
        for entry in &jobs {
            job_map.insert(entry.sample.job_id.as_str(), entry);
        }

        let mut in_degree: BTreeMap<&str, usize> =
            job_map.keys().map(|&job_id| (job_id, 0)).collect();
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut missing_dep = false;

        for (&job_id, entry) in &job_map {
            for dep in &entry.sample.needs {
                if job_map.contains_key(dep.as_str()) {
                    dependents.entry(dep.as_str()).or_default().push(job_id);
                    if let Some(degree) = in_degree.get_mut(job_id) {
                        *degree += 1;
                    }
                } else {
                    missing_dep = true;
                }
            }
        }

        let mut queue: Vec<&str> = in_degree
            .iter()
            .filter_map(|(&job_id, &degree)| (degree == 0).then_some(job_id))
            .collect();
        let mut order: Vec<&str> = Vec::with_capacity(job_map.len());
        let mut cursor = 0usize;
        while let Some(&job_id) = queue.get(cursor) {
            cursor += 1;
            order.push(job_id);
            if let Some(next_jobs) = dependents.get(job_id) {
                for &next in next_jobs {
                    if let Some(degree) = in_degree.get_mut(next) {
                        *degree -= 1;
                        if *degree == 0 {
                            queue.push(next);
                        }
                    }
                }
            }
        }

        if order.len() != job_map.len() {
            return Err(ImprovementValidationError::new(
                "samples",
                "cyclic_dependency",
            ));
        }

        let acc = by_target.entry(run_target).or_default();
        let failed = jobs.iter().any(|entry| !entry.sample.success);
        if missing_dep {
            acc.has_missing_dep = true;
        }
        if failed {
            acc.failed_runs += 1;
        }
        if missing_dep || failed {
            continue;
        }

        let mut longest_end: BTreeMap<&str, u128> = BTreeMap::new();
        let mut run_max = 0u128;
        for job_id in order {
            let entry = job_map[job_id];
            let max_dep = entry
                .sample
                .needs
                .iter()
                .map(|dep| longest_end[dep.as_str()])
                .max()
                .unwrap_or(0);
            let finish = u128::from(entry.sample.duration_ms) + max_dep;
            longest_end.insert(job_id, finish);
            run_max = run_max.max(finish);
            acc.successful_refs
                .extend(entry.evidence_refs.iter().copied());
        }
        acc.critical_paths.push(run_max);
    }

    for (target, mut acc) in by_target {
        let mut unverified = Vec::new();
        if acc.has_missing_dep {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_CI.to_string(),
                target: target.to_string(),
                reason_code: "missing_dependency".to_string(),
            });
            unverified.push("missing_dependency".to_string());
        }
        if acc.failed_runs > 0 {
            let reason = format!("failed_runs:count={}", acc.failed_runs);
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_CI.to_string(),
                target: target.to_string(),
                reason_code: reason.clone(),
            });
            unverified.push(reason);
        }
        if acc.critical_paths.is_empty() {
            gaps.push(ImprovementGap {
                check: IMPROVEMENT_CHECK_CI.to_string(),
                target: target.to_string(),
                reason_code: "no_successful_runs".to_string(),
            });
            continue;
        }

        let (whole, has_half) = median_u128_half(&mut acc.critical_paths);
        let median_ms = canonical_f64(half_u128_to_f64(whole, has_half));
        let record = build_measurement(
            input,
            MeasurementSpec {
                check: IMPROVEMENT_CHECK_CI,
                target,
                metric: "critical_path",
                unit: "ms",
                value: median_ms,
                samples: acc.critical_paths.len(),
                evidence_refs: acc.successful_refs,
                unverified_scope: unverified,
            },
        )?;
        let measurement_id = record.id.clone();
        exact_values.insert(measurement_id.clone(), (whole, has_half));
        measurements.push(record);
        candidates.push(RankedFinding {
            representative: FindingRank::HalfInteger(whole, has_half),
            target: target.to_string(),
            finding: ImprovementFinding {
                check: IMPROVEMENT_CHECK_CI.to_string(),
                target: target.to_string(),
                measurement_ids: vec![measurement_id],
                reason_code: "critical_path".to_string(),
            },
        });
    }

    candidates.sort_by(|a, b| {
        a.representative
            .cmp_desc(&b.representative)
            .then_with(|| a.target.cmp(&b.target))
    });
    Ok(CheckAggregation {
        measurements,
        gaps,
        candidates,
        exact_values,
    })
}

fn rank_findings(
    checks: &[String],
    candidates_by_check: &BTreeMap<&'static str, Vec<RankedFinding>>,
) -> Vec<ImprovementFinding> {
    let mut findings = Vec::new();
    let mut round = 0usize;
    while findings.len() < MAX_FINDINGS {
        let mut picked_any = false;
        for check in checks {
            if let Some(list) = candidates_by_check.get(check.as_str())
                && let Some(item) = list.get(round)
            {
                findings.push(item.finding.clone());
                picked_any = true;
                if findings.len() == MAX_FINDINGS {
                    break;
                }
            }
        }
        if !picked_any {
            break;
        }
        round += 1;
    }
    findings
}

pub fn subtract_six_utc_months(as_of_ms: i64) -> Result<i64, ImprovementValidationError> {
    let dt = DateTime::from_timestamp_millis(as_of_ms)
        .ok_or_else(|| ImprovementValidationError::new("asOfMs", "invalid_timestamp"))?;
    let target = dt
        .checked_sub_months(Months::new(6))
        .ok_or_else(|| ImprovementValidationError::new("asOfMs", "invalid_timestamp"))?;
    Ok(target.timestamp_millis())
}

fn evaluate_source(source: &HistorySource, target: Span) -> (SourceCoverage, Vec<ImprovementGap>) {
    let retention = match source.installed {
        Some(false) => CoverageRetention::NotInstalled,
        None => CoverageRetention::Unknown,
        Some(true) => match source.retention_from_ms {
            None => CoverageRetention::Unknown,
            Some(retention_from_ms) if retention_from_ms <= target.from_ms => {
                CoverageRetention::Sufficient
            }
            Some(_) => CoverageRetention::Short,
        },
    };
    let missing = compute_missing_spans(target, &source.covered);
    let target_id = format!("{}:{}", source.device_id, source.source_id);
    let mut gaps = Vec::new();
    match retention {
        CoverageRetention::Sufficient => {}
        CoverageRetention::Short => gaps.push(ImprovementGap {
            check: "history".to_string(),
            target: target_id.clone(),
            reason_code: "retention_short".to_string(),
        }),
        CoverageRetention::Unknown => gaps.push(ImprovementGap {
            check: "history".to_string(),
            target: target_id.clone(),
            reason_code: "retention_unknown".to_string(),
        }),
        CoverageRetention::NotInstalled => gaps.push(ImprovementGap {
            check: "history".to_string(),
            target: target_id.clone(),
            reason_code: "not_installed".to_string(),
        }),
    }
    if !missing.is_empty() {
        gaps.push(ImprovementGap {
            check: "history".to_string(),
            target: target_id,
            reason_code: "coverage_missing".to_string(),
        });
    }
    (
        SourceCoverage {
            device_id: source.device_id.clone(),
            source_id: source.source_id.clone(),
            retention,
            missing,
        },
        gaps,
    )
}

fn compute_missing_spans(target: Span, covered: &[Span]) -> Vec<Span> {
    let mut clipped: Vec<Span> = covered
        .iter()
        .filter_map(|span| {
            let from_ms = span.from_ms.max(target.from_ms);
            let until_ms = span.until_ms.min(target.until_ms);
            if from_ms < until_ms {
                Some(Span { from_ms, until_ms })
            } else {
                None
            }
        })
        .collect();
    clipped.sort_by_key(|s| (s.from_ms, s.until_ms));
    let mut merged: Vec<Span> = Vec::new();
    for span in clipped {
        if let Some(last) = merged.last_mut()
            && span.from_ms <= last.until_ms
        {
            last.until_ms = last.until_ms.max(span.until_ms);
        } else {
            merged.push(span);
        }
    }
    let mut missing = Vec::new();
    let mut cursor = target.from_ms;
    for span in merged {
        if cursor < span.from_ms {
            missing.push(Span {
                from_ms: cursor,
                until_ms: span.from_ms,
            });
        }
        cursor = cursor.max(span.until_ms);
    }
    if cursor < target.until_ms {
        missing.push(Span {
            from_ms: cursor,
            until_ms: target.until_ms,
        });
    }
    missing
}

fn validate_input_shape(value: &Value) -> Result<(), ImprovementValidationError> {
    let root = value
        .as_object()
        .ok_or_else(|| ImprovementValidationError::new("root", "expected_object"))?;
    check_object_keys(root, "root", &ROOT_KEYS)?;
    expect_string(root.get("schema"), "schema")?;
    expect_string(root.get("projectId"), "projectId")?;
    expect_optional_string(root.get("commit"), "commit")?;
    expect_i64(root.get("asOfMs"), "asOfMs")?;
    expect_string(root.get("environment"), "environment")?;
    expect_string(root.get("inputDigest"), "inputDigest")?;
    let checks = expect_array(root.get("checks"), "checks")?;
    for (idx, item) in checks.iter().enumerate() {
        expect_string(Some(item), &format!("checks[{idx}]"))?;
    }
    let sources = expect_array(root.get("sources"), "sources")?;
    for (idx, source_value) in sources.iter().enumerate() {
        let source_path = format!("sources[{idx}]");
        let source = source_value
            .as_object()
            .ok_or_else(|| ImprovementValidationError::new(&source_path, "expected_object"))?;
        check_object_keys(source, &source_path, &SOURCE_KEYS)?;
        expect_string(source.get("deviceId"), &format!("{source_path}.deviceId"))?;
        expect_string(source.get("sourceId"), &format!("{source_path}.sourceId"))?;
        expect_optional_bool(source.get("installed"), &format!("{source_path}.installed"))?;
        expect_optional_i64(
            source.get("retentionFromMs"),
            &format!("{source_path}.retentionFromMs"),
        )?;
        expect_optional_i64(
            source.get("lastSyncMs"),
            &format!("{source_path}.lastSyncMs"),
        )?;
        let covered = expect_array(source.get("covered"), &format!("{source_path}.covered"))?;
        for (span_idx, span_value) in covered.iter().enumerate() {
            let span_path = format!("{source_path}.covered[{span_idx}]");
            let span = span_value
                .as_object()
                .ok_or_else(|| ImprovementValidationError::new(&span_path, "expected_object"))?;
            check_object_keys(span, &span_path, &SPAN_KEYS)?;
            expect_i64(span.get("fromMs"), &format!("{span_path}.fromMs"))?;
            expect_i64(span.get("untilMs"), &format!("{span_path}.untilMs"))?;
        }
        expect_optional_string(source.get("cursor"), &format!("{source_path}.cursor"))?;
    }
    let samples = expect_array(root.get("samples"), "samples")?;
    for (idx, sample_value) in samples.iter().enumerate() {
        let sample_path = format!("samples[{idx}]");
        let sample = sample_value
            .as_object()
            .ok_or_else(|| ImprovementValidationError::new(&sample_path, "expected_object"))?;
        let kind_path = format!("{sample_path}.kind");
        let kind = match sample.get("kind") {
            None => return Err(ImprovementValidationError::new(kind_path, "missing_field")),
            Some(value) => value
                .as_str()
                .ok_or_else(|| ImprovementValidationError::new(&kind_path, "invalid_type"))?,
        };
        match kind {
            IMPROVEMENT_CHECK_COMPUTE => {
                check_object_keys(sample, &sample_path, &COMPUTE_SAMPLE_KEYS)?;
                expect_string(sample.get("id"), &format!("{sample_path}.id"))?;
                expect_i64(sample.get("atMs"), &format!("{sample_path}.atMs"))?;
                expect_string(sample.get("target"), &format!("{sample_path}.target"))?;
                expect_string(
                    sample.get("evidenceRef"),
                    &format!("{sample_path}.evidenceRef"),
                )?;
                expect_string(sample.get("deviceId"), &format!("{sample_path}.deviceId"))?;
                expect_optional_f64(
                    sample.get("cpuBusyRatio"),
                    &format!("{sample_path}.cpuBusyRatio"),
                )?;
                expect_optional_u64(
                    sample.get("memoryUsedBytes"),
                    &format!("{sample_path}.memoryUsedBytes"),
                )?;
                expect_optional_u64(
                    sample.get("memoryTotalBytes"),
                    &format!("{sample_path}.memoryTotalBytes"),
                )?;
                expect_u32(
                    sample.get("waitingTasksCount"),
                    &format!("{sample_path}.waitingTasksCount"),
                )?;
            }
            IMPROVEMENT_CHECK_TOOLS => {
                check_object_keys(sample, &sample_path, &TOOLS_SAMPLE_KEYS)?;
                expect_string(sample.get("id"), &format!("{sample_path}.id"))?;
                expect_i64(sample.get("atMs"), &format!("{sample_path}.atMs"))?;
                expect_string(sample.get("target"), &format!("{sample_path}.target"))?;
                expect_string(
                    sample.get("evidenceRef"),
                    &format!("{sample_path}.evidenceRef"),
                )?;
                expect_string(sample.get("turnId"), &format!("{sample_path}.turnId"))?;
                expect_string(sample.get("callId"), &format!("{sample_path}.callId"))?;
                expect_string(sample.get("tool"), &format!("{sample_path}.tool"))?;
                expect_optional_u64(
                    sample.get("durationMs"),
                    &format!("{sample_path}.durationMs"),
                )?;
                expect_optional_string(sample.get("retryOf"), &format!("{sample_path}.retryOf"))?;
            }
            IMPROVEMENT_CHECK_TESTS => {
                check_object_keys(sample, &sample_path, &TESTS_SAMPLE_KEYS)?;
                expect_string(sample.get("id"), &format!("{sample_path}.id"))?;
                expect_i64(sample.get("atMs"), &format!("{sample_path}.atMs"))?;
                expect_string(sample.get("target"), &format!("{sample_path}.target"))?;
                expect_string(
                    sample.get("evidenceRef"),
                    &format!("{sample_path}.evidenceRef"),
                )?;
                expect_string(sample.get("runId"), &format!("{sample_path}.runId"))?;
                expect_f64(sample.get("seconds"), &format!("{sample_path}.seconds"))?;
                expect_u32(sample.get("passed"), &format!("{sample_path}.passed"))?;
                expect_u32(sample.get("failed"), &format!("{sample_path}.failed"))?;
                expect_u32(sample.get("ignored"), &format!("{sample_path}.ignored"))?;
                expect_i32(sample.get("exitCode"), &format!("{sample_path}.exitCode"))?;
            }
            IMPROVEMENT_CHECK_CI => {
                check_object_keys(sample, &sample_path, &CI_SAMPLE_KEYS)?;
                expect_string(sample.get("id"), &format!("{sample_path}.id"))?;
                expect_i64(sample.get("atMs"), &format!("{sample_path}.atMs"))?;
                expect_string(sample.get("target"), &format!("{sample_path}.target"))?;
                expect_string(
                    sample.get("evidenceRef"),
                    &format!("{sample_path}.evidenceRef"),
                )?;
                expect_string(sample.get("runId"), &format!("{sample_path}.runId"))?;
                expect_string(sample.get("jobId"), &format!("{sample_path}.jobId"))?;
                let needs = expect_array(sample.get("needs"), &format!("{sample_path}.needs"))?;
                for (dep_idx, dep) in needs.iter().enumerate() {
                    expect_string(Some(dep), &format!("{sample_path}.needs[{dep_idx}]"))?;
                }
                expect_u64(
                    sample.get("durationMs"),
                    &format!("{sample_path}.durationMs"),
                )?;
                expect_bool(sample.get("success"), &format!("{sample_path}.success"))?;
            }
            _ => {
                return Err(ImprovementValidationError::new(
                    kind_path,
                    "unknown_sample_kind",
                ));
            }
        }
    }
    Ok(())
}

fn check_object_keys(
    map: &Map<String, Value>,
    container: &str,
    allowed: &[&str],
) -> Result<(), ImprovementValidationError> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ImprovementValidationError::new(container, "unknown_field"));
        }
    }
    for &required in allowed {
        if !map.contains_key(required) {
            let field = if container == "root" {
                required.to_string()
            } else {
                format!("{container}.{required}")
            };
            return Err(ImprovementValidationError::new(field, "missing_field"));
        }
    }
    Ok(())
}

fn expect_string(value: Option<&Value>, field: &str) -> Result<(), ImprovementValidationError> {
    if value.is_some_and(Value::is_string) {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_optional_string(
    value: Option<&Value>,
    field: &str,
) -> Result<(), ImprovementValidationError> {
    if value.is_some_and(|v| v.is_null() || v.is_string()) {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_optional_bool(
    value: Option<&Value>,
    field: &str,
) -> Result<(), ImprovementValidationError> {
    if value.is_some_and(|v| v.is_null() || v.is_boolean()) {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_bool(value: Option<&Value>, field: &str) -> Result<(), ImprovementValidationError> {
    if value.is_some_and(Value::is_boolean) {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_i32(value: Option<&Value>, field: &str) -> Result<(), ImprovementValidationError> {
    if value
        .and_then(Value::as_i64)
        .is_some_and(|n| i32::try_from(n).is_ok())
    {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_u64(value: Option<&Value>, field: &str) -> Result<(), ImprovementValidationError> {
    if value.and_then(Value::as_u64).is_some() {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_f64(value: Option<&Value>, field: &str) -> Result<(), ImprovementValidationError> {
    if value.and_then(Value::as_f64).is_some() {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_i64(value: Option<&Value>, field: &str) -> Result<(), ImprovementValidationError> {
    if value.and_then(Value::as_i64).is_some() {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_optional_i64(
    value: Option<&Value>,
    field: &str,
) -> Result<(), ImprovementValidationError> {
    if value.is_some_and(|v| v.is_null() || v.as_i64().is_some()) {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_optional_u64(
    value: Option<&Value>,
    field: &str,
) -> Result<(), ImprovementValidationError> {
    if value.is_some_and(|v| v.is_null() || v.as_u64().is_some()) {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_u32(value: Option<&Value>, field: &str) -> Result<(), ImprovementValidationError> {
    if value
        .and_then(Value::as_u64)
        .is_some_and(|n| u32::try_from(n).is_ok())
    {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_optional_f64(
    value: Option<&Value>,
    field: &str,
) -> Result<(), ImprovementValidationError> {
    if value.is_some_and(|v| v.is_null() || v.as_f64().is_some()) {
        Ok(())
    } else {
        Err(ImprovementValidationError::new(field, "invalid_type"))
    }
}

fn expect_array<'a>(
    value: Option<&'a Value>,
    field: &str,
) -> Result<&'a Vec<Value>, ImprovementValidationError> {
    value
        .and_then(Value::as_array)
        .ok_or_else(|| ImprovementValidationError::new(field, "invalid_type"))
}

fn parse_json_no_duplicate_keys(raw: &str) -> Result<Value, ImprovementValidationError> {
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    let error = RefCell::new(None);
    let value = StrictValueSeed {
        path: "root".to_string(),
        scope: SafeScope::Root,
        depth: 0,
        error: &error,
    }
    .deserialize(&mut deserializer)
    .map_err(|_| {
        error
            .borrow_mut()
            .take()
            .unwrap_or_else(|| ImprovementValidationError::new("improvement", "invalid_json"))
    })?;
    deserializer
        .end()
        .map_err(|_| ImprovementValidationError::new("improvement", "invalid_json"))?;
    Ok(value)
}

fn map_serde_error(_err: serde_json::Error) -> ImprovementValidationError {
    ImprovementValidationError::new("improvement", "invalid_schema")
}

#[derive(Clone, Copy)]
enum SafeScope {
    Root,
    SourcesArray,
    Source,
    CoveredArray,
    Span,
    SamplesArray,
    Sample,
    Opaque,
}

impl SafeScope {
    fn child_map_field(self, parent: &str, key: &str) -> (String, Self) {
        match self {
            Self::Root if ROOT_KEYS.contains(&key) => match key {
                "sources" => (key.to_string(), Self::SourcesArray),
                "samples" => (key.to_string(), Self::SamplesArray),
                _ => (key.to_string(), Self::Opaque),
            },
            Self::Source if SOURCE_KEYS.contains(&key) => {
                let path = format!("{parent}.{key}");
                if key == "covered" {
                    (path, Self::CoveredArray)
                } else {
                    (path, Self::Opaque)
                }
            }
            Self::Span if SPAN_KEYS.contains(&key) => (format!("{parent}.{key}"), Self::Opaque),
            Self::Sample
                if COMPUTE_SAMPLE_KEYS.contains(&key)
                    || TOOLS_SAMPLE_KEYS.contains(&key)
                    || TESTS_SAMPLE_KEYS.contains(&key)
                    || CI_SAMPLE_KEYS.contains(&key) =>
            {
                (format!("{parent}.{key}"), Self::Opaque)
            }
            _ => (parent.to_string(), Self::Opaque),
        }
    }

    fn child_seq_elem(self, parent: &str, idx: usize) -> (String, Self) {
        match self {
            Self::SourcesArray => (format!("{parent}[{idx}]"), Self::Source),
            Self::CoveredArray => (format!("{parent}[{idx}]"), Self::Span),
            Self::SamplesArray => (format!("{parent}[{idx}]"), Self::Sample),
            Self::Root | Self::Source | Self::Span | Self::Sample | Self::Opaque => {
                (parent.to_string(), Self::Opaque)
            }
        }
    }
}

struct StrictValueSeed<'a> {
    path: String,
    scope: SafeScope,
    depth: usize,
    error: &'a RefCell<Option<ImprovementValidationError>>,
}

impl<'de, 'a> DeserializeSeed<'de> for StrictValueSeed<'a> {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        if self.depth > MAX_JSON_DEPTH {
            let mut slot = self.error.borrow_mut();
            if slot.is_none() {
                *slot = Some(ImprovementValidationError::new(
                    self.path,
                    "max_depth_exceeded",
                ));
            }
            return Err(de::Error::custom("rejected"));
        }
        deserializer.deserialize_any(StrictValueVisitor {
            path: self.path,
            scope: self.scope,
            depth: self.depth,
            error: self.error,
        })
    }
}

struct StrictValueVisitor<'a> {
    path: String,
    scope: SafeScope,
    depth: usize,
    error: &'a RefCell<Option<ImprovementValidationError>>,
}

impl<'de, 'a> Visitor<'de> for StrictValueVisitor<'a> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E>
    where
        E: de::Error,
    {
        Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| de::Error::custom("invalid_number"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_string()))
    }

    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        let mut idx = 0usize;
        while let Some(elem) = {
            let (child_path, child_scope) = self.scope.child_seq_elem(&self.path, idx);
            seq.next_element_seed(StrictValueSeed {
                path: child_path,
                scope: child_scope,
                depth: self.depth + 1,
                error: self.error,
            })?
        } {
            values.push(elem);
            idx += 1;
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut object = Map::new();
        let mut seen = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                let mut slot = self.error.borrow_mut();
                if slot.is_none() {
                    *slot = Some(ImprovementValidationError::new(
                        self.path.clone(),
                        "duplicate_key",
                    ));
                }
                return Err(de::Error::custom("rejected"));
            }
            let (child_path, child_scope) = self.scope.child_map_field(&self.path, &key);
            let value = map.next_value_seed(StrictValueSeed {
                path: child_path,
                scope: child_scope,
                depth: self.depth + 1,
                error: self.error,
            })?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}
