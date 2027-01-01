use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::process;

use af_review::parse::{FindingSeverity, Verdict, parse};
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut material_path: Option<String> = None;
    let mut verdict_rows_path: Option<String> = None;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--review-material" => {
                i += 1;
                material_path = args.get(i).cloned();
            }
            "--verdict-rows" => {
                i += 1;
                verdict_rows_path = args.get(i).cloned();
            }
            _ => {}
        }
        i += 1;
    }
    let Some(material_path) = material_path else {
        eprintln!(
            "usage: review_bench --review-material <path.jsonl> [--verdict-rows <path.jsonl>]"
        );
        process::exit(2);
    };
    let raw = fs::read_to_string(&material_path).unwrap_or_else(|e| {
        eprintln!("read {material_path}: {e}");
        process::exit(1);
    });

    let mut expected_verdicts: BTreeMap<String, String> = BTreeMap::new();
    if let Some(vp) = &verdict_rows_path
        && let Ok(vraw) = fs::read_to_string(vp)
    {
        for line in vraw.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(val) = serde_json::from_str::<Value>(line)
                && let (Some(unit), Some(verdict)) = (
                    val.get("unit").and_then(Value::as_str),
                    val.get("verdict").and_then(Value::as_str),
                )
            {
                expected_verdicts.insert(unit.to_owned(), verdict.to_owned());
            }
        }
    }

    let mut total_rounds = 0u64;
    let mut parsed_approve = 0u64;
    let mut parsed_request_changes = 0u64;
    let mut parsed_unreadable = 0u64;
    let mut contradiction_overrides = 0u64;
    let mut findings_total = 0u64;
    let mut findings_must_fix = 0u64;
    let mut findings_should_fix = 0u64;
    let mut findings_note = 0u64;
    let mut rounds_with_findings = 0u64;
    let mut rounds_with_coverage = 0u64;
    let mut rounds_with_fail_markers = 0u64;
    let mut verdict_matches = 0u64;
    let mut verdict_compared = 0u64;

    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(text) = row.get("review_text").and_then(Value::as_str) else {
            continue;
        };
        total_rounds += 1;
        let out = parse(text.as_bytes());
        let got = match out.verdict {
            Ok(Verdict::Approve) => {
                parsed_approve += 1;
                "approve"
            }
            Ok(Verdict::RequestChanges) => {
                parsed_request_changes += 1;
                "request-changes"
            }
            Err(_) => {
                parsed_unreadable += 1;
                "unavailable"
            }
        };
        if out.contradiction_overridden {
            contradiction_overrides += 1;
        }
        if !out.findings.is_empty() {
            rounds_with_findings += 1;
        }
        if !out.coverage.is_empty() {
            rounds_with_coverage += 1;
        }
        if !out.fail_markers.is_empty() {
            rounds_with_fail_markers += 1;
        }
        for f in &out.findings {
            findings_total += 1;
            match f.severity {
                FindingSeverity::MustFix => findings_must_fix += 1,
                FindingSeverity::ShouldFix => findings_should_fix += 1,
                FindingSeverity::Note => findings_note += 1,
            }
        }
        if let Some(unit) = row.get("unit").and_then(Value::as_str)
            && let Some(want) = expected_verdicts.get(unit)
        {
            verdict_compared += 1;
            if want == got {
                verdict_matches += 1;
            }
        }
    }

    let report = json!({
        "total_rounds": total_rounds,
        "parsed_approve": parsed_approve,
        "parsed_request_changes": parsed_request_changes,
        "parsed_unreadable": parsed_unreadable,
        "contradiction_overrides": contradiction_overrides,
        "findings_total": findings_total,
        "findings_must_fix": findings_must_fix,
        "findings_should_fix": findings_should_fix,
        "findings_note": findings_note,
        "rounds_with_findings": rounds_with_findings,
        "rounds_with_coverage": rounds_with_coverage,
        "rounds_with_fail_markers": rounds_with_fail_markers,
        "verdict_compared": verdict_compared,
        "verdict_matches": verdict_matches,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
