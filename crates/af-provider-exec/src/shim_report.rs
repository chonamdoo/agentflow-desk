use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::error::{ExecError, ExecResult};
use crate::json::{self, JsonRef, JsonValue};

pub const MAX_SHIM_REPORT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_ZERO_DAYS: i64 = 3650;

fn invalid_report(message: impl Into<String>) -> ExecError {
    ExecError::new("invalid_report_input", message, 2)
}

fn is_valid_category(cat: &str) -> bool {
    matches!(
        cat,
        "mcp_shim" | "prompt_shim" | "provider_quirk" | "polyfill"
    )
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

pub fn parse_day_number(raw: &str) -> ExecResult<i64> {
    let bytes = raw.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(invalid_report(format!(
            "invalid date '{raw}', expected YYYY-MM-DD"
        )));
    }
    let year: i64 = raw[0..4]
        .parse()
        .map_err(|_| invalid_report(format!("invalid year in '{raw}'")))?;
    let month: u32 = raw[5..7]
        .parse()
        .map_err(|_| invalid_report(format!("invalid month in '{raw}'")))?;
    let day: u32 = raw[8..10]
        .parse()
        .map_err(|_| invalid_report(format!("invalid day in '{raw}'")))?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return Err(invalid_report(format!(
            "out-of-range calendar date '{raw}'"
        )));
    }
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Ok(era * 146_097 + doe - 719_468)
}

#[derive(Clone, Copy)]
struct BucketEntry {
    evaluations: u64,
    firings: u64,
    complete: bool,
}

fn get_str<'a>(
    obj: &'a [(Cow<'a, str>, JsonRef<'a>)],
    snake: &str,
    camel: &str,
) -> Option<&'a str> {
    json::obj_get(obj, snake)
        .or_else(|| json::obj_get(obj, camel))
        .and_then(JsonRef::as_str)
}

fn get_u64(obj: &[(Cow<'_, str>, JsonRef<'_>)], snake: &str, camel: &str) -> Option<u64> {
    json::obj_get(obj, snake)
        .or_else(|| json::obj_get(obj, camel))
        .and_then(JsonRef::as_u64)
}

fn parse_bucket_complete(obj: &[(Cow<'_, str>, JsonRef<'_>)]) -> ExecResult<bool> {
    let val = json::obj_get(obj, "bucket_complete")
        .or_else(|| json::obj_get(obj, "bucketComplete"))
        .ok_or_else(|| invalid_report("row missing bucket_complete"))?;
    match val {
        JsonRef::Bool(b) => Ok(*b),
        JsonRef::Number(raw) => match *raw {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err(invalid_report("bucket_complete must be 0, 1, or boolean")),
        },
        _ => Err(invalid_report("bucket_complete must be 0, 1, or boolean")),
    }
}

struct ShimReportData<'a> {
    candidates: Vec<&'a str>,
    insufficient_exposure: Vec<&'a str>,
    unknown_shims: BTreeSet<&'a str>,
}

fn compute_shim_report_data<'a>(
    zero_days: i64,
    parsed: &'a JsonRef<'a>,
) -> ExecResult<ShimReportData<'a>> {
    let root = parsed
        .as_object()
        .ok_or_else(|| invalid_report("shim-report input must be a json object"))?;

    let today_str = json::obj_get(root, "today")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| invalid_report("missing string 'today'"))?;
    let today_day = parse_day_number(today_str)?;

    let min_evals = get_u64(root, "min_evaluations", "minEvaluations")
        .ok_or_else(|| invalid_report("missing positive integer 'min_evaluations'"))?;
    if min_evals == 0 {
        return Err(invalid_report("min_evaluations must be at least 1"));
    }

    let registry_arr = match json::obj_get(root, "registry") {
        Some(JsonRef::Array(arr)) => arr,
        _ => return Err(invalid_report("missing 'registry' array")),
    };
    let rows_arr = match json::obj_get(root, "rows") {
        Some(JsonRef::Array(arr)) => arr,
        _ => return Err(invalid_report("missing 'rows' array")),
    };

    let mut registry: BTreeMap<&'a str, (&'a str, &'a str)> = BTreeMap::new();
    for item in registry_arr {
        let entry = item
            .as_object()
            .ok_or_else(|| invalid_report("registry entry must be an object"))?;
        let shim_id = get_str(entry, "shim_id", "shimId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid_report("registry entry missing shim_id"))?;
        let capability = json::obj_get(entry, "capability")
            .and_then(JsonRef::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid_report("registry entry missing capability"))?;
        let category = json::obj_get(entry, "category")
            .and_then(JsonRef::as_str)
            .filter(|s| is_valid_category(s))
            .ok_or_else(|| invalid_report("registry entry invalid category"))?;
        if registry.insert(shim_id, (capability, category)).is_some() {
            return Err(invalid_report(format!(
                "duplicate registry shim_id '{shim_id}'"
            )));
        }
    }

    let mut buckets_by_shim: BTreeMap<&'a str, Vec<(i64, BucketEntry)>> = BTreeMap::new();
    let mut unknown_shims = BTreeSet::new();

    for item in rows_arr {
        let row = item
            .as_object()
            .ok_or_else(|| invalid_report("row must be an object"))?;
        let shim_id = get_str(row, "shim_id", "shimId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid_report("row missing shim_id"))?;
        let bucket_day_str = get_str(row, "bucket_day", "bucketDay")
            .ok_or_else(|| invalid_report("row missing bucket_day"))?;
        let bucket_day = parse_day_number(bucket_day_str)?;
        let capability = json::obj_get(row, "capability")
            .and_then(JsonRef::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid_report("row missing capability"))?;
        let category = json::obj_get(row, "category")
            .and_then(JsonRef::as_str)
            .filter(|s| is_valid_category(s))
            .ok_or_else(|| invalid_report("row invalid category"))?;
        let evaluations = json::obj_get(row, "evaluations")
            .and_then(JsonRef::as_u64)
            .ok_or_else(|| invalid_report("row missing non-negative integer 'evaluations'"))?;
        let _bypassed = json::obj_get(row, "bypassed")
            .and_then(JsonRef::as_u64)
            .ok_or_else(|| invalid_report("row missing non-negative integer 'bypassed'"))?;
        let firings = json::obj_get(row, "firings")
            .and_then(JsonRef::as_u64)
            .ok_or_else(|| invalid_report("row missing non-negative integer 'firings'"))?;
        let complete = parse_bucket_complete(row)?;

        if let Some(last_fired) =
            json::obj_get(row, "last_fired_at").or_else(|| json::obj_get(row, "lastFiredAt"))
            && !matches!(last_fired, JsonRef::Null)
            && last_fired.as_u64().is_none()
        {
            return Err(invalid_report(
                "row last_fired_at must be null or non-negative integer",
            ));
        }

        if let Some(&(reg_cap, reg_cat)) = registry.get(shim_id) {
            if reg_cap != capability || reg_cat != category {
                return Err(invalid_report(format!(
                    "row for '{shim_id}' disagrees with registry capability/category"
                )));
            }
            let shim_buckets = buckets_by_shim.entry(shim_id).or_default();
            if shim_buckets.iter().any(|(d, _)| *d == bucket_day) {
                return Err(invalid_report(format!(
                    "duplicate row for ({shim_id}, {bucket_day_str})"
                )));
            }
            shim_buckets.push((
                bucket_day,
                BucketEntry {
                    evaluations,
                    firings,
                    complete,
                },
            ));
        } else {
            unknown_shims.insert(shim_id);
        }
    }

    let mut candidates = Vec::new();
    let mut insufficient_exposure = Vec::new();

    for &shim_id in registry.keys() {
        let shim_buckets = buckets_by_shim.get(shim_id);
        let find_day = |day: i64| -> Option<BucketEntry> {
            shim_buckets.and_then(|list| list.iter().find(|(d, _)| *d == day).map(|(_, b)| *b))
        };
        let fired_in_window = shim_buckets.is_some_and(|list| {
            list.iter()
                .any(|(d, b)| *d >= today_day - zero_days && *d <= today_day && b.firings > 0)
        });
        if fired_in_window {
            continue;
        }

        let qualifies_window = |start: i64, end: i64| -> bool {
            if shim_buckets.is_none() {
                return false;
            }
            (start..=end).all(|day| {
                find_day(day)
                    .is_some_and(|b| b.complete && b.firings == 0 && b.evaluations >= min_evals)
            })
        };

        let today_complete = find_day(today_day).is_some_and(|b| b.complete);

        let is_candidate = if today_complete {
            qualifies_window(today_day - zero_days + 1, today_day)
                || qualifies_window(today_day - zero_days, today_day - 1)
        } else {
            qualifies_window(today_day - zero_days, today_day - 1)
        };

        if is_candidate {
            candidates.push(shim_id);
        } else {
            insufficient_exposure.push(shim_id);
        }
    }

    Ok(ShimReportData {
        candidates,
        insufficient_exposure,
        unknown_shims,
    })
}

fn validate_report_inputs(zero_days: i64, raw_json: &str) -> ExecResult<()> {
    if !(1..=MAX_ZERO_DAYS).contains(&zero_days) {
        return Err(ExecError::invalid_args(format!(
            "--zero-days must be between 1 and {MAX_ZERO_DAYS}"
        )));
    }
    if raw_json.len() > MAX_SHIM_REPORT_BYTES {
        return Err(invalid_report(format!(
            "shim-report input exceeds {MAX_SHIM_REPORT_BYTES} bytes"
        )));
    }
    Ok(())
}

pub fn compute_shim_report_write_json(
    zero_days: i64,
    raw_json: &str,
    out: &mut String,
) -> ExecResult<()> {
    validate_report_inputs(zero_days, raw_json)?;
    let parsed = json::parse_borrowed(raw_json).map_err(|err| invalid_report(err.message))?;
    let data = compute_shim_report_data(zero_days, &parsed)?;
    let write_arr = |items: &[&str], buf: &mut String| {
        buf.push('[');
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                buf.push(',');
            }
            json::write_escaped_string(item, buf);
        }
        buf.push(']');
    };
    out.push_str(r#"{"candidates":"#);
    write_arr(&data.candidates, out);
    out.push_str(r#","insufficient_exposure":"#);
    write_arr(&data.insufficient_exposure, out);
    out.push_str(r#","ok":true,"unknown_shims":["#);
    for (i, item) in data.unknown_shims.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json::write_escaped_string(item, out);
    }
    out.push_str(r#"],"window_days":"#);
    out.push_str(&zero_days.to_string());
    out.push('}');
    Ok(())
}

pub fn compute_shim_report(zero_days: i64, raw_json: &str) -> ExecResult<JsonValue> {
    let mut out = String::with_capacity(256);
    compute_shim_report_write_json(zero_days, raw_json, &mut out)?;
    json::parse(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_zero_traffic_incomplete_buckets_active_and_candidates() {
        let input = r#"{
            "today": "2026-11-25",
            "min_evaluations": 10,
            "registry": [
                { "shim_id": "shim_candidate", "capability": "io.modelcontextprotocol/tasks", "category": "polyfill" },
                { "shim_id": "shim_zero_traffic", "capability": "io.modelcontextprotocol/skills", "category": "mcp_shim" },
                { "shim_id": "shim_incomplete", "capability": "io.modelcontextprotocol/files", "category": "polyfill" },
                { "shim_id": "shim_active", "capability": "io.modelcontextprotocol/tasks", "category": "mcp_shim" }
            ],
            "rows": [
                { "shim_id": "shim_candidate", "bucket_day": "2026-11-23", "capability": "io.modelcontextprotocol/tasks", "category": "polyfill", "evaluations": 12, "bypassed": 12, "firings": 0, "bucket_complete": 1 },
                { "shim_id": "shim_candidate", "bucket_day": "2026-11-24", "capability": "io.modelcontextprotocol/tasks", "category": "polyfill", "evaluations": 15, "bypassed": 15, "firings": 0, "bucket_complete": 1 },
                { "shim_id": "shim_incomplete", "bucket_day": "2026-11-23", "capability": "io.modelcontextprotocol/files", "category": "polyfill", "evaluations": 12, "bypassed": 12, "firings": 0, "bucket_complete": 1 },
                { "shim_id": "shim_incomplete", "bucket_day": "2026-11-24", "capability": "io.modelcontextprotocol/files", "category": "polyfill", "evaluations": 15, "bypassed": 15, "firings": 0, "bucket_complete": 0 },
                { "shim_id": "shim_active", "bucket_day": "2026-11-23", "capability": "io.modelcontextprotocol/tasks", "category": "mcp_shim", "evaluations": 10, "bypassed": 8, "firings": 2, "bucket_complete": 1 },
                { "shim_id": "shim_active", "bucket_day": "2026-11-24", "capability": "io.modelcontextprotocol/tasks", "category": "mcp_shim", "evaluations": 10, "bypassed": 10, "firings": 0, "bucket_complete": 1 },
                { "shim_id": "ghost_shim", "bucket_day": "2026-11-24", "capability": "io.modelcontextprotocol/tasks", "category": "mcp_shim", "evaluations": 1, "bypassed": 0, "firings": 1, "bucket_complete": 1 }
            ]
        }"#;
        let out = compute_shim_report(2, input).expect("report ok");
        let obj = out.as_object().expect("obj");
        assert_eq!(
            obj.get("candidates"),
            Some(&JsonValue::Array(vec![JsonValue::string("shim_candidate")]))
        );
        assert_eq!(
            obj.get("insufficient_exposure"),
            Some(&JsonValue::Array(vec![
                JsonValue::string("shim_incomplete"),
                JsonValue::string("shim_zero_traffic")
            ]))
        );
        assert_eq!(
            obj.get("unknown_shims"),
            Some(&JsonValue::Array(vec![JsonValue::string("ghost_shim")]))
        );
    }
}
