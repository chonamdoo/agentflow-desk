use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use af_protocol::{ImprovementInput, ImprovementReport, ImprovementSample};

use crate::improvement_collectors::coding_helpers::{
    binds_to_scoped_code_path, check_dead_or_unwired_surfaces, dedup_evidence_by_reference,
    is_arch_suppression_line, is_ci_or_test_signature, is_non_blank_id, is_tautological_test_line,
    is_test_path,
};
pub use crate::improvement_collectors::coding_helpers::{
    filter_artifact_files, normalize_error_signature, slugify,
};
use crate::improvement_collectors::scope_guard::{ByteBudget, ScopeGuard};
use crate::improvement_collectors::{
    CandidateScope, EffortLevel, EvidenceKind, EvidenceRef, EvidenceStrength, ImpactLevel,
    ImprovementScope, RawCandidate, RunOutcomeEntry, SignalFamily, SignalOutcome, SignalStatus,
};
use crate::run_outcomes::classify::{self, BoardRun, Class, CostEvidence, Inputs, SummaryEvidence};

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
    pub observed_run_ids: BTreeSet<String>,
}

pub struct CodeFileContent {
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub text: String,
}

pub struct CodingInput<'a> {
    pub run_outcomes: &'a [RunOutcomeEntry],
    pub board_json: Option<&'a str>,
    pub run_summaries_json: &'a BTreeMap<String, String>,
    pub run_events_jsonl: &'a BTreeMap<String, Vec<String>>,
    pub run_costs_json: &'a BTreeMap<String, String>,
    pub validated_improvement: Option<(&'a ImprovementInput, &'a ImprovementReport)>,
}

pub fn load_scoped_code_files(
    guard: &ScopeGuard,
    budget: &mut ByteBudget,
    line_count_cache: &mut BTreeMap<PathBuf, usize>,
) -> (Vec<CodeFileContent>, Vec<String>, Vec<String>) {
    if !guard.allows_coding_signal() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let walk = guard.walk_code_files();
    let mut files = Vec::new();
    let mut unread = 0usize;
    for file in &walk.files {
        match guard.read_bounded_utf8(file, budget) {
            Some(text) => {
                line_count_cache.insert(file.abs_path.clone(), text.lines().count().max(1));
                files.push(CodeFileContent {
                    rel_path: file.rel_path.clone(),
                    abs_path: file.abs_path.clone(),
                    text,
                });
            }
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
        unverified.push("파일 수·엔트리 수 또는 깊이 한도로 일부 코드 파일 미확인".to_string());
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
            observed_run_ids: BTreeSet::new(),
        };
    }

    let scoped_paths: BTreeSet<&str> = code_files.iter().map(|f| f.rel_path.as_str()).collect();
    let mut signals = Vec::with_capacity(5);
    let mut candidates = Vec::new();
    let mut verified_scope = Vec::new();
    let mut unverified_scope = Vec::new();
    let mut observed_run_ids = BTreeSet::new();

    let (sig_outcomes, mut cand_outcomes, out_verified, out_unverified) =
        check_run_outcomes(guard, &scoped_paths, input, &mut observed_run_ids);
    signals.push(sig_outcomes);
    candidates.append(&mut cand_outcomes);
    verified_scope.extend(out_verified);
    unverified_scope.extend(out_unverified);

    let (sig_arch, mut cand_arch) =
        check_architecture_boundaries(code_files, guard.limits().oversized_file_lines);
    signals.push(sig_arch);
    candidates.append(&mut cand_arch);

    let (sig_test, mut cand_test, test_unverified) = check_test_hygiene(
        guard,
        &scoped_paths,
        code_files,
        input.validated_improvement.map(|(imp, _)| imp),
        guard.limits().slow_test_seconds,
        &mut observed_run_ids,
    );
    signals.push(sig_test);
    candidates.append(&mut cand_test);
    unverified_scope.extend(test_unverified);

    let (sig_reg, mut cand_reg, reg_unverified) = check_build_test_regressions(
        guard,
        &scoped_paths,
        input.run_outcomes,
        input.validated_improvement.map(|(imp, _)| imp),
        &mut observed_run_ids,
    );
    signals.push(sig_reg);
    candidates.append(&mut cand_reg);
    unverified_scope.extend(reg_unverified);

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
        observed_run_ids,
    }
}

fn check_run_outcomes(
    guard: &ScopeGuard,
    scoped_paths: &BTreeSet<&str>,
    input: &CodingInput<'_>,
    observed_run_ids: &mut BTreeSet<String>,
) -> (SignalOutcome, Vec<RawCandidate>, Vec<String>, Vec<String>) {
    let mut verified = Vec::new();
    let mut unverified = Vec::new();
    let is_mixed = guard.scope() == ImprovementScope::Mixed;
    let has_run_inputs = input.board_json.is_some()
        || input.validated_improvement.is_some()
        || !input.run_outcomes.is_empty();

    let mut failed_runs = 0usize;
    let mut rule_violations = 0usize;
    let mut unreviewed_merges = 0usize;
    let mut board_total = 0usize;
    let mut improvement_findings = 0usize;
    let mut improvement_gaps = 0usize;
    let mut skipped_unbound = 0usize;
    let mut error_groups: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();

    if let Some(board_raw) = input.board_json {
        match classify::parse_board(board_raw) {
            Ok(board) => {
                if is_mixed {
                    skipped_unbound += board.runs.len();
                } else {
                    board_total = board.runs.len();
                    for (key, run) in &board.runs {
                        if !is_non_blank_id(key) {
                            continue;
                        }
                        observed_run_ids.insert(key.clone());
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
            }
            Err(_) => {
                unverified.push("board JSON 해석 실패로 board 분류 건너뜀".to_string());
            }
        }
    }

    if let Some((_imp, report)) = input.validated_improvement {
        improvement_gaps = report.gaps.len();
        let mut accepted_findings = 0usize;
        for finding in &report.findings {
            let ref_id = format!("{}:{}", finding.check, finding.target);
            if !is_non_blank_id(&finding.check) || !is_non_blank_id(&finding.target) {
                continue;
            }
            if is_mixed && !binds_to_scoped_code_path(guard, scoped_paths, &[&finding.target]) {
                skipped_unbound += 1;
                continue;
            }
            accepted_findings += 1;
            observed_run_ids.insert(ref_id.clone());
            error_groups
                .entry(format!(
                    "improvement_{}_{}",
                    finding.check, finding.reason_code
                ))
                .or_default()
                .push(EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: ref_id,
                    detail: Some(finding.reason_code.clone()),
                });
        }
        improvement_findings = accepted_findings;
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

    let mut analyzed_outcomes = 0usize;
    for entry in input.run_outcomes {
        if !is_non_blank_id(&entry.run_id) {
            continue;
        }
        let sig_text = entry.error_signature.as_deref().unwrap_or("");
        if is_mixed && !binds_to_scoped_code_path(guard, scoped_paths, &[sig_text, &entry.category])
        {
            skipped_unbound += 1;
            continue;
        }
        analyzed_outcomes += 1;
        observed_run_ids.insert(entry.run_id.clone());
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

    if skipped_unbound > 0 {
        unverified.push(format!(
            "codeScopeGlobs에 경로를 묶을 수 없는 run_outcomes 기록 {skipped_unbound}건 제외"
        ));
    }

    if is_mixed
        && has_run_inputs
        && board_total == 0
        && improvement_findings == 0
        && analyzed_outcomes == 0
    {
        let mut metrics = BTreeMap::new();
        metrics.insert("skippedUnboundCount".to_string(), skipped_unbound as f64);
        let signal = SignalOutcome {
            key: SIGNAL_RUN_OUTCOMES.to_string(),
            family: SignalFamily::Coding,
            scope: CandidateScope::Coding,
            status: SignalStatus::Skipped,
            reason_code: Some("code_scope_unbound".to_string()),
            finding_count: 0,
            metrics,
            summary_ko: "codeScopeGlobs 경로에 묶을 수 있는 실행 이력이 없어 건너뛰었어요."
                .to_string(),
        };
        return (signal, Vec::new(), verified, unverified);
    }

    if analyzed_outcomes > 0 {
        verified.push(format!("실행 결과 {analyzed_outcomes}건 분석"));
    } else if !has_run_inputs {
        unverified.push("run-outcomes 입력 미제공".to_string());
    }

    let mut top_sig: Option<(String, Vec<EvidenceRef>)> = None;
    for (sig, refs) in error_groups {
        let unique_refs = dedup_evidence_by_reference(refs);
        if unique_refs.len() >= 2
            && top_sig
                .as_ref()
                .is_none_or(|(_, best)| unique_refs.len() > best.len())
        {
            top_sig = Some((sig, unique_refs));
        }
    }

    let mut candidates = Vec::new();
    if let Some((sig, unique_refs)) = top_sig {
        let count = unique_refs.len();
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
            evidence: unique_refs.into_iter().take(6).collect(),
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
    guard: &ScopeGuard,
    scoped_paths: &BTreeSet<&str>,
    code_files: &[CodeFileContent],
    validated_improvement: Option<&ImprovementInput>,
    slow_test_seconds: f64,
    observed_run_ids: &mut BTreeSet<String>,
) -> (SignalOutcome, Vec<RawCandidate>, Vec<String>) {
    let mut low_value_refs = Vec::new();
    let mut slow_refs = Vec::new();
    let mut unverified = Vec::new();
    let mut skipped_unbound = 0usize;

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

    if let Some(imp) = validated_improvement {
        for sample in &imp.samples {
            if let ImprovementSample::Tests(test_sample) = sample {
                if !is_non_blank_id(&test_sample.run_id) {
                    continue;
                }
                if guard.scope() == ImprovementScope::Mixed
                    && !binds_to_scoped_code_path(guard, scoped_paths, &[&test_sample.target])
                {
                    skipped_unbound += 1;
                    continue;
                }
                observed_run_ids.insert(test_sample.run_id.clone());
                if test_sample.seconds >= slow_test_seconds {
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
    }

    if skipped_unbound > 0 {
        unverified.push(format!(
            "codeScopeGlobs에 경로를 묶을 수 없는 느린 테스트 표본 {skipped_unbound}건 제외"
        ));
    }

    let mut evidence = Vec::new();
    evidence.extend(low_value_refs.iter().take(4).cloned());
    evidence.extend(
        dedup_evidence_by_reference(slow_refs.clone())
            .into_iter()
            .take(2),
    );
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
    (signal, candidates, unverified)
}

fn check_build_test_regressions(
    guard: &ScopeGuard,
    scoped_paths: &BTreeSet<&str>,
    run_outcomes: &[RunOutcomeEntry],
    validated_improvement: Option<&ImprovementInput>,
    observed_run_ids: &mut BTreeSet<String>,
) -> (SignalOutcome, Vec<RawCandidate>, Vec<String>) {
    let is_mixed = guard.scope() == ImprovementScope::Mixed;
    let has_inputs = !run_outcomes.is_empty()
        || validated_improvement.is_some_and(|imp| !imp.samples.is_empty());
    let mut unverified = Vec::new();
    let mut skipped_unbound = 0usize;
    let mut accepted_entries = 0usize;
    let mut grouped: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();

    for entry in run_outcomes {
        if !is_non_blank_id(&entry.run_id) {
            continue;
        }
        let sig_text = entry.error_signature.as_deref().unwrap_or("");
        if is_mixed && !binds_to_scoped_code_path(guard, scoped_paths, &[sig_text, &entry.category])
        {
            skipped_unbound += 1;
            continue;
        }
        accepted_entries += 1;
        observed_run_ids.insert(entry.run_id.clone());
        let status = entry.status.to_ascii_lowercase();
        let cat = entry.category.to_ascii_lowercase();
        let is_fail = matches!(status.as_str(), "failed" | "error" | "timeout");
        let is_ci_or_test = matches!(cat.as_str(), "ci" | "test" | "build")
            || entry
                .error_signature
                .as_deref()
                .is_some_and(is_ci_or_test_signature);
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

    if let Some(imp) = validated_improvement {
        for sample in &imp.samples {
            match sample {
                ImprovementSample::Tests(t) if t.failed > 0 || t.exit_code != 0 => {
                    if !is_non_blank_id(&t.run_id) {
                        continue;
                    }
                    if is_mixed && !binds_to_scoped_code_path(guard, scoped_paths, &[&t.target]) {
                        skipped_unbound += 1;
                        continue;
                    }
                    accepted_entries += 1;
                    observed_run_ids.insert(t.run_id.clone());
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
                    if !is_non_blank_id(&c.run_id) {
                        continue;
                    }
                    if is_mixed
                        && !binds_to_scoped_code_path(guard, scoped_paths, &[&c.target, &c.job_id])
                    {
                        skipped_unbound += 1;
                        continue;
                    }
                    accepted_entries += 1;
                    observed_run_ids.insert(c.run_id.clone());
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

    if skipped_unbound > 0 {
        unverified.push(format!(
            "codeScopeGlobs에 경로를 묶을 수 없는 빌드·시험 회귀 기록 {skipped_unbound}건 제외"
        ));
    }

    if is_mixed && has_inputs && accepted_entries == 0 {
        let mut metrics = BTreeMap::new();
        metrics.insert("skippedUnboundCount".to_string(), skipped_unbound as f64);
        let signal = SignalOutcome {
            key: SIGNAL_BUILD_TEST_REGRESSIONS.to_string(),
            family: SignalFamily::Coding,
            scope: CandidateScope::Coding,
            status: SignalStatus::Skipped,
            reason_code: Some("code_scope_unbound".to_string()),
            finding_count: 0,
            metrics,
            summary_ko: "codeScopeGlobs 경로에 묶을 수 있는 회귀 이력이 없어 건너뛰었어요."
                .to_string(),
        };
        return (signal, Vec::new(), unverified);
    }

    let mut total_regressions = 0usize;
    let mut best: Option<(String, Vec<EvidenceRef>)> = None;
    for (key, refs) in grouped {
        let unique_refs = dedup_evidence_by_reference(refs);
        total_regressions += unique_refs.len();
        if unique_refs.len() >= 2
            && best
                .as_ref()
                .is_none_or(|(_, b)| unique_refs.len() > b.len())
        {
            best = Some((key, unique_refs));
        }
    }

    let mut candidates = Vec::new();
    if let Some((sig, unique_refs)) = best {
        let distinct_count = unique_refs.len();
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
            evidence: unique_refs.into_iter().take(6).collect(),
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
    (signal, candidates, unverified)
}
