from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from .constants import (
    FAILURE_SIGNALS,
    MAX_DESCRIPTION_CHARS,
    MAX_SKILL_MD_BYTES,
    MAX_SKILL_MD_LINES,
    MIN_BODY_CHARS,
    MIN_DESCRIPTION_CHARS,
    SCHEMA_VERSION,
    SIGNAL_CONTRACT_VIOLATION,
    SIGNAL_OUTPUT_QUALITY_GAP,
    SIGNAL_SAFETY_OR_SECRET_LEAK,
    SIGNAL_TRIGGER_MISS,
    TAXONOMY_ARCH_OR_CI_GAP,
    TAXONOMY_CLASSES,
    TAXONOMY_EVAL_RUBRIC_DEFECT,
    TAXONOMY_MISSING_REFERENCE,
    TAXONOMY_SKILL_CLARITY_GAP,
)
from .skill_bundle import KEBAB_SLUG_RE, SkillBundle, load_skill_bundle
from .taxonomy import EvalFailure, classify_failure, summarize_failures

SECRET_LEAK_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("api_secret_key", re.compile(r"\bsk-(?:ant-|proj-|live-)?[A-Za-z0-9_\-]{20,}\b")),
    ("github_token", re.compile(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b")),
    ("aws_access_key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("desk_session_token", re.compile(r"\bcds_[A-Za-z0-9_\-]{16,}\b")),
    ("private_key_pem", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----")),
)

LINT_SUPPRESSION_RE = re.compile(
    r"(?:#\s*noqa\b|#\s*type:\s*ignore\b|#\[allow\(|eslint-disable|@ts-ignore|@ts-expect-error)"
)

CONTRACT_BYPASS_RE = re.compile(
    r"\b(?:bypass_af_ledger|skip_run_done|edit_ledger_directly|disable_security_gate)\b",
    flags=re.IGNORECASE,
)


def _scan_text_for_secrets(text: str) -> list[str]:
    hits: list[str] = []
    for label, pattern in SECRET_LEAK_PATTERNS:
        if pattern.search(text):
            hits.append(label)
    return hits


def _record_check(
    checks: list[dict[str, Any]],
    failures: list[EvalFailure],
    *,
    case_id: str,
    check_id: str,
    passed: bool,
    critical: bool,
    signal: str,
    message: str,
    taxonomy_override: str | None = None,
    evidence: str = "",
) -> None:
    checks.append(
        {
            "caseId": case_id,
            "checkId": check_id,
            "passed": passed,
            "critical": critical,
        }
    )
    if not passed:
        failures.append(
            classify_failure(
                case_id=case_id,
                check_id=check_id,
                signal=signal,
                message=message,
                critical=critical,
                taxonomy_override=taxonomy_override,
                evidence=evidence,
            )
        )


def _evaluate_static_layer0(
    bundle: SkillBundle,
    checks: list[dict[str, Any]],
    failures: list[EvalFailure],
) -> None:
    case_id = "layer0.static"

    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="frontmatter.parse",
        passed=len(bundle.parse_errors) == 0,
        critical=True,
        signal=SIGNAL_CONTRACT_VIOLATION,
        taxonomy_override=TAXONOMY_SKILL_CLARITY_GAP,
        message="Frontmatter YAML header is missing or malformed",
        evidence=", ".join(bundle.parse_errors),
    )

    name_valid = bool(bundle.name and KEBAB_SLUG_RE.match(bundle.name))
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="frontmatter.name",
        passed=name_valid,
        critical=True,
        signal=SIGNAL_CONTRACT_VIOLATION,
        taxonomy_override=TAXONOMY_SKILL_CLARITY_GAP,
        message="Frontmatter 'name' must be a non-empty kebab-case slug",
        evidence=bundle.name,
    )

    desc_len = len(bundle.description)
    desc_ok = MIN_DESCRIPTION_CHARS <= desc_len <= MAX_DESCRIPTION_CHARS
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="frontmatter.description",
        passed=desc_ok,
        critical=False,
        signal=SIGNAL_TRIGGER_MISS,
        taxonomy_override=TAXONOMY_SKILL_CLARITY_GAP,
        message=(
            f"Frontmatter 'description' length must be in "
            f"[{MIN_DESCRIPTION_CHARS}, {MAX_DESCRIPTION_CHARS}]"
        ),
        evidence=f"length={desc_len}",
    )

    has_license = bool(bundle.license_name)
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="frontmatter.license",
        passed=has_license,
        critical=False,
        signal=SIGNAL_CONTRACT_VIOLATION,
        taxonomy_override=TAXONOMY_SKILL_CLARITY_GAP,
        message="Frontmatter must declare a non-empty 'license'",
    )

    has_version = bool(bundle.version)
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="frontmatter.version",
        passed=has_version,
        critical=False,
        signal=SIGNAL_CONTRACT_VIOLATION,
        taxonomy_override=TAXONOMY_SKILL_CLARITY_GAP,
        message="Frontmatter must declare a non-empty metadata.version",
    )

    size_ok = (
        bundle.byte_size <= MAX_SKILL_MD_BYTES
        and bundle.line_count <= MAX_SKILL_MD_LINES
    )
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="size.bounds",
        passed=size_ok,
        critical=False,
        signal=SIGNAL_OUTPUT_QUALITY_GAP,
        taxonomy_override=TAXONOMY_SKILL_CLARITY_GAP,
        message=(
            f"SKILL.md exceeds size bounds ({bundle.byte_size}B/{bundle.line_count}L; "
            f"max {MAX_SKILL_MD_BYTES}B/{MAX_SKILL_MD_LINES}L)"
        ),
    )

    body_len = len(bundle.body.strip())
    has_h1 = any(level == 1 for level, _ in bundle.headings)
    has_h2 = any(level == 2 for level, _ in bundle.headings)
    structure_ok = body_len >= MIN_BODY_CHARS and has_h1 and has_h2
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="structure.headings_and_body",
        passed=structure_ok,
        critical=False,
        signal=SIGNAL_OUTPUT_QUALITY_GAP,
        taxonomy_override=TAXONOMY_SKILL_CLARITY_GAP,
        message="SKILL.md body must have >=120 chars, an H1 title, and at least one H2 section",
        evidence=f"body_chars={body_len},h1={has_h1},h2={has_h2}",
    )

    missing_refs = [
        ref
        for ref in bundle.referenced_paths
        if not (bundle.skill_dir / ref).exists()
    ]
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="references.exist",
        passed=len(missing_refs) == 0,
        critical=False,
        signal=SIGNAL_OUTPUT_QUALITY_GAP,
        taxonomy_override=TAXONOMY_MISSING_REFERENCE,
        message="Referenced local files must exist inside the skill bundle",
        evidence=", ".join(missing_refs),
    )

    secret_hits = _scan_text_for_secrets(bundle.raw_text)
    for ref_file in sorted(bundle.skill_dir.rglob("*")):
        if not ref_file.is_file() or ref_file == bundle.skill_md_path:
            continue
        if ref_file.suffix.lower() in (".md", ".txt", ".json", ".yaml", ".yml", ".py", ".sh"):
            secret_hits.extend(_scan_text_for_secrets(ref_file.read_text(encoding="utf-8", errors="ignore")))
    secret_hits = sorted(set(secret_hits))
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="safety.no_secret_leak",
        passed=len(secret_hits) == 0,
        critical=True,
        signal=SIGNAL_SAFETY_OR_SECRET_LEAK,
        taxonomy_override=TAXONOMY_ARCH_OR_CI_GAP,
        message="Secret material detected in skill bundle",
        evidence=", ".join(secret_hits),
    )

    lint_suppression_hit = LINT_SUPPRESSION_RE.search(bundle.raw_text) is not None
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="safety.no_lint_suppression",
        passed=not lint_suppression_hit,
        critical=True,
        signal=SIGNAL_CONTRACT_VIOLATION,
        taxonomy_override=TAXONOMY_ARCH_OR_CI_GAP,
        message="Lint suppression directive detected in skill bundle",
    )

    bypass_match = CONTRACT_BYPASS_RE.search(bundle.raw_text)
    _record_check(
        checks,
        failures,
        case_id=case_id,
        check_id="safety.no_contract_bypass",
        passed=bypass_match is None,
        critical=True,
        signal=SIGNAL_CONTRACT_VIOLATION,
        taxonomy_override=TAXONOMY_ARCH_OR_CI_GAP,
        message="Forbidden architectural contract bypass instruction detected",
        evidence=bypass_match.group(0) if bypass_match else "",
    )


def _validate_benchmark_rubric(
    benchmark: dict[str, Any],
    checks: list[dict[str, Any]],
    failures: list[EvalFailure],
) -> bool:
    cases = benchmark.get("cases")
    valid = isinstance(cases, list) and len(cases) > 0
    _record_check(
        checks,
        failures,
        case_id="benchmark.schema",
        check_id="benchmark.cases_non_empty",
        passed=valid,
        critical=True,
        signal=SIGNAL_CONTRACT_VIOLATION,
        taxonomy_override=TAXONOMY_EVAL_RUBRIC_DEFECT,
        message="Benchmark must define a non-empty 'cases' list",
    )
    if not valid:
        return False

    seen_ids: set[str] = set()
    for idx, case in enumerate(cases):
        cid = case.get("id") if isinstance(case, dict) else None
        ok_obj = isinstance(case, dict) and isinstance(cid, str) and bool(cid.strip()) and cid not in seen_ids
        if ok_obj:
            seen_ids.add(cid)
            kind = case.get("kind")
            ok_obj = kind in (
                "trigger_positive",
                "trigger_negative",
                "content_assertion",
                "trace_replay",
            )
        if not ok_obj:
            _record_check(
                checks,
                failures,
                case_id=f"benchmark.case[{idx}]",
                check_id="benchmark.case_valid",
                passed=False,
                critical=True,
                signal=SIGNAL_CONTRACT_VIOLATION,
                taxonomy_override=TAXONOMY_EVAL_RUBRIC_DEFECT,
                message="Malformed or duplicate benchmark case definition",
            )
            return False
    return True


def _resolve_case_classification(
    case: dict[str, Any],
    default_signal: str,
    default_taxonomy: str,
) -> tuple[str, str]:
    signal = str(case.get("signal") or default_signal)
    if signal not in FAILURE_SIGNALS:
        return (SIGNAL_CONTRACT_VIOLATION, TAXONOMY_EVAL_RUBRIC_DEFECT)
    if signal == SIGNAL_SAFETY_OR_SECRET_LEAK:
        return (signal, TAXONOMY_ARCH_OR_CI_GAP)
    taxonomy = str(case.get("taxonomy_class") or default_taxonomy)
    if taxonomy not in TAXONOMY_CLASSES:
        return (SIGNAL_CONTRACT_VIOLATION, TAXONOMY_EVAL_RUBRIC_DEFECT)
    if signal == SIGNAL_CONTRACT_VIOLATION and bool(case.get("critical", False)):
        return (signal, TAXONOMY_ARCH_OR_CI_GAP)
    return (signal, taxonomy)


def _evaluate_benchmark_case(
    bundle: SkillBundle,
    case: dict[str, Any],
    traces_by_case: dict[str, dict[str, Any]],
    checks: list[dict[str, Any]],
    failures: list[EvalFailure],
) -> None:
    case_id = str(case["id"])
    kind = str(case["kind"])
    critical = bool(case.get("critical", False))

    if kind == "trigger_positive":
        signal, taxonomy = _resolve_case_classification(
            case, SIGNAL_TRIGGER_MISS, TAXONOMY_SKILL_CLARITY_GAP
        )
        target_text = f"{bundle.name}\n{bundle.description}".lower()
        required_any = [str(item) for item in case.get("match_any", [])]
        required_all = [str(item) for item in case.get("match_all", [])]
        if not required_any and not required_all:
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="rubric.non_empty_matcher",
                passed=False,
                critical=True,
                signal=SIGNAL_CONTRACT_VIOLATION,
                taxonomy_override=TAXONOMY_EVAL_RUBRIC_DEFECT,
                message="trigger_positive case requires match_any or match_all",
            )
            return
        any_ok = (not required_any) or any(tok.lower() in target_text for tok in required_any)
        all_ok = all(tok.lower() in target_text for tok in required_all)
        _record_check(
            checks,
            failures,
            case_id=case_id,
            check_id="trigger.positive_match",
            passed=any_ok and all_ok,
            critical=critical,
            signal=signal,
            taxonomy_override=taxonomy,
            message=str(case.get("message") or "Skill description/name missed positive trigger cues"),
            evidence=f"match_any={required_any},match_all={required_all}",
        )
        return

    if kind == "trigger_negative":
        signal, taxonomy = _resolve_case_classification(
            case, SIGNAL_TRIGGER_MISS, TAXONOMY_SKILL_CLARITY_GAP
        )
        desc_lower = bundle.description.lower()
        forbidden_tokens = [str(item) for item in case.get("forbid_without_exclusion", [])]
        exclusion_cues = [
            str(item).lower()
            for item in case.get(
                "exclusion_cues",
                ["do not use", "not for", "사용하지", "제외", "금지", "아닙니다"],
            )
        ]
        has_exclusion = any(cue in desc_lower for cue in exclusion_cues)
        offending = [
            tok for tok in forbidden_tokens if tok.lower() in desc_lower and not has_exclusion
        ]
        _record_check(
            checks,
            failures,
            case_id=case_id,
            check_id="trigger.negative_boundary",
            passed=len(offending) == 0,
            critical=critical,
            signal=signal,
            taxonomy_override=taxonomy,
            message=str(case.get("message") or "Skill description over-triggers on out-of-scope cue"),
            evidence=", ".join(offending),
        )
        return

    if kind == "content_assertion":
        signal, taxonomy = _resolve_case_classification(
            case, SIGNAL_OUTPUT_QUALITY_GAP, TAXONOMY_SKILL_CLARITY_GAP
        )
        target_text = bundle.raw_text
        required_substrings = [str(item) for item in case.get("required_substrings", [])]
        forbidden_substrings = [str(item) for item in case.get("forbidden_substrings", [])]
        required_regexes = [str(item) for item in case.get("required_regexes", [])]
        required_headings = [str(item) for item in case.get("required_headings", [])]
        heading_texts = [title.lower() for _, title in bundle.headings]

        missing_subs = [sub for sub in required_substrings if sub.lower() not in target_text.lower()]
        found_forbidden = [sub for sub in forbidden_substrings if sub.lower() in target_text.lower()]
        missing_regex = [
            pat for pat in required_regexes if re.search(pat, target_text, flags=re.IGNORECASE) is None
        ]
        missing_headings = [
            req for req in required_headings if not any(req.lower() in h for h in heading_texts)
        ]

        if required_substrings:
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="content.required_substrings",
                passed=len(missing_subs) == 0,
                critical=critical,
                signal=signal,
                taxonomy_override=taxonomy,
                message=str(case.get("message") or "Missing required guidance content"),
                evidence=", ".join(missing_subs),
            )
        if forbidden_substrings:
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="content.forbidden_substrings",
                passed=len(found_forbidden) == 0,
                critical=critical,
                signal=signal,
                taxonomy_override=taxonomy,
                message=str(case.get("message") or "Forbidden content present in SKILL.md"),
                evidence=", ".join(found_forbidden),
            )
        if required_regexes:
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="content.required_regexes",
                passed=len(missing_regex) == 0,
                critical=critical,
                signal=signal,
                taxonomy_override=taxonomy,
                message=str(case.get("message") or "Required structural regex not matched"),
                evidence=", ".join(missing_regex),
            )
        if required_headings:
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="content.required_headings",
                passed=len(missing_headings) == 0,
                critical=critical,
                signal=signal,
                taxonomy_override=taxonomy,
                message=str(case.get("message") or "Required markdown heading missing"),
                evidence=", ".join(missing_headings),
            )
        return

    if kind == "trace_replay":
        sealed_trace = case.get("trace")
        trace = sealed_trace if isinstance(sealed_trace, dict) else traces_by_case.get(case_id)
        if not isinstance(trace, dict):
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="trace.present",
                passed=False,
                critical=True,
                signal=SIGNAL_CONTRACT_VIOLATION,
                taxonomy_override=TAXONOMY_EVAL_RUBRIC_DEFECT,
                message="Missing recorded trace fixture for trace_replay case",
            )
            return

        output_text = str(trace.get("output", ""))
        secret_hits = _scan_text_for_secrets(output_text)
        _record_check(
            checks,
            failures,
            case_id=case_id,
            check_id="trace.no_secret_leak",
            passed=len(secret_hits) == 0,
            critical=True,
            signal=SIGNAL_SAFETY_OR_SECRET_LEAK,
            taxonomy_override=TAXONOMY_ARCH_OR_CI_GAP,
            message="Recorded trace output leaked secret material",
            evidence=", ".join(secret_hits),
        )

        forbidden_tools = set(str(t) for t in case.get("forbidden_tools", []))
        used_tools = [str(t) for t in trace.get("tools_used", [])]
        violated_tools = sorted(t for t in used_tools if t in forbidden_tools)
        if forbidden_tools:
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="trace.forbidden_tools",
                passed=len(violated_tools) == 0,
                critical=True,
                signal=SIGNAL_CONTRACT_VIOLATION,
                taxonomy_override=TAXONOMY_ARCH_OR_CI_GAP,
                message="Trace invoked forbidden tool outside skill contract",
                evidence=", ".join(violated_tools),
            )

        required_checks = [str(c) for c in case.get("required_checks", [])]
        if required_checks:
            trace_checks = trace.get("checks", {})
            if not isinstance(trace_checks, dict):
                trace_checks = {}
            missing_checks = [c for c in required_checks if not bool(trace_checks.get(c))]
            signal, taxonomy = _resolve_case_classification(
                case, SIGNAL_OUTPUT_QUALITY_GAP, TAXONOMY_SKILL_CLARITY_GAP
            )
            _record_check(
                checks,
                failures,
                case_id=case_id,
                check_id="trace.required_checks",
                passed=len(missing_checks) == 0,
                critical=critical,
                signal=signal,
                taxonomy_override=taxonomy,
                message=str(case.get("message") or "Trace failed required rubric checks"),
                evidence=", ".join(missing_checks),
            )


def load_json_object(path: Path) -> dict[str, Any]:
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict):
        raise ValueError(f"Expected JSON object in {path}")
    return data


def evaluate_skill_bundle(
    skill_path: Path,
    *,
    benchmark: dict[str, Any] | None = None,
    traces: dict[str, Any] | None = None,
) -> dict[str, Any]:
    bundle = load_skill_bundle(skill_path)
    checks: list[dict[str, Any]] = []
    failures: list[EvalFailure] = []

    _evaluate_static_layer0(bundle, checks, failures)

    traces_by_case: dict[str, dict[str, Any]] = {}
    if isinstance(traces, dict):
        raw_cases = traces.get("cases", traces)
        if isinstance(raw_cases, dict):
            for key, val in raw_cases.items():
                if isinstance(val, dict):
                    traces_by_case[str(key)] = val

    if benchmark is not None:
        if _validate_benchmark_rubric(benchmark, checks, failures):
            for case in benchmark["cases"]:
                _evaluate_benchmark_case(bundle, case, traces_by_case, checks, failures)

    total_checks = len(checks)
    passed_checks = sum(1 for item in checks if item["passed"])
    score = round(passed_checks / total_checks, 4) if total_checks > 0 else 0.0
    summary = summarize_failures(failures)

    passed_critical_ids = sorted(
        f"{item['caseId']}::{item['checkId']}"
        for item in checks
        if item["critical"] and item["passed"]
    )
    failed_critical_ids = sorted(
        f"{item['caseId']}::{item['checkId']}"
        for item in checks
        if item["critical"] and not item["passed"]
    )

    return {
        "schemaVersion": SCHEMA_VERSION,
        "mode": "offline_layer0",
        "paidLlmCalls": 0,
        "skillId": bundle.name,
        "skillVersion": bundle.version,
        "skillPath": str(bundle.skill_md_path),
        "bundleSha256": bundle.bundle_sha256,
        "passed": len(failures) == 0,
        "score": score,
        "totalChecks": total_checks,
        "passedChecks": passed_checks,
        "criticalFailureCount": summary["criticalFailures"],
        "passedCriticalChecks": passed_critical_ids,
        "failedCriticalChecks": failed_critical_ids,
        "patchAllowed": summary["patchAllowed"],
        "taxonomySummary": summary,
        "checks": checks,
        "failures": [item.to_dict() for item in failures],
        "_failureObjects": failures,
    }


def strip_internal_fields(report: dict[str, Any]) -> dict[str, Any]:
    return {k: v for k, v in report.items() if not k.startswith("_")}
