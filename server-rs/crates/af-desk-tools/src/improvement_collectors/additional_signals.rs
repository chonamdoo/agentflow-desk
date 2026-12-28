use std::collections::{BTreeMap, BTreeSet};

use af_protocol::{ImprovementInput, ImprovementSample};

use crate::improvement_collectors::coding_signals::{
    CodeFileContent, filter_artifact_files, normalize_error_signature, slugify,
};
use crate::improvement_collectors::scope_guard::ScopeGuard;
use crate::improvement_collectors::{
    BacklogItemRecord, CandidateScope, EffortLevel, EvidenceKind, EvidenceRef, EvidenceStrength,
    HistorySessionRecord, ImpactLevel, ImprovementScope, RawCandidate, RunOutcomeEntry,
    SignalFamily, SignalOutcome, SignalStatus, UsageEntryRecord,
};
use crate::run_outcomes::usage::{self, UsageOutcome};

pub const SIGNAL_PERFORMANCE: &str = "performance";
pub const SIGNAL_RECURRENCE: &str = "recurrence";
pub const SIGNAL_UNUSED_CODE: &str = "unused_code";
pub const SIGNAL_COST: &str = "cost";
pub const SIGNAL_BACKLOG: &str = "backlog";

const DAY_MS: i64 = 86_400_000;
const RECENT_ACTIVITY_WINDOW_MS: i64 = 7 * DAY_MS;

pub struct AdditionalOutput {
    pub signals: Vec<SignalOutcome>,
    pub candidates: Vec<RawCandidate>,
    pub unverified_scope: Vec<String>,
}

pub struct AdditionalInput<'a> {
    pub code_files: &'a [CodeFileContent],
    pub history_sessions: &'a [HistorySessionRecord],
    pub run_outcomes: &'a [RunOutcomeEntry],
    pub usage_entries: &'a [UsageEntryRecord],
    pub usage_csv: Option<&'a str>,
    pub backlog_items: &'a [BacklogItemRecord],
    pub improvement_input: Option<&'a ImprovementInput>,
    pub as_of_ms: i64,
}

pub fn collect_additional_signals(
    guard: &ScopeGuard,
    input: &AdditionalInput<'_>,
) -> AdditionalOutput {
    let mut signals = Vec::new();
    let mut candidates = Vec::new();
    let mut unverified_scope = Vec::new();

    let (sig_perf, mut cand_perf) = check_performance(guard, input);
    signals.push(sig_perf);
    candidates.append(&mut cand_perf);

    let (sig_rec, mut cand_rec) =
        check_recurrence(guard.scope(), input.history_sessions, input.run_outcomes);
    signals.push(sig_rec);
    candidates.append(&mut cand_rec);

    if guard.allows_coding_signal() {
        let (sig_unused, mut cand_unused, unused_note) = check_unused_code(guard, input.code_files);
        signals.push(sig_unused);
        candidates.append(&mut cand_unused);
        if let Some(note) = unused_note {
            unverified_scope.push(note);
        }
    }

    let (sig_cost, mut cand_cost, cost_note) = check_cost(
        guard.scope(),
        input.usage_entries,
        input.usage_csv,
        input.run_outcomes,
        input.history_sessions,
    );
    signals.push(sig_cost);
    candidates.append(&mut cand_cost);
    if let Some(note) = cost_note {
        unverified_scope.push(note);
    }

    let (sig_backlog, mut cand_backlog) = check_backlog(
        guard.scope(),
        input.backlog_items,
        input.as_of_ms,
        guard.limits().stale_backlog_days,
    );
    signals.push(sig_backlog);
    candidates.append(&mut cand_backlog);

    AdditionalOutput {
        signals,
        candidates,
        unverified_scope,
    }
}

fn check_performance(
    guard: &ScopeGuard,
    input: &AdditionalInput<'_>,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut candidates = Vec::new();
    let mut metrics = BTreeMap::new();

    if !guard.allows_coding_signal() {
        let slow_ms = guard.limits().slow_wait_ms;
        let slow_refs: Vec<EvidenceRef> = input
            .history_sessions
            .iter()
            .filter(|s| s.duration_ms.is_some_and(|d| d >= slow_ms))
            .map(|s| EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: s.session_id.clone(),
                detail: Some(format!("대기 시간 {}ms", s.duration_ms.unwrap_or(0))),
            })
            .collect();
        if !slow_refs.is_empty() {
            let count = slow_refs.len();
            candidates.push(RawCandidate {
                id: "general-slow-wait".to_string(),
                signal_key: SIGNAL_PERFORMANCE.to_string(),
                scope: CandidateScope::General,
                title: "대기 시간이 길어지는 요청을 나눠 보세요".to_string(),
                action_kind: "봇 지침 갱신안".to_string(),
                impact: ImpactLevel::Medium,
                recurrence_count: count,
                evidence_strength: EvidenceStrength::WorthExploring,
                effort: EffortLevel::Low,
                evidence: slow_refs.into_iter().take(6).collect(),
                summary: format!("기준 시간({slow_ms}ms)보다 오래 걸린 기록이 {count}건 있어요."),
                verification: "같은 유형의 요청을 다시 보낼 때 걸리는 시간을 비교합니다."
                    .to_string(),
                rollback: "지침을 원래대로 되돌리면 이전 방식으로 실행됩니다.".to_string(),
                refutation_note: "개별 기록 번호의 실제 대기 시간을 기준치와 대조했습니다."
                    .to_string(),
            });
        }
        metrics.insert(
            "slowWaitCount".to_string(),
            candidates
                .first()
                .map_or(0.0, |c| c.recurrence_count as f64),
        );
        let finding_count = candidates.first().map_or(0, |c| c.recurrence_count);
        let signal = SignalOutcome {
            key: SIGNAL_PERFORMANCE.to_string(),
            family: SignalFamily::Additional,
            scope: CandidateScope::General,
            status: SignalStatus::Ok,
            reason_code: None,
            finding_count,
            metrics,
            summary_ko: if finding_count == 0 {
                "유난히 느린 대기 패턴은 발견되지 않았어요.".to_string()
            } else {
                format!("오래 걸린 대기 기록 {finding_count}건을 확인했어요.")
            },
        };
        return (signal, candidates);
    }

    let mut blocking_refs = Vec::new();
    let mut n_plus_one_refs = Vec::new();
    let mut slow_tool_refs = Vec::new();

    for file in input.code_files {
        let mut in_async = false;
        let mut async_depth = 0isize;
        let mut in_loop = false;
        let mut loop_depth = 0isize;

        for (idx, line) in file.text.lines().enumerate() {
            let trimmed = line.trim();
            let line_no = idx + 1;
            let open_braces = trimmed.chars().filter(|c| *c == '{').count() as isize;
            let close_braces = trimmed.chars().filter(|c| *c == '}').count() as isize;

            if !in_async && (trimmed.contains("async fn ") || trimmed.contains("async function ")) {
                in_async = true;
                async_depth = open_braces - close_braces;
            } else if in_async {
                async_depth += open_braces - close_braces;
                if is_blocking_io_line(trimmed) {
                    blocking_refs.push(EvidenceRef {
                        kind: EvidenceKind::FileLine,
                        reference: format!("{}:{line_no}", file.rel_path),
                        detail: Some("async 함수 내 블로킹 I/O 호출 의심".to_string()),
                    });
                }
                if async_depth <= 0 {
                    in_async = false;
                }
            }

            if !in_loop && is_loop_header(trimmed) {
                in_loop = true;
                loop_depth = open_braces - close_braces;
            } else if in_loop {
                loop_depth += open_braces - close_braces;
                if is_loop_io_hotspot(trimmed) {
                    n_plus_one_refs.push(EvidenceRef {
                        kind: EvidenceKind::FileLine,
                        reference: format!("{}:{line_no}", file.rel_path),
                        detail: Some("루프 내 I/O 또는 쿼리(N+1) 의심".to_string()),
                    });
                }
                if loop_depth <= 0 {
                    in_loop = false;
                }
            }
        }
    }

    if let Some(imp) = input.improvement_input {
        for sample in &imp.samples {
            match sample {
                ImprovementSample::Tools(tool)
                    if tool
                        .duration_ms
                        .is_some_and(|d| d >= guard.limits().slow_tool_ms) =>
                {
                    slow_tool_refs.push(EvidenceRef {
                        kind: EvidenceKind::RunId,
                        reference: format!("{}:{}", tool.turn_id, tool.call_id),
                        detail: Some(format!(
                            "tool={}, durationMs={}",
                            tool.tool,
                            tool.duration_ms.unwrap_or(0)
                        )),
                    });
                }
                ImprovementSample::Compute(c) if c.cpu_busy_ratio.is_some_and(|r| r >= 0.85) => {
                    slow_tool_refs.push(EvidenceRef {
                        kind: EvidenceKind::RunId,
                        reference: c.id.clone(),
                        detail: Some(format!(
                            "cpuBusyRatio={:.2}",
                            c.cpu_busy_ratio.unwrap_or(0.0)
                        )),
                    });
                }
                _ => {}
            }
        }
    }

    let total = blocking_refs.len() + n_plus_one_refs.len() + slow_tool_refs.len();
    if total > 0 {
        let mut evidence = Vec::new();
        evidence.extend(blocking_refs.iter().take(3).cloned());
        evidence.extend(n_plus_one_refs.iter().take(3).cloned());
        evidence.extend(slow_tool_refs.iter().take(2).cloned());
        candidates.push(RawCandidate {
            id: "coding-performance-hotspots".to_string(),
            signal_key: SIGNAL_PERFORMANCE.to_string(),
            scope: CandidateScope::Coding,
            title: "Theo #7: 블로킹 I/O·N+1·고지연 핫스팟 최적화".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: if !n_plus_one_refs.is_empty() || !blocking_refs.is_empty() {
                ImpactLevel::High
            } else {
                ImpactLevel::Medium
            },
            recurrence_count: total,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Medium,
            evidence,
            summary: format!(
                "블로킹 I/O {}건, N+1 의심 {}건, 고지연 표본 {}건 확인",
                blocking_refs.len(),
                n_plus_one_refs.len(),
                slow_tool_refs.len()
            ),
            verification: "동일 입력 조건에서 전후 latency_ms 및 p95_ms를 비교합니다.".to_string(),
            rollback: "최적화 PR을 되돌려 기존 구현으로 복귀합니다.".to_string(),
            refutation_note: "코드 범위 실제 줄 번호와 고지연 측정 표본을 확인했습니다."
                .to_string(),
        });
    }

    metrics.insert("blockingIoCount".to_string(), blocking_refs.len() as f64);
    metrics.insert("nPlusOneCount".to_string(), n_plus_one_refs.len() as f64);
    metrics.insert(
        "slowToolSampleCount".to_string(),
        slow_tool_refs.len() as f64,
    );

    let signal = SignalOutcome {
        key: SIGNAL_PERFORMANCE.to_string(),
        family: SignalFamily::Additional,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total,
        metrics,
        summary_ko: format!(
            "블로킹 I/O {}건, N+1 {}건, 고지연 표본 {}건 확인",
            blocking_refs.len(),
            n_plus_one_refs.len(),
            slow_tool_refs.len()
        ),
    };
    (signal, candidates)
}

fn check_recurrence(
    scope: ImprovementScope,
    history_sessions: &[HistorySessionRecord],
    run_outcomes: &[RunOutcomeEntry],
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut general_runs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut coding_runs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for session in history_sessions {
        let status = session.status.to_ascii_lowercase();
        if !matches!(status.as_str(), "failed" | "stalled" | "aborted" | "error") {
            continue;
        }
        let Some(issue_key) = session
            .issue_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        general_runs
            .entry(normalize_error_signature(issue_key))
            .or_default()
            .insert(session.session_id.clone());
    }

    if scope != ImprovementScope::General {
        for run in run_outcomes {
            let status = run.status.to_ascii_lowercase();
            if !matches!(status.as_str(), "failed" | "error" | "aborted" | "timeout") {
                continue;
            }
            let Some(sig) = run
                .error_signature
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            else {
                continue;
            };
            coding_runs
                .entry(normalize_error_signature(sig))
                .or_default()
                .insert(run.run_id.clone());
        }
    }

    let mut candidates = Vec::new();
    let mut recurring_classes = 0usize;
    let mut max_distinct = 0usize;

    for (key, ids) in &general_runs {
        if ids.len() >= 2 {
            recurring_classes += 1;
            max_distinct = max_distinct.max(ids.len());
            let evidence: Vec<EvidenceRef> = ids
                .iter()
                .take(6)
                .map(|id| EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: id.clone(),
                    detail: Some(format!("반복 문제 '{key}'")),
                })
                .collect();
            candidates.push(RawCandidate {
                id: format!("general-recurrence-{}", slugify(key)),
                signal_key: SIGNAL_RECURRENCE.to_string(),
                scope: CandidateScope::General,
                title: "같은 문제가 서로 다른 작업에서 반복되고 있어요".to_string(),
                action_kind: "교훈 추가".to_string(),
                impact: if ids.len() >= 3 {
                    ImpactLevel::High
                } else {
                    ImpactLevel::Medium
                },
                recurrence_count: ids.len(),
                evidence_strength: EvidenceStrength::Strong,
                effort: EffortLevel::Low,
                evidence,
                summary: format!(
                    "서로 다른 작업 {}건에서 같은 문제가 다시 나타났어요.",
                    ids.len()
                ),
                verification:
                    "같은 유형의 작업을 다시 진행할 때 같은 문제가 줄어드는지 확인합니다."
                        .to_string(),
                rollback: "추가한 교훈 항목만 지우면 원래 상태로 돌아갑니다.".to_string(),
                refutation_note: "같은 실행 안의 재시도는 빼고 서로 다른 작업 번호만 셌습니다."
                    .to_string(),
            });
        }
    }

    for (key, ids) in &coding_runs {
        if ids.len() >= 2 {
            recurring_classes += 1;
            max_distinct = max_distinct.max(ids.len());
            let evidence: Vec<EvidenceRef> = ids
                .iter()
                .take(6)
                .map(|id| EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: id.clone(),
                    detail: Some(format!("반복 오류 '{key}'")),
                })
                .collect();
            candidates.push(RawCandidate {
                id: format!("coding-recurrence-{}", slugify(key)),
                signal_key: SIGNAL_RECURRENCE.to_string(),
                scope: CandidateScope::Coding,
                title: format!("반복 실패 클래스 '{key}' 재발 방지"),
                action_kind: "delegate-af".to_string(),
                impact: if ids.len() >= 3 {
                    ImpactLevel::High
                } else {
                    ImpactLevel::Medium
                },
                recurrence_count: ids.len(),
                evidence_strength: EvidenceStrength::Strong,
                effort: EffortLevel::Medium,
                evidence,
                summary: format!(
                    "서로 다른 실행 {}건에서 동일 오류({key})가 재현되었습니다.",
                    ids.len()
                ),
                verification: "재발 방지 시험 케이스를 추가하고 재실행으로 검증합니다.".to_string(),
                rollback: "변경 PR을 되돌려 복구합니다.".to_string(),
                refutation_note: "동일 실행의 재시도는 제외하고 고유 실행 ID만 집계했습니다."
                    .to_string(),
            });
        }
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("recurringClassCount".to_string(), recurring_classes as f64);
    metrics.insert("maxDistinctRunCount".to_string(), max_distinct as f64);

    let signal_scope = if scope == ImprovementScope::General {
        CandidateScope::General
    } else if !coding_runs.is_empty() {
        CandidateScope::Coding
    } else {
        CandidateScope::General
    };
    let signal = SignalOutcome {
        key: SIGNAL_RECURRENCE.to_string(),
        family: SignalFamily::Additional,
        scope: signal_scope,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: recurring_classes,
        metrics,
        summary_ko: if recurring_classes == 0 {
            "2건 이상 반복된 동일 문제는 없었어요.".to_string()
        } else {
            format!("서로 다른 실행에서 2건 이상 반복된 문제 {recurring_classes}건을 확인했어요.")
        },
    };
    (signal, candidates)
}

fn check_unused_code(
    guard: &ScopeGuard,
    code_files: &[CodeFileContent],
) -> (SignalOutcome, Vec<RawCandidate>, Option<String>) {
    let stale_artifacts = filter_artifact_files(guard);
    let mut refs = Vec::new();
    let mut dead_code_markers = 0usize;

    for artifact in &stale_artifacts {
        refs.push(EvidenceRef {
            kind: EvidenceKind::FileLine,
            reference: format!("{}:1", artifact.rel_path),
            detail: Some("임시·백업 잔여 파일".to_string()),
        });
    }

    for file in code_files {
        for (idx, line) in file.text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.contains("dead_code") && trimmed.starts_with("#[allow(") {
                dead_code_markers += 1;
                refs.push(EvidenceRef {
                    kind: EvidenceKind::FileLine,
                    reference: format!("{}:{}", file.rel_path, idx + 1),
                    detail: Some("dead_code 억제 지시자".to_string()),
                });
            }
        }
    }

    let total = stale_artifacts.len() + dead_code_markers;
    let mut candidates = Vec::new();
    if total > 0 {
        candidates.push(RawCandidate {
            id: "coding-unused-code-artifacts".to_string(),
            signal_key: SIGNAL_UNUSED_CODE.to_string(),
            scope: CandidateScope::Coding,
            title: "사용하지 않는 코드·잔여 파일 정리 후보".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: ImpactLevel::Low,
            recurrence_count: total,
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: refs.into_iter().take(6).collect(),
            summary: format!(
                "잔여 아티팩트 {}건, dead_code 억제 {}건 확인 (검사 파일 {}건)",
                stale_artifacts.len(),
                dead_code_markers,
                code_files.len()
            ),
            verification: "참조 0건을 재확인한 뒤 제거하고 빌드·시험을 통과시킵니다.".to_string(),
            rollback: "정리 PR을 되돌려 복원합니다.".to_string(),
            refutation_note: "허용된 코드 범위에서 실제 파일과 줄 번호를 확인했습니다.".to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("inspected".to_string(), code_files.len() as f64);
    metrics.insert(
        "staleArtifactCount".to_string(),
        stale_artifacts.len() as f64,
    );
    metrics.insert("deadCodeMarkerCount".to_string(), dead_code_markers as f64);
    metrics.insert(
        "unverified".to_string(),
        if guard.code_scope_globs().is_empty() {
            0.0
        } else {
            1.0
        },
    );

    let note = if guard.code_scope_globs().is_empty() {
        None
    } else {
        Some("unused_code 검사는 codeScopeGlobs 안의 파일만 대상으로 했습니다.".to_string())
    };

    let signal = SignalOutcome {
        key: SIGNAL_UNUSED_CODE.to_string(),
        family: SignalFamily::Additional,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total,
        metrics,
        summary_ko: format!(
            "잔여 파일 {}건, dead_code 억제 {}건 확인",
            stale_artifacts.len(),
            dead_code_markers
        ),
    };
    (signal, candidates, note)
}

fn check_cost(
    scope: ImprovementScope,
    usage_entries: &[UsageEntryRecord],
    usage_csv: Option<&str>,
    run_outcomes: &[RunOutcomeEntry],
    history_sessions: &[HistorySessionRecord],
) -> (SignalOutcome, Vec<RawCandidate>, Option<String>) {
    let mut waste_refs = Vec::new();
    let mut total_tokens = 0u64;
    let mut total_retries = 0usize;
    let mut total_cost_usd = 0.0f64;
    let mut has_cost_data = false;
    let mut context_drops = 0usize;
    let mut csv_note = None;

    if let Some(raw_csv) = usage_csv {
        match usage::analyze(raw_csv) {
            UsageOutcome::Table(threads) => {
                for t in &threads {
                    total_tokens = total_tokens.saturating_add(t.cache_total.max(0) as u64);
                    context_drops += t.context_drops;
                    let low_cache_hit = t.cache_total >= 50_000
                        && t.cache_read.saturating_mul(100) < t.cache_total.saturating_mul(30);
                    if t.context_drops > 0 || low_cache_hit || t.input_p90 >= 100_000 {
                        waste_refs.push(EvidenceRef {
                            kind: EvidenceKind::RunId,
                            reference: t.thread_id.clone(),
                            detail: Some(format!(
                                "turns={}, p90={}, drops={}",
                                t.turns, t.input_p90, t.context_drops
                            )),
                        });
                    }
                }
            }
            UsageOutcome::Incomplete(reason) => {
                csv_note = Some(format!("사용량 표를 완전히 읽지 못함: {reason}"));
            }
        }
    }

    for entry in usage_entries {
        let entry_tokens = entry.input_tokens.saturating_add(entry.output_tokens);
        total_tokens = total_tokens.saturating_add(entry_tokens);
        total_retries += entry.retries;
        if let Some(cost) = entry.cost_usd {
            has_cost_data = true;
            total_cost_usd += cost;
        }
        if entry_tokens >= 100_000 || entry.retries >= 2 {
            waste_refs.push(EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: entry.run_id.clone(),
                detail: Some(format!("사용량 {entry_tokens}, 재시도 {}회", entry.retries)),
            });
        }
    }

    if scope == ImprovementScope::General {
        for session in history_sessions {
            total_retries += session.retry_count;
            if session.retry_count >= 2 {
                waste_refs.push(EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: session.session_id.clone(),
                    detail: Some(format!("재시도 {}회", session.retry_count)),
                });
            }
        }
    } else {
        for run in run_outcomes {
            total_retries += run.retries;
            if run.retries >= 2 {
                waste_refs.push(EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: run.run_id.clone(),
                    detail: Some(format!("retries={}", run.retries)),
                });
            }
        }
    }

    let mut candidates = Vec::new();
    let distinct_waste = waste_refs
        .iter()
        .map(|r| r.reference.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    if distinct_waste > 0 {
        let is_general = scope == ImprovementScope::General;
        let title = if is_general {
            "반복 요청과 긴 대화로 사용량이 높아졌어요".to_string()
        } else {
            "고비용·반복 재시도 사용량 낭비 절감 후보".to_string()
        };
        let summary = if is_general {
            format!("재시도나 큰 사용량이 모인 기록이 {distinct_waste}건 있어요.")
        } else {
            format!(
                "고사용량·재시도 낭비 대상 {distinct_waste}건 (누적 토큰 {total_tokens}, 재시도 {total_retries}회)"
            )
        };
        candidates.push(RawCandidate {
            id: if is_general {
                "general-usage-waste".to_string()
            } else {
                "coding-cost-waste".to_string()
            },
            signal_key: SIGNAL_COST.to_string(),
            scope: if is_general {
                CandidateScope::General
            } else {
                CandidateScope::Coding
            },
            title,
            action_kind: if is_general {
                "봇 지침 갱신안".to_string()
            } else {
                "delegate-af".to_string()
            },
            impact: if distinct_waste >= 2 || total_retries >= 4 {
                ImpactLevel::High
            } else {
                ImpactLevel::Medium
            },
            recurrence_count: distinct_waste,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Low,
            evidence: waste_refs.into_iter().take(6).collect(),
            summary,
            verification: if is_general {
                "같은 요청을 짧은 단위로 나눈 뒤 재시도 횟수가 줄어드는지 확인합니다.".to_string()
            } else {
                "동일 요청량 기준 토큰·재시도·비용 수치를 전후 비교합니다.".to_string()
            },
            rollback: "변경한 지침 또는 설정을 되돌려 복구합니다.".to_string(),
            refutation_note: "개별 기록 번호의 실제 사용량과 재시도 횟수를 확인했습니다."
                .to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("totalTokens".to_string(), total_tokens as f64);
    metrics.insert("totalRetries".to_string(), total_retries as f64);
    metrics.insert("contextDrops".to_string(), context_drops as f64);
    if has_cost_data {
        metrics.insert("reportedCostUsd".to_string(), total_cost_usd);
    }

    let note = csv_note.or_else(|| {
        if !has_cost_data && usage_entries.is_empty() && usage_csv.is_none() {
            Some("비용 자료 미제공(미확인)".to_string())
        } else {
            None
        }
    });

    let signal = SignalOutcome {
        key: SIGNAL_COST.to_string(),
        family: SignalFamily::Additional,
        scope: if scope == ImprovementScope::General {
            CandidateScope::General
        } else {
            CandidateScope::Coding
        },
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: distinct_waste,
        metrics,
        summary_ko: if distinct_waste == 0 {
            "높은 사용량이나 반복 재시도 낭비는 없었어요.".to_string()
        } else {
            format!("사용량·재시도 집중 기록 {distinct_waste}건을 확인했어요.")
        },
    };
    (signal, candidates, note)
}

fn check_backlog(
    scope: ImprovementScope,
    items: &[BacklogItemRecord],
    as_of_ms: i64,
    stale_backlog_days: i64,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut open_count = 0usize;
    let mut recent_active_excluded = 0usize;
    let mut stale_general = Vec::new();
    let mut stale_coding = Vec::new();
    let mut title_groups_general: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();
    let mut title_groups_coding: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();

    for item in items {
        if scope == ImprovementScope::General && item.scope != CandidateScope::General {
            continue;
        }
        if !item.status.eq_ignore_ascii_case("open") {
            continue;
        }
        open_count += 1;
        if let Some(last_activity) = item.last_activity_ms
            && as_of_ms.saturating_sub(last_activity) < RECENT_ACTIVITY_WINDOW_MS
        {
            recent_active_excluded += 1;
            continue;
        }
        let norm_title = item.title.trim().to_ascii_lowercase();
        let evidence_ref = EvidenceRef {
            kind: EvidenceKind::RunId,
            reference: item.id.clone(),
            detail: Some(item.title.clone()),
        };
        if !norm_title.is_empty() {
            match item.scope {
                CandidateScope::General => title_groups_general
                    .entry(norm_title)
                    .or_default()
                    .push(evidence_ref.clone()),
                CandidateScope::Coding => title_groups_coding
                    .entry(norm_title)
                    .or_default()
                    .push(evidence_ref.clone()),
            }
        }
        if let Some(created_at) = item.created_at_ms {
            let age_days = as_of_ms.saturating_sub(created_at) / DAY_MS;
            if age_days >= stale_backlog_days {
                let stale_ref = EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: item.id.clone(),
                    detail: Some(format!("{age_days}일 경과")),
                };
                match item.scope {
                    CandidateScope::General => stale_general.push(stale_ref),
                    CandidateScope::Coding => stale_coding.push(stale_ref),
                }
            }
        }
    }

    let dup_general: Vec<EvidenceRef> = title_groups_general
        .into_values()
        .filter(|v| v.len() >= 2)
        .flatten()
        .collect();
    let dup_coding: Vec<EvidenceRef> = title_groups_coding
        .into_values()
        .filter(|v| v.len() >= 2)
        .flatten()
        .collect();

    let mut candidates = Vec::new();
    if !stale_general.is_empty() || !dup_general.is_empty() {
        let mut evidence = stale_general.clone();
        evidence.extend(dup_general.clone());
        let count = stale_general.len() + dup_general.len();
        candidates.push(RawCandidate {
            id: "general-backlog-cleanup".to_string(),
            signal_key: SIGNAL_BACKLOG.to_string(),
            scope: CandidateScope::General,
            title: "오래됐거나 겹치는 열린 할 일을 정리해 보세요".to_string(),
            action_kind: "문서 수정 초안".to_string(),
            impact: if count >= 3 {
                ImpactLevel::Medium
            } else {
                ImpactLevel::Low
            },
            recurrence_count: count,
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: evidence.into_iter().take(6).collect(),
            summary: format!(
                "오래된 항목 {}건과 중복 항목 {}건이 남아 있어요.",
                stale_general.len(),
                dup_general.len()
            ),
            verification: "최근 7일 내 활동 항목을 제외하고 정리 초안을 확인합니다.".to_string(),
            rollback: "항목을 직접 닫지 않으므로 초안만 폐기할 수 있습니다.".to_string(),
            refutation_note: "최근 7일 활동 항목을 제외한 뒤 남은 열린 항목만 셌습니다."
                .to_string(),
        });
    }

    if scope != ImprovementScope::General && (!stale_coding.is_empty() || !dup_coding.is_empty()) {
        let mut evidence = stale_coding.clone();
        evidence.extend(dup_coding.clone());
        let count = stale_coding.len() + dup_coding.len();
        candidates.push(RawCandidate {
            id: "coding-backlog-cleanup".to_string(),
            signal_key: SIGNAL_BACKLOG.to_string(),
            scope: CandidateScope::Coding,
            title: "방치·중복 열린 작업 목록 정리 후보".to_string(),
            action_kind: "문서 수정 초안".to_string(),
            impact: if count >= 3 {
                ImpactLevel::Medium
            } else {
                ImpactLevel::Low
            },
            recurrence_count: count,
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: evidence.into_iter().take(6).collect(),
            summary: format!(
                "장기 미해결 {}건, 중복 {}건 확인 (최근 7일 활동 {}건 제외)",
                stale_coding.len(),
                dup_coding.len(),
                recent_active_excluded
            ),
            verification: "목록을 대조해 유지·통합·보류 대상을 소유자가 선택합니다.".to_string(),
            rollback: "자동 닫기를 수행하지 않아 원본 상태가 그대로 유지됩니다.".to_string(),
            refutation_note: "최근 7일 이내 활동 항목을 제외한 열린 목록을 집계했습니다."
                .to_string(),
        });
    }

    let stale_total = stale_general.len() + stale_coding.len();
    let dup_total = dup_general.len() + dup_coding.len();
    let mut metrics = BTreeMap::new();
    metrics.insert("openCount".to_string(), open_count as f64);
    metrics.insert("staleCount".to_string(), stale_total as f64);
    metrics.insert("duplicateCount".to_string(), dup_total as f64);
    metrics.insert(
        "recentActiveExcluded".to_string(),
        recent_active_excluded as f64,
    );

    let signal = SignalOutcome {
        key: SIGNAL_BACKLOG.to_string(),
        family: SignalFamily::Additional,
        scope: if scope == ImprovementScope::General
            || stale_coding.is_empty() && dup_coding.is_empty()
        {
            CandidateScope::General
        } else {
            CandidateScope::Coding
        },
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: stale_total + dup_total,
        metrics,
        summary_ko: if stale_total + dup_total == 0 {
            "오래되거나 겹치는 열린 항목은 없었어요.".to_string()
        } else {
            format!("오래된 항목 {stale_total}건, 중복 항목 {dup_total}건을 확인했어요.")
        },
    };
    (signal, candidates)
}

fn is_blocking_io_line(trimmed: &str) -> bool {
    trimmed.contains("std::fs::")
        || trimmed.contains("fs::read_to_string(")
        || trimmed.contains("fs::write(")
        || trimmed.contains("fs::read_dir(")
        || trimmed.contains("std::thread::sleep(")
        || trimmed.contains("readFileSync(")
        || trimmed.contains("writeFileSync(")
        || trimmed.contains("execSync(")
}

fn is_loop_header(trimmed: &str) -> bool {
    trimmed.starts_with("for ")
        || trimmed.starts_with("while ")
        || trimmed.starts_with("for(")
        || trimmed.starts_with("while(")
}

fn is_loop_io_hotspot(trimmed: &str) -> bool {
    trimmed.contains(".query(")
        || trimmed.contains(".execute(")
        || trimmed.contains("fetch(")
        || trimmed.contains("reqwest::")
        || trimmed.contains("sqlx::")
        || trimmed.contains(".read_to_string(")
}
