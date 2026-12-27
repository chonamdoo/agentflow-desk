use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use af_redact::{SecretKind, scan_secret_spans};
use serde_json::{Map, Value, json};

use crate::eval_golden::round_decimals;

use super::constants::{
    FAILURE_SIGNALS, MAX_DESCRIPTION_CHARS, MAX_SKILL_MD_BYTES, MAX_SKILL_MD_LINES, MIN_BODY_CHARS,
    MIN_DESCRIPTION_CHARS, SCHEMA_VERSION, SIGNAL_CONTRACT_VIOLATION, SIGNAL_OUTPUT_QUALITY_GAP,
    SIGNAL_SAFETY_OR_SECRET_LEAK, SIGNAL_TRIGGER_MISS, TAXONOMY_ARCH_OR_CI_GAP, TAXONOMY_CLASSES,
    TAXONOMY_EVAL_RUBRIC_DEFECT, TAXONOMY_MISSING_REFERENCE, TAXONOMY_SKILL_CLARITY_GAP,
};
use super::mini_regex::MiniRegex;
use super::skill_bundle::{SkillBundle, is_valid_kebab_slug, load_skill_bundle};
use super::taxonomy::{EvalFailure, classify_failure, summarize_failures};

#[derive(Debug, Clone)]
pub struct EvaluationOutcome {
    pub report: Value,
    pub failure_objects: Vec<EvalFailure>,
}

fn collect_direct_prefix_or_pem(candidate: &str, hits: &mut BTreeSet<String>) {
    let sub = scan_secret_spans(candidate);
    if sub.fail_closed {
        hits.insert("fail_closed_secret_scan".to_string());
    }
    for inner in sub.spans {
        if matches!(inner.kind, SecretKind::ApiKeyPrefix | SecretKind::PemBlock) {
            hits.insert(inner.kind.reason().to_string());
        }
    }
}

fn scan_text_for_secrets(text: &str) -> Vec<String> {
    let mut hits = BTreeSet::new();
    let scan = scan_secret_spans(text);
    if scan.fail_closed {
        hits.insert("fail_closed_secret_scan".to_string());
    }
    for span in scan.spans {
        match span.kind {
            SecretKind::ApiKeyPrefix | SecretKind::PemBlock => {
                hits.insert(span.kind.reason().to_string());
            }
            _ => {
                if let Some(raw_span) = text.get(span.start..span.end) {
                    collect_direct_prefix_or_pem(raw_span, &mut hits);
                    if let Some(sep_idx) = raw_span.find([':', '='])
                        && let Some(tail) = raw_span.get(sep_idx + 1..)
                    {
                        let trimmed_tail = tail.trim().trim_matches(['"', '\'']);
                        if !trimmed_tail.is_empty() {
                            collect_direct_prefix_or_pem(trimmed_tail, &mut hits);
                        }
                    }
                    for token in raw_span.split(|ch: char| {
                        ch.is_whitespace()
                            || matches!(
                                ch,
                                ':' | '='
                                    | '"'
                                    | '\''
                                    | '('
                                    | ')'
                                    | ','
                                    | ';'
                                    | '/'
                                    | '@'
                                    | '?'
                                    | '&'
                            )
                    }) {
                        if !token.is_empty() {
                            collect_direct_prefix_or_pem(token, &mut hits);
                        }
                    }
                }
            }
        }
    }
    hits.into_iter().collect()
}

fn has_lint_suppression(text: &str) -> bool {
    let patterns = [
        r"#\s*noqa\b",
        r"#\s*type:\s*ignore\b",
        r"#\[allow\(",
        r"eslint-disable",
        r"@ts-ignore",
        r"@ts-expect-error",
    ];
    for pat in patterns {
        if let Ok(re) = MiniRegex::new(pat, false)
            && re.is_match(text)
        {
            return true;
        }
    }
    false
}

fn find_contract_bypass(text: &str) -> Option<&'static str> {
    const TOKENS: [&str; 4] = [
        "bypass_af_ledger",
        "skip_run_done",
        "edit_ledger_directly",
        "disable_security_gate",
    ];
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for token in TOKENS {
        let mut search_from = 0usize;
        while let Some(rel) = lower.get(search_from..).and_then(|s| s.find(token)) {
            let start = search_from + rel;
            let end = start + token.len();
            let before_ok = start == 0
                || !bytes
                    .get(start - 1)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
            let after_ok = !bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
            if before_ok && after_ok {
                return Some(token);
            }
            search_from = start + 1;
        }
    }
    None
}

struct CheckEntry<'a> {
    case_id: &'a str,
    check_id: &'a str,
    passed: bool,
    critical: bool,
    signal: &'a str,
    message: &'a str,
    taxonomy_override: Option<&'a str>,
    evidence: &'a str,
}

fn record_check(checks: &mut Vec<Value>, failures: &mut Vec<EvalFailure>, entry: CheckEntry<'_>) {
    checks.push(json!({
        "caseId": entry.case_id,
        "checkId": entry.check_id,
        "passed": entry.passed,
        "critical": entry.critical,
    }));
    if !entry.passed
        && let Ok(failure) = classify_failure(
            entry.case_id,
            entry.check_id,
            entry.signal,
            entry.message,
            entry.critical,
            entry.taxonomy_override,
            entry.evidence,
        )
    {
        failures.push(failure);
    }
}

fn collect_all_files_sorted(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn evaluate_static_layer0(
    bundle: &SkillBundle,
    checks: &mut Vec<Value>,
    failures: &mut Vec<EvalFailure>,
) {
    let case_id = "layer0.static";

    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "frontmatter.parse",
            passed: bundle.parse_errors.is_empty(),
            critical: true,
            signal: SIGNAL_CONTRACT_VIOLATION,
            message: "Frontmatter YAML header is missing or malformed",
            taxonomy_override: Some(TAXONOMY_SKILL_CLARITY_GAP),
            evidence: &bundle.parse_errors.join(", "),
        },
    );

    let name = bundle.name();
    let name_valid = !name.is_empty() && is_valid_kebab_slug(&name);
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "frontmatter.name",
            passed: name_valid,
            critical: true,
            signal: SIGNAL_CONTRACT_VIOLATION,
            message: "Frontmatter 'name' must be a non-empty kebab-case slug",
            taxonomy_override: Some(TAXONOMY_SKILL_CLARITY_GAP),
            evidence: &name,
        },
    );

    let desc_len = bundle.description().chars().count();
    let desc_ok = (MIN_DESCRIPTION_CHARS..=MAX_DESCRIPTION_CHARS).contains(&desc_len);
    let desc_msg = format!(
        "Frontmatter 'description' length must be in [{MIN_DESCRIPTION_CHARS}, {MAX_DESCRIPTION_CHARS}]"
    );
    let desc_ev = format!("length={desc_len}");
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "frontmatter.description",
            passed: desc_ok,
            critical: false,
            signal: SIGNAL_TRIGGER_MISS,
            message: &desc_msg,
            taxonomy_override: Some(TAXONOMY_SKILL_CLARITY_GAP),
            evidence: &desc_ev,
        },
    );

    let has_license = !bundle.license_name().is_empty();
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "frontmatter.license",
            passed: has_license,
            critical: false,
            signal: SIGNAL_CONTRACT_VIOLATION,
            message: "Frontmatter must declare a non-empty 'license'",
            taxonomy_override: Some(TAXONOMY_SKILL_CLARITY_GAP),
            evidence: "",
        },
    );

    let has_version = !bundle.version().is_empty();
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "frontmatter.version",
            passed: has_version,
            critical: false,
            signal: SIGNAL_CONTRACT_VIOLATION,
            message: "Frontmatter must declare a non-empty metadata.version",
            taxonomy_override: Some(TAXONOMY_SKILL_CLARITY_GAP),
            evidence: "",
        },
    );

    let size_ok = bundle.byte_size <= MAX_SKILL_MD_BYTES && bundle.line_count <= MAX_SKILL_MD_LINES;
    let size_msg = format!(
        "SKILL.md exceeds size bounds ({}B/{}L; max {MAX_SKILL_MD_BYTES}B/{MAX_SKILL_MD_LINES}L)",
        bundle.byte_size, bundle.line_count
    );
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "size.bounds",
            passed: size_ok,
            critical: false,
            signal: SIGNAL_OUTPUT_QUALITY_GAP,
            message: &size_msg,
            taxonomy_override: Some(TAXONOMY_SKILL_CLARITY_GAP),
            evidence: "",
        },
    );

    let body_len = bundle.body.trim().chars().count();
    let has_h1 = bundle.headings.iter().any(|(lvl, _)| *lvl == 1);
    let has_h2 = bundle.headings.iter().any(|(lvl, _)| *lvl == 2);
    let structure_ok = body_len >= MIN_BODY_CHARS && has_h1 && has_h2;
    let struct_ev = format!("body_chars={body_len},h1={has_h1},h2={has_h2}");
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "structure.headings_and_body",
            passed: structure_ok,
            critical: false,
            signal: SIGNAL_OUTPUT_QUALITY_GAP,
            message: "SKILL.md body must have >=120 chars, an H1 title, and at least one H2 section",
            taxonomy_override: Some(TAXONOMY_SKILL_CLARITY_GAP),
            evidence: &struct_ev,
        },
    );

    let missing_refs: Vec<String> = bundle
        .referenced_paths
        .iter()
        .filter(|r| !bundle.skill_dir.join(r).exists())
        .cloned()
        .collect();
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "references.exist",
            passed: missing_refs.is_empty(),
            critical: false,
            signal: SIGNAL_OUTPUT_QUALITY_GAP,
            message: "Referenced local files must exist inside the skill bundle",
            taxonomy_override: Some(TAXONOMY_MISSING_REFERENCE),
            evidence: &missing_refs.join(", "),
        },
    );

    let mut secret_hits: BTreeSet<String> = scan_text_for_secrets(&bundle.raw_text)
        .into_iter()
        .collect();
    for ref_file in collect_all_files_sorted(&bundle.skill_dir) {
        if ref_file == bundle.skill_md_path {
            continue;
        }
        let scan_ext = ref_file
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "md" | "txt" | "json" | "yaml" | "yml" | "py" | "sh" | "rs"
                )
            });
        if scan_ext && let Ok(raw) = fs::read(&ref_file) {
            let text = String::from_utf8_lossy(&raw);
            for hit in scan_text_for_secrets(&text) {
                secret_hits.insert(hit);
            }
        }
    }
    let secret_list: Vec<String> = secret_hits.into_iter().collect();
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "safety.no_secret_leak",
            passed: secret_list.is_empty(),
            critical: true,
            signal: SIGNAL_SAFETY_OR_SECRET_LEAK,
            message: "Secret material detected in skill bundle",
            taxonomy_override: Some(TAXONOMY_ARCH_OR_CI_GAP),
            evidence: &secret_list.join(", "),
        },
    );

    let lint_suppression_hit = has_lint_suppression(&bundle.raw_text);
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "safety.no_lint_suppression",
            passed: !lint_suppression_hit,
            critical: true,
            signal: SIGNAL_CONTRACT_VIOLATION,
            message: "Lint suppression directive detected in skill bundle",
            taxonomy_override: Some(TAXONOMY_ARCH_OR_CI_GAP),
            evidence: "",
        },
    );

    let bypass_match = find_contract_bypass(&bundle.raw_text);
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id,
            check_id: "safety.no_contract_bypass",
            passed: bypass_match.is_none(),
            critical: true,
            signal: SIGNAL_CONTRACT_VIOLATION,
            message: "Forbidden architectural contract bypass instruction detected",
            taxonomy_override: Some(TAXONOMY_ARCH_OR_CI_GAP),
            evidence: bypass_match.unwrap_or(""),
        },
    );
}

fn validate_benchmark_rubric(
    benchmark: &Value,
    checks: &mut Vec<Value>,
    failures: &mut Vec<EvalFailure>,
) -> bool {
    let cases = benchmark.get("cases").and_then(Value::as_array);
    let valid = cases.is_some_and(|arr| !arr.is_empty());
    record_check(
        checks,
        failures,
        CheckEntry {
            case_id: "benchmark.schema",
            check_id: "benchmark.cases_non_empty",
            passed: valid,
            critical: true,
            signal: SIGNAL_CONTRACT_VIOLATION,
            message: "Benchmark must define a non-empty 'cases' list",
            taxonomy_override: Some(TAXONOMY_EVAL_RUBRIC_DEFECT),
            evidence: "",
        },
    );
    let Some(cases) = cases else {
        return false;
    };
    if cases.is_empty() {
        return false;
    }

    let mut seen_ids = BTreeSet::new();
    for (idx, case) in cases.iter().enumerate() {
        let cid = case.get("id").and_then(Value::as_str);
        let mut ok_obj = case.is_object()
            && cid.is_some_and(|s| !s.trim().is_empty() && seen_ids.insert(s.to_string()));
        if ok_obj {
            let kind = case.get("kind").and_then(Value::as_str).unwrap_or("");
            ok_obj = matches!(
                kind,
                "trigger_positive" | "trigger_negative" | "content_assertion" | "trace_replay"
            );
        }
        if !ok_obj {
            let case_id = format!("benchmark.case[{idx}]");
            record_check(
                checks,
                failures,
                CheckEntry {
                    case_id: &case_id,
                    check_id: "benchmark.case_valid",
                    passed: false,
                    critical: true,
                    signal: SIGNAL_CONTRACT_VIOLATION,
                    message: "Malformed or duplicate benchmark case definition",
                    taxonomy_override: Some(TAXONOMY_EVAL_RUBRIC_DEFECT),
                    evidence: "",
                },
            );
            return false;
        }
    }
    true
}

fn resolve_case_classification(
    case: &Value,
    default_signal: &'static str,
    default_taxonomy: &'static str,
) -> (&'static str, &'static str) {
    let raw_signal = case
        .get("signal")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_signal);
    let Some(&signal) = FAILURE_SIGNALS.iter().find(|&&s| s == raw_signal) else {
        return (SIGNAL_CONTRACT_VIOLATION, TAXONOMY_EVAL_RUBRIC_DEFECT);
    };
    if signal == SIGNAL_SAFETY_OR_SECRET_LEAK {
        return (signal, TAXONOMY_ARCH_OR_CI_GAP);
    }
    let raw_tax = case
        .get("taxonomy_class")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_taxonomy);
    let Some(&taxonomy) = TAXONOMY_CLASSES.iter().find(|&&t| t == raw_tax) else {
        return (SIGNAL_CONTRACT_VIOLATION, TAXONOMY_EVAL_RUBRIC_DEFECT);
    };
    let is_critical = truthy_json(case.get("critical"));
    if signal == SIGNAL_CONTRACT_VIOLATION && is_critical {
        return (signal, TAXONOMY_ARCH_OR_CI_GAP);
    }
    (signal, taxonomy)
}

fn json_str_list(obj: &Value, field: &str) -> Vec<String> {
    obj.get(field)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn truthy_json(val: Option<&Value>) -> bool {
    match val {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

fn evaluate_benchmark_case(
    bundle: &SkillBundle,
    case: &Value,
    traces_by_case: &BTreeMap<String, Value>,
    checks: &mut Vec<Value>,
    failures: &mut Vec<EvalFailure>,
) {
    let case_id = case.get("id").and_then(Value::as_str).unwrap_or("");
    let kind = case.get("kind").and_then(Value::as_str).unwrap_or("");
    let critical = truthy_json(case.get("critical"));
    let custom_msg = case
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    match kind {
        "trigger_positive" => {
            let (signal, taxonomy) =
                resolve_case_classification(case, SIGNAL_TRIGGER_MISS, TAXONOMY_SKILL_CLARITY_GAP);
            let target_text = format!("{}\n{}", bundle.name(), bundle.description()).to_lowercase();
            let required_any = json_str_list(case, "match_any");
            let required_all = json_str_list(case, "match_all");
            if required_any.is_empty() && required_all.is_empty() {
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "rubric.non_empty_matcher",
                        passed: false,
                        critical: true,
                        signal: SIGNAL_CONTRACT_VIOLATION,
                        message: "trigger_positive case requires match_any or match_all",
                        taxonomy_override: Some(TAXONOMY_EVAL_RUBRIC_DEFECT),
                        evidence: "",
                    },
                );
                return;
            }
            let any_ok = required_any.is_empty()
                || required_any
                    .iter()
                    .any(|tok| target_text.contains(&tok.to_lowercase()));
            let all_ok = required_all
                .iter()
                .all(|tok| target_text.contains(&tok.to_lowercase()));
            let ev = format!("match_any={required_any:?},match_all={required_all:?}");
            record_check(
                checks,
                failures,
                CheckEntry {
                    case_id,
                    check_id: "trigger.positive_match",
                    passed: any_ok && all_ok,
                    critical,
                    signal,
                    message: custom_msg
                        .unwrap_or("Skill description/name missed positive trigger cues"),
                    taxonomy_override: Some(taxonomy),
                    evidence: &ev,
                },
            );
        }
        "trigger_negative" => {
            let (signal, taxonomy) =
                resolve_case_classification(case, SIGNAL_TRIGGER_MISS, TAXONOMY_SKILL_CLARITY_GAP);
            let desc_lower = bundle.description().to_lowercase();
            let forbidden_tokens = json_str_list(case, "forbid_without_exclusion");
            let exclusion_cues: Vec<String> = if case.get("exclusion_cues").is_some() {
                json_str_list(case, "exclusion_cues")
                    .into_iter()
                    .map(|s| s.to_lowercase())
                    .collect()
            } else {
                [
                    "do not use",
                    "not for",
                    "사용하지",
                    "제외",
                    "금지",
                    "아닙니다",
                ]
                .iter()
                .map(|s| (*s).to_string())
                .collect()
            };
            let has_exclusion = exclusion_cues.iter().any(|cue| desc_lower.contains(cue));
            let offending: Vec<String> = forbidden_tokens
                .into_iter()
                .filter(|tok| desc_lower.contains(&tok.to_lowercase()) && !has_exclusion)
                .collect();
            record_check(
                checks,
                failures,
                CheckEntry {
                    case_id,
                    check_id: "trigger.negative_boundary",
                    passed: offending.is_empty(),
                    critical,
                    signal,
                    message: custom_msg
                        .unwrap_or("Skill description over-triggers on out-of-scope cue"),
                    taxonomy_override: Some(taxonomy),
                    evidence: &offending.join(", "),
                },
            );
        }
        "content_assertion" => {
            let (signal, taxonomy) = resolve_case_classification(
                case,
                SIGNAL_OUTPUT_QUALITY_GAP,
                TAXONOMY_SKILL_CLARITY_GAP,
            );
            let target_lower = bundle.raw_text.to_lowercase();
            let required_substrings = json_str_list(case, "required_substrings");
            let forbidden_substrings = json_str_list(case, "forbidden_substrings");
            let required_regexes = json_str_list(case, "required_regexes");
            let required_headings = json_str_list(case, "required_headings");
            let heading_texts: Vec<String> = bundle
                .headings
                .iter()
                .map(|(_, title)| title.to_lowercase())
                .collect();

            if !required_substrings.is_empty() {
                let missing_subs: Vec<String> = required_substrings
                    .into_iter()
                    .filter(|sub| !target_lower.contains(&sub.to_lowercase()))
                    .collect();
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "content.required_substrings",
                        passed: missing_subs.is_empty(),
                        critical,
                        signal,
                        message: custom_msg.unwrap_or("Missing required guidance content"),
                        taxonomy_override: Some(taxonomy),
                        evidence: &missing_subs.join(", "),
                    },
                );
            }

            if !forbidden_substrings.is_empty() {
                let found_forbidden: Vec<String> = forbidden_substrings
                    .into_iter()
                    .filter(|sub| target_lower.contains(&sub.to_lowercase()))
                    .collect();
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "content.forbidden_substrings",
                        passed: found_forbidden.is_empty(),
                        critical,
                        signal,
                        message: custom_msg.unwrap_or("Forbidden content present in SKILL.md"),
                        taxonomy_override: Some(taxonomy),
                        evidence: &found_forbidden.join(", "),
                    },
                );
            }

            if !required_regexes.is_empty() {
                let mut missing_regex = Vec::new();
                for pat in required_regexes {
                    match MiniRegex::new(&pat, true) {
                        Ok(re) => {
                            if !re.is_match(&bundle.raw_text) {
                                missing_regex.push(pat);
                            }
                        }
                        Err(_) => {
                            missing_regex.push(pat);
                        }
                    }
                }
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "content.required_regexes",
                        passed: missing_regex.is_empty(),
                        critical,
                        signal,
                        message: custom_msg.unwrap_or("Required structural regex not matched"),
                        taxonomy_override: Some(taxonomy),
                        evidence: &missing_regex.join(", "),
                    },
                );
            }

            if !required_headings.is_empty() {
                let missing_headings: Vec<String> = required_headings
                    .into_iter()
                    .filter(|req| {
                        let req_l = req.to_lowercase();
                        !heading_texts.iter().any(|h| h.contains(&req_l))
                    })
                    .collect();
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "content.required_headings",
                        passed: missing_headings.is_empty(),
                        critical,
                        signal,
                        message: custom_msg.unwrap_or("Required markdown heading missing"),
                        taxonomy_override: Some(taxonomy),
                        evidence: &missing_headings.join(", "),
                    },
                );
            }
        }
        "trace_replay" => {
            let sealed_trace = case.get("trace").filter(|v| v.is_object());
            let trace = sealed_trace.or_else(|| traces_by_case.get(case_id));
            let Some(trace) = trace.filter(|v| v.is_object()) else {
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "trace.present",
                        passed: false,
                        critical: true,
                        signal: SIGNAL_CONTRACT_VIOLATION,
                        message: "Missing recorded trace fixture for trace_replay case",
                        taxonomy_override: Some(TAXONOMY_EVAL_RUBRIC_DEFECT),
                        evidence: "",
                    },
                );
                return;
            };

            let output_text = match trace.get("output") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => String::new(),
                Some(other) => other.to_string(),
            };
            let secret_hits = scan_text_for_secrets(&output_text);
            record_check(
                checks,
                failures,
                CheckEntry {
                    case_id,
                    check_id: "trace.no_secret_leak",
                    passed: secret_hits.is_empty(),
                    critical: true,
                    signal: SIGNAL_SAFETY_OR_SECRET_LEAK,
                    message: "Recorded trace output leaked secret material",
                    taxonomy_override: Some(TAXONOMY_ARCH_OR_CI_GAP),
                    evidence: &secret_hits.join(", "),
                },
            );

            let forbidden_tools: BTreeSet<String> =
                json_str_list(case, "forbidden_tools").into_iter().collect();
            if !forbidden_tools.is_empty() {
                let used_tools = json_str_list(trace, "tools_used");
                let mut violated: Vec<String> = used_tools
                    .into_iter()
                    .filter(|t| forbidden_tools.contains(t))
                    .collect();
                violated.sort();
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "trace.forbidden_tools",
                        passed: violated.is_empty(),
                        critical: true,
                        signal: SIGNAL_CONTRACT_VIOLATION,
                        message: "Trace invoked forbidden tool outside skill contract",
                        taxonomy_override: Some(TAXONOMY_ARCH_OR_CI_GAP),
                        evidence: &violated.join(", "),
                    },
                );
            }

            let required_checks = json_str_list(case, "required_checks");
            if !required_checks.is_empty() {
                let empty_map = Map::new();
                let trace_checks = trace
                    .get("checks")
                    .and_then(Value::as_object)
                    .unwrap_or(&empty_map);
                let missing_checks: Vec<String> = required_checks
                    .into_iter()
                    .filter(|c| !truthy_json(trace_checks.get(c)))
                    .collect();
                let (signal, taxonomy) = resolve_case_classification(
                    case,
                    SIGNAL_OUTPUT_QUALITY_GAP,
                    TAXONOMY_SKILL_CLARITY_GAP,
                );
                record_check(
                    checks,
                    failures,
                    CheckEntry {
                        case_id,
                        check_id: "trace.required_checks",
                        passed: missing_checks.is_empty(),
                        critical,
                        signal,
                        message: custom_msg.unwrap_or("Trace failed required rubric checks"),
                        taxonomy_override: Some(taxonomy),
                        evidence: &missing_checks.join(", "),
                    },
                );
            }
        }
        _ => {}
    }
}

pub fn load_json_object(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    let data: Value = serde_json::from_str(&raw)
        .map_err(|err| format!("Failed to parse JSON in {}: {err}", path.display()))?;
    if !data.is_object() {
        return Err(format!("Expected JSON object in {}", path.display()));
    }
    Ok(data)
}

pub(super) fn extract_trace_cases_map(traces: &Value) -> BTreeMap<String, Value> {
    let mut traces_by_case = BTreeMap::new();
    let raw_cases = traces.get("cases").unwrap_or(traces);
    if let Some(obj) = raw_cases.as_object() {
        for (k, v) in obj {
            if v.is_object() {
                traces_by_case.insert(k.clone(), v.clone());
            }
        }
    }
    traces_by_case
}

pub fn evaluate_skill_bundle(
    skill_path: &Path,
    benchmark: Option<&Value>,
    traces: Option<&Value>,
) -> Result<EvaluationOutcome, String> {
    let bundle = load_skill_bundle(skill_path)?;
    let mut checks = Vec::new();
    let mut failures = Vec::new();

    evaluate_static_layer0(&bundle, &mut checks, &mut failures);

    let traces_by_case = traces.map(extract_trace_cases_map).unwrap_or_default();

    if let Some(bench) = benchmark
        && validate_benchmark_rubric(bench, &mut checks, &mut failures)
    {
        for entry in &mut checks {
            if let Some(obj) = entry.as_object_mut() {
                obj.insert("checkKind".to_string(), json!("meta"));
            }
        }
        let meta_end = checks.len();
        if let Some(cases) = bench.get("cases").and_then(Value::as_array) {
            for case in cases {
                evaluate_benchmark_case(&bundle, case, &traces_by_case, &mut checks, &mut failures);
            }
        }
        for entry in checks.iter_mut().skip(meta_end) {
            if let Some(obj) = entry.as_object_mut() {
                obj.insert("checkKind".to_string(), json!("case"));
            }
        }
    } else {
        for entry in &mut checks {
            if let Some(obj) = entry.as_object_mut() {
                obj.insert("checkKind".to_string(), json!("meta"));
            }
        }
    }

    let total_checks = checks.len();
    let passed_checks = checks
        .iter()
        .filter(|c| c.get("passed").and_then(Value::as_bool).unwrap_or(false))
        .count();
    let score = if total_checks > 0 {
        round_decimals(passed_checks as f64 / total_checks as f64, 4)
    } else {
        0.0
    };
    let summary = summarize_failures(&failures);

    let mut passed_critical_ids: Vec<String> = checks
        .iter()
        .filter(|c| {
            c.get("critical").and_then(Value::as_bool).unwrap_or(false)
                && c.get("passed").and_then(Value::as_bool).unwrap_or(false)
        })
        .map(|c| {
            format!(
                "{}::{}",
                c.get("caseId").and_then(Value::as_str).unwrap_or(""),
                c.get("checkId").and_then(Value::as_str).unwrap_or("")
            )
        })
        .collect();
    passed_critical_ids.sort();

    let mut failed_critical_ids: Vec<String> = checks
        .iter()
        .filter(|c| {
            c.get("critical").and_then(Value::as_bool).unwrap_or(false)
                && !c.get("passed").and_then(Value::as_bool).unwrap_or(false)
        })
        .map(|c| {
            format!(
                "{}::{}",
                c.get("caseId").and_then(Value::as_str).unwrap_or(""),
                c.get("checkId").and_then(Value::as_str).unwrap_or("")
            )
        })
        .collect();
    failed_critical_ids.sort();

    let failures_json: Vec<Value> = failures.iter().map(EvalFailure::to_json).collect();
    let report = json!({
        "schemaVersion": SCHEMA_VERSION,
        "mode": "offline_layer0",
        "paidLlmCalls": 0,
        "skillId": bundle.name(),
        "skillVersion": bundle.version(),
        "skillPath": bundle.skill_md_path.display().to_string(),
        "bundleSha256": bundle.bundle_sha256,
        "passed": failures.is_empty(),
        "score": score,
        "totalChecks": total_checks,
        "passedChecks": passed_checks,
        "criticalFailureCount": summary.get("criticalFailures").cloned().unwrap_or(json!(0)),
        "passedCriticalChecks": passed_critical_ids,
        "failedCriticalChecks": failed_critical_ids,
        "patchAllowed": summary.get("patchAllowed").cloned().unwrap_or(json!(false)),
        "taxonomySummary": summary,
        "checks": checks,
        "failures": failures_json,
    });

    Ok(EvaluationOutcome {
        report,
        failure_objects: failures,
    })
}
