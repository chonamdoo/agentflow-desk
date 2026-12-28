use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use af_protocol::{ImprovementInput, ImprovementSample};

use crate::improvement_collectors::scope_guard::{ScopeFile, ScopeGuard};
use crate::improvement_collectors::{
    CandidateScope, EffortLevel, EvidenceKind, EvidenceRef, EvidenceStrength, ImpactLevel,
    RawCandidate, RunOutcomeEntry, SignalFamily, SignalOutcome, SignalStatus,
};
use crate::run_outcomes::classify::{BoardRun, Class, CostEvidence, Inputs, SummaryEvidence};
use crate::run_outcomes::{classify, improvement};

pub const SIGNAL_RUN_OUTCOMES: &str = "run_outcomes";
pub const SIGNAL_ARCHITECTURE_BOUNDARIES: &str = "architecture_boundaries";
pub const SIGNAL_TEST_HYGIENE: &str = "test_hygiene";
pub const SIGNAL_BUILD_TEST_REGRESSIONS: &str = "build_test_regressions";
pub const SIGNAL_DEAD_OR_UNWIRED_SURFACES: &str = "dead_or_unwired_surfaces";

pub const CODING_SIGNALS: [&str; 5] = [
    SIGNAL_RUN_OUTCOMES,
    SIGNAL_ARCHITECTURE_BOUNDARIES,
    SIGNAL_TEST_HYGIENE,
    SIGNAL_BUILD_TEST_REGRESSIONS,
    SIGNAL_DEAD_OR_UNWIRED_SURFACES,
];

pub struct CodingOutput {
    pub signals: Vec<SignalOutcome>,
    pub candidates: Vec<RawCandidate>,
    pub verified_scope: Vec<String>,
    pub unverified_scope: Vec<String>,
}

pub struct CodeFileContent {
    pub rel_path: String,
    pub text: String,
}

pub struct CodingInput<'a> {
    pub run_outcomes: &'a [RunOutcomeEntry],
    pub board_json: Option<&'a str>,
    pub run_summaries_json: &'a BTreeMap<String, String>,
    pub run_events_jsonl: &'a BTreeMap<String, Vec<String>>,
    pub run_costs_json: &'a BTreeMap<String, String>,
    pub improvement_input: Option<&'a ImprovementInput>,
}

pub fn load_scoped_code_files(
    guard: &ScopeGuard,
) -> (Vec<CodeFileContent>, Vec<String>, Vec<String>) {
    if !guard.allows_coding_signal() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let walk = guard.walk_code_files();
    let mut remaining_bytes = guard.limits().max_total_bytes;
    let mut files = Vec::new();
    let mut unread = 0usize;
    for file in &walk.files {
        match guard.read_bounded_utf8(file, &mut remaining_bytes) {
            Some(text) => files.push(CodeFileContent {
                rel_path: file.rel_path.clone(),
                text,
            }),
            None => unread += 1,
        }
    }
    let mut verified = vec![format!("코드 범위 파일 {}건 확인", files.len())];
    if !guard.code_scope_globs().is_empty() {
        verified.push(format!(
            "codeScopeGlobs 적용: {}",
            guard.code_scope_globs().join(", ")
        ));
    }
    let mut unverified = Vec::new();
    if walk.skipped_outside_scope > 0 {
        unverified.push(format!(
            "범위 밖 파일 {}건 제외",
            walk.skipped_outside_scope
        ));
    }
    if walk.skipped_symlinks > 0 {
        unverified.push(format!("심볼릭 링크 {}건 제외", walk.skipped_symlinks));
    }
    if walk.truncated {
        unverified.push("파일 수 또는 깊이 한도로 일부 코드 파일 미확인".to_string());
    }
    if unread > 0 {
        unverified.push(format!("크기 또는 읽기 제한 파일 {}건 제외", unread));
    }
    (files, verified, unverified)
}

pub fn collect_coding_signals(
    guard: &ScopeGuard,
    code_files: &[CodeFileContent],
    input: &CodingInput<'_>,
) -> CodingOutput {
    if !guard.allows_coding_signal() {
        return CodingOutput {
            signals: Vec::new(),
            candidates: Vec::new(),
            verified_scope: Vec::new(),
            unverified_scope: Vec::new(),
        };
    }

    let mut signals = Vec::with_capacity(5);
    let mut candidates = Vec::new();
    let mut verified_scope = Vec::new();
    let mut unverified_scope = Vec::new();

    let (sig_outcomes, mut cand_outcomes, out_verified, out_unverified) = check_run_outcomes(input);
    signals.push(sig_outcomes);
    candidates.append(&mut cand_outcomes);
    verified_scope.extend(out_verified);
    unverified_scope.extend(out_unverified);

    let (sig_arch, mut cand_arch) =
        check_architecture_boundaries(code_files, guard.limits().oversized_file_lines);
    signals.push(sig_arch);
    candidates.append(&mut cand_arch);

    let (sig_test, mut cand_test) = check_test_hygiene(
        code_files,
        input.improvement_input,
        guard.limits().slow_test_seconds,
    );
    signals.push(sig_test);
    candidates.append(&mut cand_test);

    let (sig_reg, mut cand_reg) =
        check_build_test_regressions(input.run_outcomes, input.improvement_input);
    signals.push(sig_reg);
    candidates.append(&mut cand_reg);

    let (sig_dead, mut cand_dead) = check_dead_or_unwired_surfaces(code_files);
    signals.push(sig_dead);
    candidates.append(&mut cand_dead);

    if !guard.code_scope_globs().is_empty() {
        unverified_scope
            .push("codeScopeGlobs 제한으로 범위 밖 모듈의 참조 여부는 미확인".to_string());
    }

    CodingOutput {
        signals,
        candidates,
        verified_scope,
        unverified_scope,
    }
}

fn check_run_outcomes(
    input: &CodingInput<'_>,
) -> (SignalOutcome, Vec<RawCandidate>, Vec<String>, Vec<String>) {
    let mut verified = Vec::new();
    let mut unverified = Vec::new();
    let mut failed_runs = 0usize;
    let mut rule_violations = 0usize;
    let mut unreviewed_merges = 0usize;
    let mut board_total = 0usize;
    let mut error_groups: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();

    if let Some(board_raw) = input.board_json {
        match classify::parse_board(board_raw) {
            Ok(board) => {
                board_total = board.runs.len();
                for (key, run) in &board.runs {
                    let run_id = key.split_once('/').map_or(key.as_str(), |(_, r)| r);
                    let events = input.run_events_jsonl.get(key).map(|pages| {
                        let named: Vec<(String, String)> = pages
                            .iter()
                            .enumerate()
                            .map(|(i, text)| (format!("events-{i}.jsonl"), text.clone()))
                            .collect();
                        classify::parse_events(&named, 0, run_id)
                    });
                    let mut input_problem = None;
                    let observed_fail = match input.run_summaries_json.get(key) {
                        Some(raw) => match serde_json::from_str::<serde_json::Value>(raw) {
                            Ok(val) => match classify::read_summary(&val, run_id) {
                                Ok(SummaryEvidence::ObservedFail(f)) => f,
                                Ok(SummaryEvidence::Mispaired(p)) => {
                                    input_problem.get_or_insert(p);
                                    false
                                }
                                Err(e) => {
                                    input_problem.get_or_insert(e);
                                    false
                                }
                            },
                            Err(e) => {
                                input_problem.get_or_insert(e.to_string());
                                false
                            }
                        },
                        None => false,
                    };
                    let host_only = match input.run_costs_json.get(key) {
                        Some(raw) => match classify::parse_cost(raw, run_id) {
                            Ok(CostEvidence::HostOnly(h)) => Some(h),
                            Ok(CostEvidence::Empty) => None,
                            Ok(CostEvidence::Mispaired(p)) => {
                                input_problem.get_or_insert(p);
                                None
                            }
                            Err(e) => {
                                input_problem.get_or_insert(e);
                                None
                            }
                        },
                        None => None,
                    };
                    let outcome = classify_board_run(
                        run,
                        board.merged.get(key).copied().unwrap_or(false),
                        events.as_ref(),
                        observed_fail,
                        host_only,
                        input_problem,
                    );
                    match outcome.class {
                        Class::RuleViolation => {
                            rule_violations += 1;
                            failed_runs += 1;
                            error_groups
                                .entry("board_rule_violation".to_string())
                                .or_default()
                                .push(EvidenceRef {
                                    kind: EvidenceKind::RunId,
                                    reference: key.clone(),
                                    detail: Some(outcome.detail),
                                });
                        }
                        Class::UnreviewedMerge => {
                            unreviewed_merges += 1;
                            error_groups
                                .entry("board_unreviewed_merge".to_string())
                                .or_default()
                                .push(EvidenceRef {
                                    kind: EvidenceKind::RunId,
                                    reference: key.clone(),
                                    detail: Some(outcome.detail),
                                });
                        }
                        Class::Aborted => {
                            failed_runs += 1;
                            error_groups
                                .entry("board_aborted".to_string())
                                .or_default()
                                .push(EvidenceRef {
                                    kind: EvidenceKind::RunId,
                                    reference: key.clone(),
                                    detail: Some("aborted".to_string()),
                                });
                        }
                        Class::Incomplete | Class::InProgress | Class::Completed => {}
                    }
                }
                verified.push(format!("run-outcomes board {}건 분류", board_total));
            }
            Err(_) => {
                unverified.push("board JSON 해석 실패로 board 분류 건너뜀".to_string());
            }
        }
    }

    let mut improvement_findings = 0usize;
    let mut improvement_gaps = 0usize;
    if let Some(imp) = input.improvement_input {
        match improvement::build_report(imp) {
            Ok(report) => {
                improvement_findings = report.findings.len();
                improvement_gaps = report.gaps.len();
                for finding in &report.findings {
                    error_groups
                        .entry(format!(
                            "improvement_{}_{}",
                            finding.check, finding.reason_code
                        ))
                        .or_default()
                        .push(EvidenceRef {
                            kind: EvidenceKind::RunId,
                            reference: format!("{}:{}", finding.check, finding.target),
                            detail: Some(finding.reason_code.clone()),
                        });
                }
                verified.push(format!(
                    "run-outcomes improvement 보고서 측정 {}건 확인",
                    report.measurements.len()
                ));
                if improvement_gaps > 0 {
                    unverified.push(format!(
                        "run-outcomes improvement 관측 누락 {improvement_gaps}건"
                    ));
                }
            }
            Err(err) => {
                unverified.push(format!("improvement 입력 검증 실패: {err}"));
            }
        }
    }

    for entry in input.run_outcomes {
        let status = entry.status.to_ascii_lowercase();
        let is_fail = matches!(status.as_str(), "failed" | "error" | "aborted" | "timeout");
        if is_fail {
            failed_runs += 1;
            let sig = entry
                .error_signature
                .as_deref()
                .map(normalize_error_signature)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| status.clone());
            error_groups.entry(sig).or_default().push(EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: entry.run_id.clone(),
                detail: Some(format!("status={status}, retries={}", entry.retries)),
            });
        }
    }

    if !input.run_outcomes.is_empty() {
        verified.push(format!("실행 결과 {}건 분석", input.run_outcomes.len()));
    } else if input.board_json.is_none() && input.improvement_input.is_none() {
        unverified.push("run-outcomes 입력 미제공".to_string());
    }

    let mut top_sig: Option<(String, Vec<EvidenceRef>)> = None;
    for (sig, refs) in error_groups {
        let distinct_runs: BTreeSet<&str> = refs.iter().map(|r| r.reference.as_str()).collect();
        if distinct_runs.len() >= 2
            && top_sig
                .as_ref()
                .is_none_or(|(_, best)| distinct_runs.len() > best.len())
        {
            top_sig = Some((sig, refs));
        }
    }

    let mut candidates = Vec::new();
    if let Some((sig, refs)) = top_sig {
        let count = refs
            .iter()
            .map(|r| r.reference.as_str())
            .collect::<BTreeSet<_>>()
            .len();
        candidates.push(RawCandidate {
            id: format!("coding-run-outcomes-{}", slugify(&sig)),
            signal_key: SIGNAL_RUN_OUTCOMES.to_string(),
            scope: CandidateScope::Coding,
            title: format!("반복 실행 실패 시그니처 '{sig}' 원인 정리"),
            action_kind: "delegate-af".to_string(),
            impact: if count >= 3 || rule_violations > 0 {
                ImpactLevel::High
            } else {
                ImpactLevel::Medium
            },
            recurrence_count: count,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Medium,
            evidence: refs.into_iter().take(6).collect(),
            summary: format!(
                "서로 다른 실행 {count}건에서 동일한 오류 패턴({sig})이 반복되었습니다."
            ),
            verification: "관련 실패 실행의 재현 시험을 추가하고 재발 여부를 확인합니다."
                .to_string(),
            rollback: "delegate-af 변경 PR을 되돌리면 기존 동작으로 복귀합니다.".to_string(),
            refutation_note: "고유 실행 ID 기준으로 2건 이상 재현을 확인했습니다.".to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("boardRuns".to_string(), board_total as f64);
    metrics.insert("failedRuns".to_string(), failed_runs as f64);
    metrics.insert("ruleViolations".to_string(), rule_violations as f64);
    metrics.insert("unreviewedMerges".to_string(), unreviewed_merges as f64);
    metrics.insert(
        "improvementFindings".to_string(),
        improvement_findings as f64,
    );
    metrics.insert("improvementGaps".to_string(), improvement_gaps as f64);

    let signal = SignalOutcome {
        key: SIGNAL_RUN_OUTCOMES.to_string(),
        family: SignalFamily::Coding,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: failed_runs + unreviewed_merges + improvement_findings,
        metrics,
        summary_ko: format!(
            "실패 실행 {failed_runs}건, 규칙 위반 {rule_violations}건, 미검증 병합 {unreviewed_merges}건 확인"
        ),
    };
    (signal, candidates, verified, unverified)
}

fn classify_board_run(
    run: &BoardRun,
    merged: bool,
    events: Option<&classify::Events>,
    observed_fail: bool,
    host_only: Option<bool>,
    input_problem: Option<String>,
) -> classify::Outcome {
    let inputs = Inputs {
        merged,
        events,
        observed_fail,
        host_only,
        input_problem,
    };
    classify::classify(run, &inputs)
}

fn check_architecture_boundaries(
    code_files: &[CodeFileContent],
    oversized_threshold: usize,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut oversized_refs = Vec::new();
    let mut hotspot_refs = Vec::new();
    let mut hotspot_count = 0usize;

    for file in code_files {
        let line_count = file.text.lines().count();
        if line_count > oversized_threshold {
            oversized_refs.push(EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: format!("{}:1", file.rel_path),
                detail: Some(format!(
                    "{line_count} lines (threshold {oversized_threshold})"
                )),
            });
        }
        let mut first_hotspot_line = None;
        let mut file_hotspots = 0usize;
        for (idx, line) in file.text.lines().enumerate() {
            if is_arch_suppression_line(line) {
                file_hotspots += 1;
                if first_hotspot_line.is_none() {
                    first_hotspot_line = Some(idx + 1);
                }
            }
        }
        if let Some(line_no) = first_hotspot_line {
            hotspot_count += file_hotspots;
            hotspot_refs.push(EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: format!("{}:{line_no}", file.rel_path),
                detail: Some(format!("suppression/unsafe markers: {file_hotspots}")),
            });
        }
    }

    let mut candidates = Vec::new();
    if !oversized_refs.is_empty() {
        let count = oversized_refs.len();
        candidates.push(RawCandidate {
            id: "coding-arch-oversized-files".to_string(),
            signal_key: SIGNAL_ARCHITECTURE_BOUNDARIES.to_string(),
            scope: CandidateScope::Coding,
            title: "Theo #1: 과대 단일 파일 경계 분리 후보".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: if count >= 2 {
                ImpactLevel::High
            } else {
                ImpactLevel::Medium
            },
            recurrence_count: count,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::High,
            evidence: oversized_refs.into_iter().take(6).collect(),
            summary: format!("{oversized_threshold}줄을 초과한 파일 {count}건을 확인했습니다."),
            verification:
                "책임 경계를 분리한 뒤 기존 단위·통합 시험이 동일하게 통과하는지 확인합니다."
                    .to_string(),
            rollback: "모듈 분리 PR을 되돌려 단일 파일 상태로 복구할 수 있습니다.".to_string(),
            refutation_note: "코드 허용 범위 내 실제 줄 수를 전수 계수했습니다.".to_string(),
        });
    } else if !hotspot_refs.is_empty() {
        candidates.push(RawCandidate {
            id: "coding-arch-suppression-hotspots".to_string(),
            signal_key: SIGNAL_ARCHITECTURE_BOUNDARIES.to_string(),
            scope: CandidateScope::Coding,
            title: "린트 억제·안전성 우회 핫스팟 제거 후보".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: ImpactLevel::Medium,
            recurrence_count: hotspot_count,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Medium,
            evidence: hotspot_refs.into_iter().take(6).collect(),
            summary: format!("억제·우회 지시자 {hotspot_count}건을 확인했습니다."),
            verification: "억제 지시자를 제거하고 lint 및 정적 검사를 통과시킵니다.".to_string(),
            rollback: "변경 PR을 되돌려 원복할 수 있습니다.".to_string(),
            refutation_note: "실제 파일 줄 번호에서 억제 지시자를 확인했습니다.".to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert(
        "oversizedFileCount".to_string(),
        candidates
            .iter()
            .filter(|c| c.id == "coding-arch-oversized-files")
            .map(|c| c.recurrence_count as f64)
            .sum::<f64>(),
    );
    metrics.insert("suppressionHotspotCount".to_string(), hotspot_count as f64);

    let total_findings = metrics.values().copied().sum::<f64>() as usize;
    let signal = SignalOutcome {
        key: SIGNAL_ARCHITECTURE_BOUNDARIES.to_string(),
        family: SignalFamily::Coding,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total_findings,
        metrics,
        summary_ko: format!("과대 파일·억제 핫스팟 신호 {total_findings}건 확인"),
    };
    (signal, candidates)
}

fn check_test_hygiene(
    code_files: &[CodeFileContent],
    improvement_input: Option<&ImprovementInput>,
    slow_test_seconds: f64,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut low_value_refs = Vec::new();
    let mut slow_refs = Vec::new();

    for file in code_files {
        let is_test_file = is_test_path(&file.rel_path)
            || file.text.contains("#[test]")
            || file.text.contains("#[cfg(test)]");
        if !is_test_file {
            continue;
        }
        for (idx, line) in file.text.lines().enumerate() {
            let trimmed = line.trim();
            if is_tautological_test_line(trimmed) {
                low_value_refs.push(EvidenceRef {
                    kind: EvidenceKind::FileLine,
                    reference: format!("{}:{}", file.rel_path, idx + 1),
                    detail: Some("동어반복 또는 스킵 테스트 패턴".to_string()),
                });
            }
        }
    }

    if let Some(imp) = improvement_input {
        for sample in &imp.samples {
            if let ImprovementSample::Tests(test_sample) = sample
                && test_sample.seconds >= slow_test_seconds
            {
                slow_refs.push(EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: test_sample.run_id.clone(),
                    detail: Some(format!(
                        "{:.2}s >= {:.2}s",
                        test_sample.seconds, slow_test_seconds
                    )),
                });
            }
        }
    }

    let mut evidence = Vec::new();
    evidence.extend(low_value_refs.iter().take(4).cloned());
    evidence.extend(slow_refs.iter().take(2).cloned());
    let total = low_value_refs.len() + slow_refs.len();

    let mut candidates = Vec::new();
    if total > 0 {
        candidates.push(RawCandidate {
            id: "coding-test-hygiene".to_string(),
            signal_key: SIGNAL_TEST_HYGIENE.to_string(),
            scope: CandidateScope::Coding,
            title: "Theo #9: 저가치·지연 테스트 정리 후보".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: if !slow_refs.is_empty() || low_value_refs.len() >= 3 {
                ImpactLevel::Medium
            } else {
                ImpactLevel::Low
            },
            recurrence_count: total,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Low,
            evidence,
            summary: format!(
                "저가치·스킵 테스트 패턴 {}건, 느린 테스트 실행 {}건 확인",
                low_value_refs.len(),
                slow_refs.len()
            ),
            verification:
                "동작 검증 테스트로 교체하거나 지연 원인을 프로파일링 후 전후 시간을 비교합니다."
                    .to_string(),
            rollback: "테스트 변경 PR을 되돌려 기존 스위트로 복구합니다.".to_string(),
            refutation_note: "테스트 파일 실제 줄 번호와 측정 실행 시간을 확인했습니다."
                .to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert(
        "lowValuePatternCount".to_string(),
        low_value_refs.len() as f64,
    );
    metrics.insert("slowTestRunCount".to_string(), slow_refs.len() as f64);

    let signal = SignalOutcome {
        key: SIGNAL_TEST_HYGIENE.to_string(),
        family: SignalFamily::Coding,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total,
        metrics,
        summary_ko: format!(
            "저가치 테스트 패턴 {}건, 느린 테스트 {}건 확인",
            low_value_refs.len(),
            slow_refs.len()
        ),
    };
    (signal, candidates)
}

fn check_build_test_regressions(
    run_outcomes: &[RunOutcomeEntry],
    improvement_input: Option<&ImprovementInput>,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut grouped: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();

    for entry in run_outcomes {
        let status = entry.status.to_ascii_lowercase();
        let cat = entry.category.to_ascii_lowercase();
        let is_fail = matches!(status.as_str(), "failed" | "error" | "timeout");
        let is_ci_or_test = matches!(cat.as_str(), "ci" | "test" | "build")
            || entry.error_signature.as_deref().is_some_and(|sig| {
                let l = sig.to_ascii_lowercase();
                l.contains("test")
                    || l.contains("build")
                    || l.contains("ci")
                    || l.contains("compile")
            });
        if is_fail && is_ci_or_test {
            let key = entry
                .error_signature
                .as_deref()
                .map(normalize_error_signature)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{cat}_failure"));
            grouped.entry(key).or_default().push(EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: entry.run_id.clone(),
                detail: Some(format!("category={cat}, status={status}")),
            });
        }
    }

    if let Some(imp) = improvement_input {
        for sample in &imp.samples {
            match sample {
                ImprovementSample::Tests(t) if t.failed > 0 || t.exit_code != 0 => {
                    grouped
                        .entry(format!("test_regression_{}", slugify(&t.target)))
                        .or_default()
                        .push(EvidenceRef {
                            kind: EvidenceKind::RunId,
                            reference: t.run_id.clone(),
                            detail: Some(format!("failed={}, exitCode={}", t.failed, t.exit_code)),
                        });
                }
                ImprovementSample::Ci(c) if !c.success => {
                    grouped
                        .entry(format!("ci_regression_{}", slugify(&c.job_id)))
                        .or_default()
                        .push(EvidenceRef {
                            kind: EvidenceKind::RunId,
                            reference: c.run_id.clone(),
                            detail: Some(format!("job={}", c.job_id)),
                        });
                }
                _ => {}
            }
        }
    }

    let mut total_regressions = 0usize;
    let mut best: Option<(String, Vec<EvidenceRef>)> = None;
    for (key, refs) in grouped {
        let unique: BTreeSet<&str> = refs.iter().map(|r| r.reference.as_str()).collect();
        total_regressions += unique.len();
        if unique.len() >= 2 && best.as_ref().is_none_or(|(_, b)| unique.len() > b.len()) {
            best = Some((key, refs));
        }
    }

    let mut candidates = Vec::new();
    if let Some((sig, refs)) = best {
        let distinct_count = refs
            .iter()
            .map(|r| r.reference.as_str())
            .collect::<BTreeSet<_>>()
            .len();
        candidates.push(RawCandidate {
            id: format!("coding-regression-{}", slugify(&sig)),
            signal_key: SIGNAL_BUILD_TEST_REGRESSIONS.to_string(),
            scope: CandidateScope::Coding,
            title: format!("빌드·시험 회귀 '{sig}' 안정화"),
            action_kind: "delegate-af".to_string(),
            impact: ImpactLevel::High,
            recurrence_count: distinct_count,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Medium,
            evidence: refs.into_iter().take(6).collect(),
            summary: format!(
                "빌드·CI·시험 실패 패턴({sig})이 {distinct_count}건의 고유 실행에서 재현되었습니다."
            ),
            verification: "동일 조건 재실행으로 회귀 재발 0건을 확인합니다.".to_string(),
            rollback: "회귀 수정 PR을 되돌려 이전 커밋 상태로 복구합니다.".to_string(),
            refutation_note: "고유 실행 ID 기준으로 실패 기록을 교차 집계했습니다.".to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("regressionRunCount".to_string(), total_regressions as f64);

    let signal = SignalOutcome {
        key: SIGNAL_BUILD_TEST_REGRESSIONS.to_string(),
        family: SignalFamily::Coding,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total_regressions,
        metrics,
        summary_ko: format!("빌드·시험 회귀 신호 {total_regressions}건 확인"),
    };
    (signal, candidates)
}

fn check_dead_or_unwired_surfaces(
    code_files: &[CodeFileContent],
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut unreferenced_refs = Vec::new();
    let mut module_count = 0usize;
    let mut helper_count = 0usize;

    for (idx, file) in code_files.iter().enumerate() {
        if is_entrypoint_or_test(&file.rel_path) {
            continue;
        }
        let Some(stem) = Path::new(&file.rel_path)
            .file_stem()
            .and_then(|s| s.to_str())
        else {
            continue;
        };
        if stem.len() < 3 {
            continue;
        }
        let referenced_elsewhere = code_files
            .iter()
            .enumerate()
            .any(|(other_idx, other)| other_idx != idx && mentions_identifier(&other.text, stem));
        if !referenced_elsewhere && code_files.len() >= 2 {
            module_count += 1;
            unreferenced_refs.push(EvidenceRef {
                kind: EvidenceKind::FileLine,
                reference: format!("{}:1", file.rel_path),
                detail: Some(format!("허용 범위 내 미참조 모듈 '{stem}'")),
            });
        }
    }

    for file in code_files {
        if is_test_path(&file.rel_path) {
            continue;
        }
        for (line_idx, line) in file.text.lines().enumerate() {
            if let Some(fn_name) = extract_private_helper_name(line) {
                if fn_name.len() < 4
                    || matches!(
                        fn_name.as_str(),
                        "main" | "new" | "default" | "drop" | "fmt"
                    )
                {
                    continue;
                }
                let occurrences = count_identifier_occurrences(&file.text, &fn_name);
                let cross_file = code_files.iter().any(|other| {
                    other.rel_path != file.rel_path && mentions_identifier(&other.text, &fn_name)
                });
                if occurrences <= 1 && !cross_file {
                    helper_count += 1;
                    unreferenced_refs.push(EvidenceRef {
                        kind: EvidenceKind::FileLine,
                        reference: format!("{}:{}", file.rel_path, line_idx + 1),
                        detail: Some(format!("미참조 비공개 함수 '{fn_name}'")),
                    });
                }
            }
        }
    }

    let total = module_count + helper_count;
    let mut candidates = Vec::new();
    if total > 0 {
        candidates.push(RawCandidate {
            id: "coding-dead-unwired-surfaces".to_string(),
            signal_key: SIGNAL_DEAD_OR_UNWIRED_SURFACES.to_string(),
            scope: CandidateScope::Coding,
            title: "허용 범위 내 미참조 모듈·도우미 정리 후보".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: ImpactLevel::Medium,
            recurrence_count: total,
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: unreferenced_refs.into_iter().take(6).collect(),
            summary: format!(
                "미참조 모듈 {module_count}건, 미참조 비공개 함수 {helper_count}건 확인"
            ),
            verification:
                "범위 밖 호출부까지 검색해 실제 사용처 0건을 확인한 뒤 삭제·배선 여부를 결정합니다."
                    .to_string(),
            rollback: "제거 PR을 되돌려 복원합니다.".to_string(),
            refutation_note: "허용된 코드 파일 집합 안에서 식별자 참조 횟수를 확인했습니다."
                .to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("unreferencedModuleCount".to_string(), module_count as f64);
    metrics.insert("unreferencedHelperCount".to_string(), helper_count as f64);

    let signal = SignalOutcome {
        key: SIGNAL_DEAD_OR_UNWIRED_SURFACES.to_string(),
        family: SignalFamily::Coding,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total,
        metrics,
        summary_ko: format!("미참조 모듈 {module_count}건, 비공개 함수 {helper_count}건 확인"),
    };
    (signal, candidates)
}

pub fn normalize_error_signature(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let mut out = String::with_capacity(trimmed.len().min(64));
    for ch in trimmed.chars().take(64) {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == ':' {
            out.push(ch);
        } else if ch.is_whitespace() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

pub fn slugify(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars().take(40) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "item".to_string()
    } else {
        trimmed
    }
}

fn is_arch_suppression_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with("#[allow(")
        || trimmed.starts_with("#[ignore")
        || trimmed.contains("eslint-disable")
        || trimmed.contains("@ts-ignore")
        || trimmed.contains("@ts-nocheck")
    {
        return true;
    }
    trimmed.starts_with("unsafe ") || trimmed.contains(" unsafe {")
}

fn is_test_path(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    lower.contains("/tests/")
        || lower.starts_with("tests/")
        || lower.contains("_test.")
        || lower.contains(".test.")
        || lower.contains(".spec.")
}

fn is_entrypoint_or_test(rel_path: &str) -> bool {
    if is_test_path(rel_path) {
        return true;
    }
    let file_name = Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        file_name.as_str(),
        "main.rs"
            | "lib.rs"
            | "mod.rs"
            | "index.ts"
            | "index.tsx"
            | "index.js"
            | "index.jsx"
            | "__init__.py"
            | "main.py"
            | "main.go"
    )
}

fn is_tautological_test_line(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("assert!(true)")
        || compact.contains("assert_eq!(true,true)")
        || compact.contains("assert_eq!(1,1)")
        || compact.contains("expect(true).toBe(true)")
        || compact.contains("expect(1).toBe(1)")
        || compact == "#[ignore]"
        || compact.starts_with("#[ignore=")
}

fn extract_private_helper_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("fn ") {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && rest[name.len()..].starts_with('(') {
            return Some(name);
        }
    }
    if let Some(rest) = trimmed.strip_prefix("function ") {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && rest[name.len()..].starts_with('(') {
            return Some(name);
        }
    }
    None
}

pub fn mentions_identifier(text: &str, ident: &str) -> bool {
    count_identifier_occurrences(text, ident) > 0
}

pub fn count_identifier_occurrences(text: &str, ident: &str) -> usize {
    if ident.is_empty() {
        return 0;
    }
    let bytes = text.as_bytes();
    let needle = ident.as_bytes();
    let mut count = 0usize;
    let mut pos = 0usize;
    while pos + needle.len() <= bytes.len() {
        if let Some(found) = bytes[pos..].windows(needle.len()).position(|w| w == needle) {
            let start = pos + found;
            let end = start + needle.len();
            let before_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
            let after_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
            if before_ok && after_ok {
                count += 1;
            }
            pos = end;
        } else {
            break;
        }
    }
    count
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn filter_artifact_files(guard: &ScopeGuard) -> Vec<ScopeFile> {
    guard
        .walk_code_and_artifacts()
        .files
        .into_iter()
        .filter(|f| {
            crate::improvement_collectors::scope_guard::has_extension(
                &f.rel_path,
                crate::improvement_collectors::scope_guard::ARTIFACT_EXTENSIONS,
            )
        })
        .collect()
}
