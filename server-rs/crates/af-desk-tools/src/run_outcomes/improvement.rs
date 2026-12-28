use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;

use af_protocol::{
    ComputeSample, CoverageRetention, HistorySource, IMPROVEMENT_CHECK_COMPUTE,
    IMPROVEMENT_CHECK_HISTORY, IMPROVEMENT_CHECK_TOOLS, IMPROVEMENT_REPORT_SCHEMA,
    ImprovementFinding, ImprovementGap, ImprovementInput, ImprovementMeasurementRecord,
    ImprovementReport, ImprovementSample, ImprovementValidationError, Observation, SourceCoverage,
    Span, ToolsSample,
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

pub struct ImprovementRun {
    pub json_line: String,
    pub exit_code: i32,
}

pub fn run_file(path: &str) -> Result<ImprovementRun, ImprovementValidationError> {
    let raw = fs::read_to_string(path)
        .map_err(|_| ImprovementValidationError::new("improvement", "file_read_error"))?;
    let report = build_report_from_json(&raw)?;
    let mut json_line = serde_json::to_string(&report)
        .map_err(|_| ImprovementValidationError::new("report", "serialize_error"))?;
    json_line.push('\n');
    let exit_code = if report.gaps.is_empty() { 0 } else { 1 };
    Ok(ImprovementRun {
        json_line,
        exit_code,
    })
}

pub fn build_report_from_json(raw: &str) -> Result<ImprovementReport, ImprovementValidationError> {
    let value = parse_json_no_duplicate_keys(raw)?;
    validate_input_shape(&value)?;
    let input: ImprovementInput = serde_json::from_value(value).map_err(map_serde_error)?;
    build_report(&input)
}

pub fn build_report(
    input: &ImprovementInput,
) -> Result<ImprovementReport, ImprovementValidationError> {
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

    let (compute_samples, tools_samples) = deduplicate_samples(&input.samples)?;
    let mut measurements: Vec<ImprovementMeasurementRecord> = Vec::new();
    let mut candidates_by_check: BTreeMap<&str, Vec<RankedFinding>> = BTreeMap::new();

    if has_compute {
        let agg = aggregate_compute(input, &compute_samples)?;
        measurements.extend(agg.measurements);
        gaps.extend(agg.gaps);
        candidates_by_check.insert(IMPROVEMENT_CHECK_COMPUTE, agg.candidates);
    }
    if has_tools {
        let agg = aggregate_tools(input, &tools_samples)?;
        measurements.extend(agg.measurements);
        gaps.extend(agg.gaps);
        candidates_by_check.insert(IMPROVEMENT_CHECK_TOOLS, agg.candidates);
    }

    let findings = rank_findings(&input.checks, &candidates_by_check);

    coverage.sort_by(|a, b| (&a.device_id, &a.source_id).cmp(&(&b.device_id, &b.source_id)));
    measurements
        .sort_by(|a, b| (&a.check, &a.target, &a.metric).cmp(&(&b.check, &b.target, &b.metric)));
    gaps.sort_by(|a, b| {
        (&a.check, &a.target, &a.reason_code).cmp(&(&b.check, &b.target, &b.reason_code))
    });

    Ok(ImprovementReport {
        schema: IMPROVEMENT_REPORT_SCHEMA.to_string(),
        project_id: input.project_id.clone(),
        commit: input.commit.clone(),
        as_of_ms: input.as_of_ms,
        coverage,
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

struct RankedFinding {
    representative: u128,
    target: String,
    finding: ImprovementFinding,
}

struct CheckAggregation {
    measurements: Vec<ImprovementMeasurementRecord>,
    gaps: Vec<ImprovementGap>,
    candidates: Vec<RankedFinding>,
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

fn deduplicate_samples<'a>(
    samples: &'a [ImprovementSample],
) -> Result<(Vec<DeduplicatedCompute<'a>>, Vec<DeduplicatedTools<'a>>), ImprovementValidationError>
{
    let mut by_id: BTreeMap<&'a str, &'a ImprovementSample> = BTreeMap::new();
    let mut compute_by_key: BTreeMap<(&'a str, i64), DeduplicatedCompute<'a>> = BTreeMap::new();
    let mut tools_by_key: BTreeMap<(&'a str, &'a str), DeduplicatedTools<'a>> = BTreeMap::new();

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
        }
    }

    Ok((
        compute_by_key.into_values().collect(),
        tools_by_key.into_values().collect(),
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
        measurements.push(waiting_record);
        measurement_ids.sort();

        candidates.push(RankedFinding {
            representative: u128::from(acc.waiting_peak),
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
        b.representative
            .cmp(&a.representative)
            .then_with(|| a.target.cmp(&b.target))
    });
    Ok(CheckAggregation {
        measurements,
        gaps,
        candidates,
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
        measurements.push(retries_record);

        let mut duration_sum_for_rank = None;
        if !acc.durations.is_empty() {
            acc.durations.sort_unstable();
            let sum_u128: u128 = acc.durations.iter().map(|&d| u128::from(d)).sum();
            let sum_f64 = sum_u128 as f64;
            let p95 = nearest_rank_p95(&acc.durations).unwrap_or(0) as f64;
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
            measurements.push(p95_record);

            duration_sum_for_rank = Some(sum_u128);
        }

        if let Some(duration_sum) = duration_sum_for_rank {
            measurement_ids.sort();
            candidates.push(RankedFinding {
                representative: duration_sum,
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
        b.representative
            .cmp(&a.representative)
            .then_with(|| a.target.cmp(&b.target))
    });
    Ok(CheckAggregation {
        measurements,
        gaps,
        candidates,
    })
}

fn rank_findings(
    checks: &[String],
    candidates_by_check: &BTreeMap<&str, Vec<RankedFinding>>,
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
                if COMPUTE_SAMPLE_KEYS.contains(&key) || TOOLS_SAMPLE_KEYS.contains(&key) =>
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
