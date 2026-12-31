use serde_json::Value;

use super::workdir_scan::normalized_extension;

pub const MAX_CHART_FILE_BYTES: u64 = 1024 * 1024;
pub const MAX_NOTEBOOK_FILE_BYTES: u64 = 2 * 1024 * 1024;

const STRUCTURED_MAX_DEPTH: usize = 64;
const STRUCTURED_MAX_ROWS: usize = 10_000;
const STRUCTURED_MAX_COLS: usize = 200;
const STRUCTURED_MAX_CELLS: usize = 100_000;
const CHART_MAX_KPIS: usize = 8;
const CHART_MAX_SERIES: usize = 32;
const CHART_MAX_BREAKDOWN: usize = 16;
const NOTEBOOK_MAX_CELLS: usize = 200;
const CHART_SCHEMAS: &[&str] = &["nara.report.v1", "afdesk.chart/1", "report.v1"];

pub fn max_validated_bytes_for_ext(ext: &str) -> Option<u64> {
    if ext.eq_ignore_ascii_case("json") {
        Some(MAX_CHART_FILE_BYTES)
    } else if ext.eq_ignore_ascii_case("ipynb") {
        Some(MAX_NOTEBOOK_FILE_BYTES)
    } else {
        None
    }
}

pub fn max_validated_bytes_for_name(rel_path: &str) -> Option<u64> {
    normalized_extension(rel_path).and_then(|ext| max_validated_bytes_for_ext(&ext))
}

pub fn requires_content_validation(rel_path: &str) -> bool {
    max_validated_bytes_for_name(rel_path).is_some()
}

pub fn is_valid_result_bytes(ext: &str, bytes: &[u8]) -> bool {
    if ext.eq_ignore_ascii_case("json") {
        parse_bounded_json(bytes, MAX_CHART_FILE_BYTES).is_some_and(|v| is_valid_chart_value(&v))
    } else if ext.eq_ignore_ascii_case("ipynb") {
        parse_bounded_json(bytes, MAX_NOTEBOOK_FILE_BYTES)
            .is_some_and(|v| is_valid_notebook_value(&v))
    } else {
        true
    }
}

fn parse_bounded_json(bytes: &[u8], max_bytes: u64) -> Option<Value> {
    let max_usize = usize::try_from(max_bytes).ok()?;
    if bytes.is_empty() || bytes.len() > max_usize || bytes.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if text.trim().is_empty() || text.encode_utf16().count() > max_usize {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    if !check_json_limits(&value) {
        return None;
    }
    Some(value)
}

fn check_json_limits(value: &Value) -> bool {
    let mut node_count = 0usize;
    let mut stack = vec![(value, 1usize)];
    while let Some((node, depth)) = stack.pop() {
        node_count = node_count.saturating_add(1);
        if node_count > STRUCTURED_MAX_CELLS || depth > STRUCTURED_MAX_DEPTH {
            return false;
        }
        match node {
            Value::Array(items) => {
                if items.len() > STRUCTURED_MAX_ROWS {
                    return false;
                }
                for item in items {
                    stack.push((item, depth + 1));
                }
            }
            Value::Object(map) => {
                if map.len() > STRUCTURED_MAX_COLS {
                    return false;
                }
                for val in map.values() {
                    stack.push((val, depth + 1));
                }
            }
            _ => {}
        }
    }
    true
}

fn bounded_string(value: Option<&Value>, max_len: usize) -> Option<&str> {
    let trimmed = value?.as_str()?.trim();
    if trimmed.is_empty() || trimmed.encode_utf16().count() > max_len {
        return None;
    }
    Some(trimmed)
}

fn finite_number(value: Option<&Value>) -> Option<f64> {
    let num = value?.as_f64()?;
    num.is_finite().then_some(num)
}

fn is_valid_chart_value(value: &Value) -> bool {
    let Some(root) = value.as_object() else {
        return false;
    };
    let schema = root
        .get("schema")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if !CHART_SCHEMAS.contains(&schema) {
        return false;
    }
    if bounded_string(root.get("title"), 160).is_none() {
        return false;
    }

    let mut kpis_count = 0usize;
    if let Some(raw_kpis) = root.get("kpis") {
        let Some(arr) = raw_kpis.as_array() else {
            return false;
        };
        if arr.len() > CHART_MAX_KPIS {
            return false;
        }
        for item in arr {
            let Some(obj) = item.as_object() else {
                return false;
            };
            if bounded_string(obj.get("label"), 60).is_none()
                || finite_number(obj.get("value")).is_none()
            {
                return false;
            }
            kpis_count += 1;
        }
    }

    let raw_series = root
        .get("channels")
        .filter(|v| !v.is_null())
        .or_else(|| root.get("series").filter(|v| !v.is_null()))
        .or_else(|| root.get("items").filter(|v| !v.is_null()));
    let mut series_count = 0usize;
    if let Some(val) = raw_series {
        let Some(arr) = val.as_array() else {
            return false;
        };
        if arr.len() > CHART_MAX_SERIES {
            return false;
        }
        for entry in arr {
            let Some(obj) = entry.as_object() else {
                return false;
            };
            let label = bounded_string(obj.get("name"), 80)
                .or_else(|| bounded_string(obj.get("label"), 80));
            let value = finite_number(obj.get("applications"))
                .or_else(|| finite_number(obj.get("value")))
                .or_else(|| finite_number(obj.get("count")))
                .or_else(|| finite_number(obj.get("copies")));
            if label.is_none() || value.is_none_or(|v| v < 0.0) {
                return false;
            }
            series_count += 1;
        }
    }

    let raw_breakdown = root
        .get("posterMix")
        .filter(|v| !v.is_null())
        .or_else(|| root.get("breakdown").filter(|v| !v.is_null()));
    let mut breakdown_count = 0usize;
    if let Some(val) = raw_breakdown {
        let Some(arr) = val.as_array() else {
            return false;
        };
        if arr.len() > CHART_MAX_BREAKDOWN {
            return false;
        }
        for entry in arr {
            let Some(obj) = entry.as_object() else {
                return false;
            };
            let label = bounded_string(obj.get("name"), 80)
                .or_else(|| bounded_string(obj.get("label"), 80));
            let value = finite_number(obj.get("copies"))
                .or_else(|| finite_number(obj.get("value")))
                .or_else(|| finite_number(obj.get("count")));
            if label.is_none() || value.is_none_or(|v| v < 0.0) {
                return false;
            }
            breakdown_count += 1;
        }
    }

    kpis_count > 0 || series_count > 0 || breakdown_count > 0
}

fn is_valid_notebook_source(value: &Value) -> bool {
    match value {
        Value::String(_) => true,
        Value::Array(parts) => parts.iter().all(Value::is_string),
        _ => false,
    }
}

fn is_valid_notebook_value(value: &Value) -> bool {
    let Some(root) = value.as_object() else {
        return false;
    };
    if root.get("nbformat").and_then(Value::as_u64) != Some(4) {
        return false;
    }
    let Some(cells) = root.get("cells").and_then(Value::as_array) else {
        return false;
    };
    if cells.is_empty() || cells.len() > NOTEBOOK_MAX_CELLS {
        return false;
    }
    for cell in cells {
        let Some(obj) = cell.as_object() else {
            return false;
        };
        let Some(cell_type) = obj.get("cell_type").and_then(Value::as_str) else {
            return false;
        };
        if !matches!(cell_type, "markdown" | "raw" | "code") {
            return false;
        }
        if let Some(source) = obj.get("source")
            && !is_valid_notebook_source(source)
        {
            return false;
        }
        if let Some(outputs) = obj.get("outputs")
            && !outputs.is_array()
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ACCEPTANCE_CHART: &str = r#"{
  "schema": "nara.report.v1",
  "title": "2026 봄 동네 서점 포스터전 신청 집계",
  "asOf": "2026-05-11 14:10 KST",
  "kpis": [
    { "label": "총 신청", "value": 184, "unit": "건", "delta": "+42건" },
    { "label": "예약 부수", "value": 218, "unit": "부", "baseline": "목표 300부" }
  ],
  "channels": [
    { "name": "동네 서점 QR", "applications": 78, "copies": 94, "sharePct": 42.4 },
    { "name": "뉴스레터 링크", "applications": 52, "copies": 61, "sharePct": 28.3 }
  ],
  "posterMix": [
    { "name": "A2 리소그래프", "copies": 112, "sharePct": 51.4 },
    { "name": "A3 타이포그래피", "copies": 68, "sharePct": 31.2 }
  ]
}"#;

    const ACCEPTANCE_NOTEBOOK: &str = r##"{
  "nbformat": 4,
  "nbformat_minor": 5,
  "metadata": { "language_info": { "name": "python" } },
  "cells": [
    {
      "cell_type": "markdown",
      "source": [
        "# 포스터 신청 집계 검증\n",
        "<script>window.__xss_nb_md=1</script>\n",
        "![remote-nb](https://example.invalid/nb-md.png)\n"
      ]
    },
    {
      "cell_type": "code",
      "execution_count": 1,
      "source": ["print('OK: 품목 합계 218부')\n"],
      "outputs": [
        {
          "output_type": "stream",
          "name": "stdout",
          "text": ["OK: 품목 합계 218부 · 잔여 82부\n"]
        },
        {
          "output_type": "display_data",
          "data": {
            "text/html": ["<script>window.__xss_nb_out=1</script><p>blocked</p>"],
            "application/javascript": ["window.__xss_nb_js=1"],
            "text/plain": ["저장된 노트북 요약"],
            "image/png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
            "image/svg+xml": [
              "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 120 24\"><script>window.__xss_nb_svg=1</script><rect width=\"90\" height=\"14\" fill=\"#4477e9\"/></svg>"
            ]
          },
          "metadata": {}
        }
      ]
    }
  ]
}"##;

    #[test]
    fn chart_validation_accepts_supported_schemas_and_rejects_general_or_bad_json() {
        assert!(is_valid_result_bytes("json", ACCEPTANCE_CHART.as_bytes()));
        for schema in ["afdesk.chart/1", "report.v1"] {
            let valid = json!({
                "schema": schema,
                "title": "요약 차트",
                "series": [{ "label": "A", "value": 10 }],
            });
            assert!(is_valid_result_bytes("json", valid.to_string().as_bytes()));
        }

        let kpi_only = json!({
            "schema": "report.v1",
            "title": "KPI",
            "kpis": [{ "label": "변동", "value": -5 }],
        });
        assert!(is_valid_result_bytes(
            "json",
            kpi_only.to_string().as_bytes()
        ));

        let rejected = [
            b"".as_slice(),
            b"{broken".as_slice(),
            br#"{"theme":"dark","port":8080}"#.as_slice(),
            br#"[1,2,3]"#.as_slice(),
            br#"{"schema":"other.v1","title":"X","kpis":[{"label":"a","value":1}]}"#.as_slice(),
            br#"{"schema":"nara.report.v1","title":"  ","kpis":[{"label":"a","value":1}]}"#
                .as_slice(),
            br#"{"schema":"nara.report.v1","title":"Empty"}"#.as_slice(),
            br#"{"schema":"nara.report.v1","title":"NullKpi","kpis":null,"series":[{"label":"a","value":1}]}"#
                .as_slice(),
            br#"{"schema":"nara.report.v1","title":"Neg","series":[{"label":"a","value":-1}]}"#
                .as_slice(),
            br#"{"schema":"nara.report.v1","title":"NegMix","breakdown":[{"label":"a","value":-1}]}"#
                .as_slice(),
            br#"{"schema":"nara.report.v1","title":"StrVal","kpis":[{"label":"a","value":"1"}]}"#
                .as_slice(),
        ];
        for bytes in rejected {
            assert!(!is_valid_result_bytes("json", bytes));
        }

        let too_many_kpis = json!({
            "schema": "report.v1",
            "title": "Many",
            "kpis": (0..=CHART_MAX_KPIS).map(|i| json!({ "label": format!("k{i}"), "value": i })).collect::<Vec<_>>(),
        });
        assert!(!is_valid_result_bytes(
            "json",
            too_many_kpis.to_string().as_bytes()
        ));

        let too_big = format!(
            r#"{{"schema":"report.v1","title":"{}","kpis":[{{"label":"a","value":1}}]}}"#,
            "a".repeat(MAX_CHART_FILE_BYTES as usize)
        );
        assert!(!is_valid_result_bytes("json", too_big.as_bytes()));

        let deep = format!(
            "{}{}",
            "[".repeat(STRUCTURED_MAX_DEPTH + 1),
            "]".repeat(STRUCTURED_MAX_DEPTH + 1)
        );
        assert!(!is_valid_result_bytes("json", deep.as_bytes()));
    }

    #[test]
    fn notebook_validation_accepts_saved_nbformat4_and_rejects_invalid_or_over_limit() {
        assert!(is_valid_result_bytes(
            "ipynb",
            ACCEPTANCE_NOTEBOOK.as_bytes()
        ));

        let minimal = json!({
            "nbformat": 4,
            "cells": [{ "cell_type": "markdown", "source": "# ok" }],
        });
        assert!(is_valid_result_bytes(
            "ipynb",
            minimal.to_string().as_bytes()
        ));

        let rejected = [
            b"".as_slice(),
            b"{broken".as_slice(),
            br#"{"theme":"dark"}"#.as_slice(),
            br#"{"nbformat":3,"cells":[{"cell_type":"code","source":"x"}]}"#.as_slice(),
            br#"{"nbformat":4,"cells":[]}"#.as_slice(),
            br#"{"nbformat":4,"cells":["bad"]}"#.as_slice(),
            br#"{"nbformat":4,"cells":[{"cell_type":"bogus","source":"x"}]}"#.as_slice(),
            br#"{"nbformat":4,"cells":[{"cell_type":"code","source":[123]}]}"#.as_slice(),
            br#"{"nbformat":4,"cells":[{"cell_type":"code","source":"x","outputs":"bad"}]}"#
                .as_slice(),
        ];
        for bytes in rejected {
            assert!(!is_valid_result_bytes("ipynb", bytes));
        }

        let too_many_cells = json!({
            "nbformat": 4,
            "cells": (0..=NOTEBOOK_MAX_CELLS).map(|_| json!({ "cell_type": "raw", "source": "x" })).collect::<Vec<_>>(),
        });
        assert!(!is_valid_result_bytes(
            "ipynb",
            too_many_cells.to_string().as_bytes()
        ));

        let too_big = format!(
            r#"{{"nbformat":4,"cells":[{{"cell_type":"raw","source":"{}"}}]}}"#,
            "x".repeat(MAX_NOTEBOOK_FILE_BYTES as usize)
        );
        assert!(!is_valid_result_bytes("ipynb", too_big.as_bytes()));
    }
}
