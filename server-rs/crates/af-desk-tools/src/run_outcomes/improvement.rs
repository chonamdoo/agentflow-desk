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

fn parse_json_no_duplicate_keys(raw: &str) -> Result<Value, ImprovementValidationError> {
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    let value = StrictValueSeed {
        path: String::new(),
        depth: 0,
    }
    .deserialize(&mut deserializer)
    .map_err(|err| {
        let msg = err.to_string();
        if let Some((field, _)) = msg.split_once(": duplicate_key") {
            return ImprovementValidationError::new(field.trim(), "duplicate_key");
        }
        if let Some((field, _)) = msg.split_once(": max_depth_exceeded") {
            return ImprovementValidationError::new(field.trim(), "max_depth_exceeded");
        }
        ImprovementValidationError::new("improvement", "invalid_json")
    })?;
    deserializer
        .end()
        .map_err(|_| ImprovementValidationError::new("improvement", "invalid_json"))?;
    Ok(value)
}

fn map_serde_error(err: serde_json::Error) -> ImprovementValidationError {
    let msg = err.to_string();
    if let Some(rest) = msg.strip_prefix("unknown field `")
        && let Some((field, _)) = rest.split_once('`')
    {
        return ImprovementValidationError::new(field, "unknown_field");
    }
    if let Some(rest) = msg.strip_prefix("missing field `")
        && let Some((field, _)) = rest.split_once('`')
    {
        return ImprovementValidationError::new(field, "missing_field");
    }
    ImprovementValidationError::new("improvement", "invalid_schema")
}

struct StrictValueSeed {
    path: String,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for StrictValueSeed {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        if self.depth > MAX_JSON_DEPTH {
            let label = if self.path.is_empty() {
                "$"
            } else {
                &self.path
            };
            return Err(de::Error::custom(format!("{label}: max_depth_exceeded")));
        }
        deserializer.deserialize_any(StrictValueVisitor {
            path: self.path,
            depth: self.depth,
        })
    }
}

struct StrictValueVisitor {
    path: String,
    depth: usize,
}

impl<'de> Visitor<'de> for StrictValueVisitor {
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
        while let Some(elem) = seq.next_element_seed(StrictValueSeed {
            path: format!("{}[{idx}]", self.path),
            depth: self.depth + 1,
        })? {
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
            let child_path = if self.path.is_empty() {
                key.clone()
            } else {
                format!("{}.{}", self.path, key)
            };
            if !seen.insert(key.clone()) {
                return Err(de::Error::custom(format!("{child_path}: duplicate_key")));
            }
            let value = map.next_value_seed(StrictValueSeed {
                path: child_path,
                depth: self.depth + 1,
            })?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}
