use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt;
use std::fs;

use af_protocol::{
    CoverageRetention, HistorySource, IMPROVEMENT_REPORT_SCHEMA, ImprovementFinding,
    ImprovementGap, ImprovementInput, ImprovementMeasurementRecord, ImprovementReport,
    ImprovementValidationError, SourceCoverage, Span,
};
use chrono::{DateTime, Months};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

const MAX_JSON_DEPTH: usize = 64;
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

    if input.sources.is_empty() {
        gaps.push(ImprovementGap {
            check: "history".to_string(),
            target: "*".to_string(),
            reason_code: "no_sources".to_string(),
        });
    } else {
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
            let (source_coverage, source_gaps) = evaluate_source(source, target);
            coverage.push(source_coverage);
            gaps.extend(source_gaps);
        }
    }

    coverage.sort_by(|a, b| (&a.device_id, &a.source_id).cmp(&(&b.device_id, &b.source_id)));
    let mut measurements: Vec<ImprovementMeasurementRecord> = Vec::new();
    let mut findings: Vec<ImprovementFinding> = Vec::new();
    measurements
        .sort_by(|a, b| (&a.check, &a.target, &a.metric).cmp(&(&b.check, &b.target, &b.metric)));
    findings.sort_by(|a, b| {
        (&a.check, &a.target, &a.reason_code).cmp(&(&b.check, &b.target, &b.reason_code))
    });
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
    expect_array(root.get("samples"), "samples")?;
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
    Source,
    Span,
    Opaque,
}

impl SafeScope {
    fn child_map_field(self, parent: &str, key: &str) -> (String, Self) {
        match self {
            Self::Root if ROOT_KEYS.contains(&key) => {
                if key == "sources" {
                    (key.to_string(), Self::Source)
                } else {
                    (key.to_string(), Self::Opaque)
                }
            }
            Self::Source if SOURCE_KEYS.contains(&key) => {
                let path = format!("{parent}.{key}");
                if key == "covered" {
                    (path, Self::Span)
                } else {
                    (path, Self::Opaque)
                }
            }
            Self::Span if SPAN_KEYS.contains(&key) => (format!("{parent}.{key}"), Self::Opaque),
            _ => (parent.to_string(), Self::Opaque),
        }
    }

    fn child_seq_elem(self, parent: &str, idx: usize) -> (String, Self) {
        match self {
            Self::Source | Self::Span => (format!("{parent}[{idx}]"), self),
            Self::Root | Self::Opaque => (parent.to_string(), Self::Opaque),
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
