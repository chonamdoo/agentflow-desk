use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use chrono::{DateTime, NaiveDate};

use crate::improvement_collectors::coding_helpers::{dedup_evidence_by_reference, is_non_blank_id};
use crate::improvement_collectors::scope_guard::{ByteBudget, LinkCheck, ScopeGuard};
use crate::improvement_collectors::{
    BacklogItemRecord, CandidateScope, EffortLevel, EvidenceKind, EvidenceRef, EvidenceStrength,
    HistorySessionRecord, ImpactLevel, RawCandidate, SignalFamily, SignalOutcome, SignalStatus,
};

pub const SIGNAL_STALE_OR_CONFLICTING_DOCS: &str = "stale_or_conflicting_docs";
pub const SIGNAL_BROKEN_INTERNAL_LINKS: &str = "broken_internal_links";
pub const SIGNAL_WORKFLOW_FRICTION: &str = "workflow_friction";
pub const SIGNAL_MISSING_NEXT_ACTIONS: &str = "missing_next_actions";

pub const UNIVERSAL_SIGNALS: [&str; 4] = [
    SIGNAL_STALE_OR_CONFLICTING_DOCS,
    SIGNAL_BROKEN_INTERNAL_LINKS,
    SIGNAL_WORKFLOW_FRICTION,
    SIGNAL_MISSING_NEXT_ACTIONS,
];

const CONFLICT_DATE_LABELS: &[&str] = &[
    "최종 수정",
    "최종수정",
    "기준일",
    "출시일",
    "마감일",
    "목표일",
    "배포일",
    "마일스톤",
    "updated",
    "last modified",
    "last updated",
    "as of",
    "due",
    "deadline",
    "launch",
    "release",
    "milestone",
    "target date",
];

pub struct UniversalOutput {
    pub signals: Vec<SignalOutcome>,
    pub candidates: Vec<RawCandidate>,
    pub verified_scope: Vec<String>,
    pub unverified_scope: Vec<String>,
    pub observed_general_run_ids: BTreeSet<String>,
    pub verified_line_counts: BTreeMap<PathBuf, usize>,
}

struct DocContent {
    rel_path: String,
    text: String,
}

pub fn collect_universal_signals(
    guard: &ScopeGuard,
    history_sessions: &[HistorySessionRecord],
    backlog_items: &[BacklogItemRecord],
    as_of_ms: i64,
    budget: &mut ByteBudget,
) -> UniversalOutput {
    let walk = guard.walk_docs();
    let mut docs = Vec::new();
    let mut unread_docs = 0usize;
    let mut verified_line_counts = BTreeMap::new();

    for file in &walk.files {
        match guard.read_bounded_utf8(file, budget) {
            Some(text) => {
                verified_line_counts.insert(file.abs_path.clone(), text.lines().count().max(1));
                docs.push(DocContent {
                    rel_path: file.rel_path.clone(),
                    text,
                });
            }
            None => unread_docs += 1,
        }
    }

    let mut verified_scope = Vec::new();
    let mut unverified_scope = Vec::new();
    let mut observed_general_run_ids = BTreeSet::new();

    for session in history_sessions {
        if is_non_blank_id(&session.session_id) {
            observed_general_run_ids.insert(session.session_id.clone());
        }
    }
    for item in backlog_items {
        if item.scope == CandidateScope::General && is_non_blank_id(&item.id) {
            observed_general_run_ids.insert(item.id.clone());
        }
    }

    verified_scope.push(format!("허용 문서 {}건 확인", docs.len()));
    if !history_sessions.is_empty() {
        verified_scope.push(format!("작업 기록 {}건 확인", history_sessions.len()));
    }
    if walk.skipped_symlinks > 0 {
        unverified_scope.push(format!("연결 링크 {}건 제외", walk.skipped_symlinks));
    }
    if walk.truncated {
        unverified_scope
            .push("문서 수·엔트리 수 또는 깊이 한도로 일부 자료는 확인하지 못함".to_string());
    }
    if unread_docs > 0 {
        unverified_scope.push(format!("크기 또는 읽기 제한 문서 {}건 제외", unread_docs));
    }
    if history_sessions.is_empty() {
        unverified_scope.push("작업 기록 미제공".to_string());
    }

    let mut signals = Vec::with_capacity(4);
    let mut candidates = Vec::new();

    let (sig_docs, mut cand_docs) =
        check_stale_or_conflicting_docs(&docs, as_of_ms, guard.limits().stale_doc_days);
    signals.push(sig_docs);
    candidates.append(&mut cand_docs);

    let (sig_links, mut cand_links) = check_broken_internal_links(guard, &docs);
    signals.push(sig_links);
    candidates.append(&mut cand_links);

    let (sig_friction, mut cand_friction) = check_workflow_friction(history_sessions);
    signals.push(sig_friction);
    candidates.append(&mut cand_friction);

    let (sig_actions, mut cand_actions) = check_missing_next_actions(&docs, backlog_items);
    signals.push(sig_actions);
    candidates.append(&mut cand_actions);

    UniversalOutput {
        signals,
        candidates,
        verified_scope,
        unverified_scope,
        observed_general_run_ids,
        verified_line_counts,
    }
}

type DateOccurrence = (String, String, usize);

fn check_stale_or_conflicting_docs(
    docs: &[DocContent],
    as_of_ms: i64,
    stale_doc_days: i64,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut empty_refs = Vec::new();
    let mut stale_refs = Vec::new();
    let mut dates_by_key: BTreeMap<(String, String), Vec<DateOccurrence>> = BTreeMap::new();
    let as_of_date = DateTime::from_timestamp_millis(as_of_ms).map(|dt| dt.date_naive());

    for doc in docs {
        if doc.text.trim().is_empty() {
            empty_refs.push(EvidenceRef {
                kind: EvidenceKind::DocLine,
                reference: format!("{}:1", doc.rel_path),
                detail: Some("빈 문서".to_string()),
            });
            continue;
        }
        let mut current_topic = String::new();
        let mut in_fence = false;
        for (idx, line) in doc.text.lines().enumerate() {
            let trimmed = line.trim();
            if is_fence_delimiter(trimmed) {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            let line_no = idx + 1;
            if let Some(heading) = trimmed.strip_prefix('#') {
                let title = heading.trim_start_matches('#').trim().to_lowercase();
                if !title.is_empty() {
                    current_topic = title;
                }
            }
            if let Some(date_str) = extract_date_marker(trimmed) {
                if !current_topic.is_empty()
                    && let Some(label_key) = extract_conflict_date_label(trimmed, &date_str)
                {
                    dates_by_key
                        .entry((current_topic.clone(), label_key))
                        .or_default()
                        .push((date_str.clone(), doc.rel_path.clone(), line_no));
                }
                if let (Some(today), Ok(parsed)) =
                    (as_of_date, NaiveDate::parse_from_str(&date_str, "%Y-%m-%d"))
                {
                    let age_days = (today - parsed).num_days();
                    if age_days >= stale_doc_days && is_updated_marker(trimmed) {
                        stale_refs.push(EvidenceRef {
                            kind: EvidenceKind::DocLine,
                            reference: format!("{}:{line_no}", doc.rel_path),
                            detail: Some(format!("기준일 {date_str} ({age_days}일 경과)")),
                        });
                    }
                }
            }
        }
    }

    let mut conflict_refs = Vec::new();
    let mut conflict_pairs = 0usize;
    for entries in dates_by_key.values() {
        let Some((first, second)) = find_conflicting_pair(entries) else {
            continue;
        };
        conflict_pairs += 1;
        if conflict_refs.len() >= 6 {
            continue;
        }
        let mut seen_refs = BTreeSet::new();
        let mut seen_dates = BTreeSet::new();
        for (date_str, path, line_no) in [first, second] {
            if conflict_refs.len() >= 6 {
                break;
            }
            let reference = format!("{path}:{line_no}");
            if seen_refs.insert(reference.clone()) {
                seen_dates.insert(date_str.as_str());
                conflict_refs.push(EvidenceRef {
                    kind: EvidenceKind::DocLine,
                    reference,
                    detail: Some(format!("서로 다른 날짜 {date_str}")),
                });
            }
        }
        for (date_str, path, line_no) in entries {
            if conflict_refs.len() >= 6 {
                break;
            }
            let reference = format!("{path}:{line_no}");
            if seen_dates.insert(date_str.as_str()) && seen_refs.insert(reference.clone()) {
                conflict_refs.push(EvidenceRef {
                    kind: EvidenceKind::DocLine,
                    reference,
                    detail: Some(format!("서로 다른 날짜 {date_str}")),
                });
            }
        }
    }
    conflict_refs.truncate(6);

    let mut candidates = Vec::new();
    if conflict_pairs > 0 {
        candidates.push(RawCandidate {
            id: "general-doc-date-conflict".to_string(),
            signal_key: SIGNAL_STALE_OR_CONFLICTING_DOCS.to_string(),
            scope: CandidateScope::General,
            title: "같은 주제를 적은 문서의 날짜가 서로 달라요".to_string(),
            action_kind: "문서 수정 초안".to_string(),
            impact: ImpactLevel::High,
            recurrence_count: conflict_pairs,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Low,
            evidence: conflict_refs,
            summary: format!("같은 주제에 서로 다른 날짜가 적힌 곳이 {conflict_pairs}건 있어요."),
            verification: "두 문서의 기준일을 원본 결정 기록과 대조해 하나의 날짜로 맞춥니다."
                .to_string(),
            rollback: "원본 문서는 바꾸지 않고 수정 초안만 폐기할 수 있습니다.".to_string(),
            refutation_note: "날짜가 다른 문서 파일 두 곳 이상에서 실제 줄 번호를 확인했습니다."
                .to_string(),
        });
    } else if !stale_refs.is_empty() {
        candidates.push(RawCandidate {
            id: "general-doc-stale".to_string(),
            signal_key: SIGNAL_STALE_OR_CONFLICTING_DOCS.to_string(),
            scope: CandidateScope::General,
            title: "오래된 기준일로 남은 안내 문서를 최신화해 보세요".to_string(),
            action_kind: "문서 수정 초안".to_string(),
            impact: ImpactLevel::Medium,
            recurrence_count: stale_refs.len(),
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: stale_refs.iter().take(6).cloned().collect(),
            summary: format!(
                "{}일 이상 지난 기준일이 적힌 문서가 {}곳 있어요.",
                stale_doc_days,
                stale_refs.len()
            ),
            verification: "현재 기준과 맞는지 확인한 뒤 새 수정 초안을 작성합니다.".to_string(),
            rollback: "초안을 적용하기 전까지 원본은 그대로 유지됩니다.".to_string(),
            refutation_note: "기준일 표시 문구와 경과 일수를 실제 문서 줄에서 확인했습니다."
                .to_string(),
        });
    } else if !empty_refs.is_empty() {
        candidates.push(RawCandidate {
            id: "general-doc-empty".to_string(),
            signal_key: SIGNAL_STALE_OR_CONFLICTING_DOCS.to_string(),
            scope: CandidateScope::General,
            title: "비어 있는 문서 파일이 남아 있어요".to_string(),
            action_kind: "문서 수정 초안".to_string(),
            impact: ImpactLevel::Low,
            recurrence_count: empty_refs.len(),
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: empty_refs.iter().take(6).cloned().collect(),
            summary: format!("내용이 없는 문서 파일이 {}건 있어요.", empty_refs.len()),
            verification: "보관할 내용인지 확인하고 채우거나 정리 계획을 적습니다.".to_string(),
            rollback: "원본 파일은 직접 지우지 않고 정리 제안만 남깁니다.".to_string(),
            refutation_note: "공백을 제외한 문서 내용이 0자인지 확인했습니다.".to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("conflictCount".to_string(), conflict_pairs as f64);
    metrics.insert("staleCount".to_string(), stale_refs.len() as f64);
    metrics.insert("emptyCount".to_string(), empty_refs.len() as f64);

    let signal = SignalOutcome {
        key: SIGNAL_STALE_OR_CONFLICTING_DOCS.to_string(),
        family: SignalFamily::Universal,
        scope: CandidateScope::General,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: conflict_pairs + stale_refs.len() + empty_refs.len(),
        metrics,
        summary_ko: if conflict_pairs + stale_refs.len() + empty_refs.len() == 0 {
            "문서 날짜 충돌이나 빈 문서는 발견되지 않았어요.".to_string()
        } else {
            format!(
                "문서 날짜 충돌 {conflict_pairs}건, 오래된 기준일 {}건, 빈 문서 {}건을 확인했어요.",
                stale_refs.len(),
                empty_refs.len()
            )
        },
    };
    (signal, candidates)
}

fn check_broken_internal_links(
    guard: &ScopeGuard,
    docs: &[DocContent],
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut broken_refs = Vec::new();
    let mut escaped_count = 0usize;

    for doc in docs {
        let mut in_fence = false;
        for (idx, line) in doc.text.lines().enumerate() {
            let trimmed = line.trim_start();
            if is_fence_delimiter(trimmed) {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            let line_no = idx + 1;
            for target in extract_markdown_links(line) {
                if is_external_or_anchor(&target) {
                    continue;
                }
                match guard.resolve_doc_link_target(&doc.rel_path, &target) {
                    LinkCheck::Ignored | LinkCheck::Valid => {}
                    LinkCheck::Broken => broken_refs.push(EvidenceRef {
                        kind: EvidenceKind::DocLine,
                        reference: format!("{}:{line_no}", doc.rel_path),
                        detail: Some(format!("없는 문서 연결: {target}")),
                    }),
                    LinkCheck::EscapesRoot => {
                        escaped_count += 1;
                        broken_refs.push(EvidenceRef {
                            kind: EvidenceKind::DocLine,
                            reference: format!("{}:{line_no}", doc.rel_path),
                            detail: Some(format!("허용 범위 밖 연결: {target}")),
                        });
                    }
                }
            }
        }
    }

    let mut candidates = Vec::new();
    if !broken_refs.is_empty() {
        candidates.push(RawCandidate {
            id: "general-broken-links".to_string(),
            signal_key: SIGNAL_BROKEN_INTERNAL_LINKS.to_string(),
            scope: CandidateScope::General,
            title: "문서 안의 깨진 내부 연결을 고쳐 보세요".to_string(),
            action_kind: "문서 수정 초안".to_string(),
            impact: ImpactLevel::Medium,
            recurrence_count: broken_refs.len(),
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Low,
            evidence: broken_refs.iter().take(6).cloned().collect(),
            summary: format!(
                "열리지 않거나 범위를 벗어나는 연결이 {}곳 있어요.",
                broken_refs.len()
            ),
            verification: "대상 문서 위치를 다시 확인하고 연결 주소를 수정 초안에 반영합니다."
                .to_string(),
            rollback: "원본 문서를 건드리지 않으므로 초안만 취소하면 됩니다.".to_string(),
            refutation_note: "예시 글상자 밖의 실제 문서 연결을 하나씩 열어 확인했습니다."
                .to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("brokenLinkCount".to_string(), broken_refs.len() as f64);
    metrics.insert("escapedLinkCount".to_string(), escaped_count as f64);

    let signal = SignalOutcome {
        key: SIGNAL_BROKEN_INTERNAL_LINKS.to_string(),
        family: SignalFamily::Universal,
        scope: CandidateScope::General,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: broken_refs.len(),
        metrics,
        summary_ko: if broken_refs.is_empty() {
            "문서 안의 내부 연결은 모두 정상이에요.".to_string()
        } else {
            format!(
                "깨지거나 범위를 벗어난 내부 연결 {}건을 확인했어요.",
                broken_refs.len()
            )
        },
    };
    (signal, candidates)
}

fn find_conflicting_pair(entries: &[DateOccurrence]) -> Option<(&DateOccurrence, &DateOccurrence)> {
    let first = entries.first()?;
    let mut alt_in_doc0: Option<&DateOccurrence> = None;
    let mut other_same: Option<&DateOccurrence> = None;

    for entry in &entries[1..] {
        if entry.1 != first.1 {
            if entry.0 != first.0 {
                return Some((first, entry));
            }
            if other_same.is_none() {
                other_same = Some(entry);
            }
        } else if entry.0 != first.0 && alt_in_doc0.is_none() {
            alt_in_doc0 = Some(entry);
        }
        if let (Some(alt), Some(other)) = (alt_in_doc0, other_same) {
            return Some((alt, other));
        }
    }
    None
}

fn check_workflow_friction(
    history_sessions: &[HistorySessionRecord],
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut friction_session_ids: BTreeSet<String> = BTreeSet::new();
    let mut unresolved_by_session: BTreeMap<String, usize> = BTreeMap::new();
    let mut refs_by_topic: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();

    for session in history_sessions {
        if !is_non_blank_id(&session.session_id) {
            continue;
        }
        let status = session.status.to_ascii_lowercase();
        let is_friction = matches!(
            status.as_str(),
            "failed" | "stalled" | "retried" | "aborted"
        ) || session.retry_count >= 2;
        if is_friction {
            friction_session_ids.insert(session.session_id.clone());
            let key = session
                .issue_key
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&status)
                .to_lowercase();
            refs_by_topic.entry(key).or_default().push(EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: session.session_id.clone(),
                detail: Some(format!("상태 {status}, 재시도 {}회", session.retry_count)),
            });
        }
        if session.unresolved_questions > 0 {
            let entry = unresolved_by_session
                .entry(session.session_id.clone())
                .or_insert(0);
            *entry = (*entry).max(session.unresolved_questions);
            refs_by_topic
                .entry("unresolved_question".to_string())
                .or_default()
                .push(EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: session.session_id.clone(),
                    detail: Some(format!("미해결 질문 {}건", session.unresolved_questions)),
                });
        }
    }

    let friction_sessions = friction_session_ids.len();
    let unresolved_questions: usize = unresolved_by_session.values().sum();

    let mut top_refs = Vec::new();
    let mut max_topic_count = 0usize;
    for refs in refs_by_topic.into_values() {
        let unique = dedup_evidence_by_reference(refs);
        if unique.len() > max_topic_count {
            max_topic_count = unique.len();
            top_refs = unique.into_iter().take(6).collect();
        }
    }

    let mut candidates = Vec::new();
    if (friction_sessions >= 2 || unresolved_questions >= 2) && !top_refs.is_empty() {
        candidates.push(RawCandidate {
            id: "general-workflow-friction".to_string(),
            signal_key: SIGNAL_WORKFLOW_FRICTION.to_string(),
            scope: CandidateScope::General,
            title: "반복되는 멈춤·재시도와 남은 질문을 정리해 보세요".to_string(),
            action_kind: "교훈 추가".to_string(),
            impact: if friction_sessions >= 3 {
                ImpactLevel::High
            } else {
                ImpactLevel::Medium
            },
            recurrence_count: max_topic_count.max(1),
            evidence_strength: if friction_sessions >= 2 {
                EvidenceStrength::Strong
            } else {
                EvidenceStrength::WorthExploring
            },
            effort: EffortLevel::Low,
            evidence: top_refs,
            summary: format!(
                "실패·멈춤·재시도 기록 {friction_sessions}건과 미해결 질문 {unresolved_questions}건이 남아 있어요."
            ),
            verification: "비슷한 요청을 다시 보낼 때 같은 질문이나 멈춤이 줄어드는지 확인합니다."
                .to_string(),
            rollback: "추가한 교훈 항목만 지우면 이전 상태로 돌아갑니다.".to_string(),
            refutation_note: "개별 기록 번호 기준으로 실제 실패·재시도·질문 건수를 집계했습니다."
                .to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("frictionSessionCount".to_string(), friction_sessions as f64);
    metrics.insert(
        "unresolvedQuestionCount".to_string(),
        unresolved_questions as f64,
    );

    let signal = SignalOutcome {
        key: SIGNAL_WORKFLOW_FRICTION.to_string(),
        family: SignalFamily::Universal,
        scope: CandidateScope::General,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: friction_sessions + unresolved_questions,
        metrics,
        summary_ko: if friction_sessions == 0 && unresolved_questions == 0 {
            "반복되는 작업 멈춤이나 미해결 질문은 없었어요.".to_string()
        } else {
            format!(
                "멈춤·재시도 기록 {friction_sessions}건과 미해결 질문 {unresolved_questions}건을 확인했어요."
            )
        },
    };
    (signal, candidates)
}

fn check_missing_next_actions(
    docs: &[DocContent],
    backlog_items: &[BacklogItemRecord],
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut missing_refs = Vec::new();
    let mut missing_owner = 0usize;
    let mut missing_action = 0usize;

    for doc in docs {
        let mut in_fence = false;
        for (idx, line) in doc.text.lines().enumerate() {
            let trimmed = line.trim();
            if is_fence_delimiter(trimmed) {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            let Some(item_text) = extract_open_checkbox(trimmed) else {
                continue;
            };
            let has_owner = contains_owner_marker(item_text);
            let has_next = contains_next_action_marker(item_text);
            if !has_owner {
                missing_owner += 1;
            }
            if !has_next {
                missing_action += 1;
            }
            if !has_owner || !has_next {
                let reason = match (has_owner, has_next) {
                    (false, false) => "담당자와 다음 행동 없음",
                    (false, true) => "담당자 없음",
                    _ => "다음 행동 또는 기한 없음",
                };
                missing_refs.push(EvidenceRef {
                    kind: EvidenceKind::DocLine,
                    reference: format!("{}:{}", doc.rel_path, idx + 1),
                    detail: Some(reason.to_string()),
                });
            }
        }
    }

    for item in backlog_items {
        if item.scope != CandidateScope::General
            || !item.status.eq_ignore_ascii_case("open")
            || !is_non_blank_id(&item.id)
        {
            continue;
        }
        let has_owner = item.owner.as_deref().is_some_and(|v| !v.trim().is_empty());
        let has_next = item
            .next_action
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty());
        if !has_owner {
            missing_owner += 1;
        }
        if !has_next {
            missing_action += 1;
        }
        if !has_owner || !has_next {
            missing_refs.push(EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: item.id.clone(),
                detail: Some("열린 항목에 담당자 또는 다음 행동 없음".to_string()),
            });
        }
    }

    let mut candidates = Vec::new();
    if !missing_refs.is_empty() {
        candidates.push(RawCandidate {
            id: "general-missing-next-actions".to_string(),
            signal_key: SIGNAL_MISSING_NEXT_ACTIONS.to_string(),
            scope: CandidateScope::General,
            title: "열린 할 일에 담당자와 다음 행동을 채워 보세요".to_string(),
            action_kind: "문서 수정 초안".to_string(),
            impact: if missing_refs.len() >= 3 {
                ImpactLevel::Medium
            } else {
                ImpactLevel::Low
            },
            recurrence_count: missing_refs.len(),
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: missing_refs.iter().take(6).cloned().collect(),
            summary: format!(
                "담당자나 다음 행동이 비어 있는 열린 항목이 {}건 있어요.",
                missing_refs.len()
            ),
            verification: "각 항목에 누가 언제 무엇을 할지 적혔는지 문서 초안을 대조합니다."
                .to_string(),
            rollback: "초안을 승인하지 않으면 원본 할 일 목록은 바뀌지 않습니다.".to_string(),
            refutation_note: "완료되지 않은 체크 항목과 열린 목록을 직접 확인했습니다.".to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("missingOwnerCount".to_string(), missing_owner as f64);
    metrics.insert("missingNextActionCount".to_string(), missing_action as f64);

    let signal = SignalOutcome {
        key: SIGNAL_MISSING_NEXT_ACTIONS.to_string(),
        family: SignalFamily::Universal,
        scope: CandidateScope::General,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: missing_refs.len(),
        metrics,
        summary_ko: if missing_refs.is_empty() {
            "열린 할 일에 담당자와 다음 행동이 모두 적혀 있어요.".to_string()
        } else {
            format!(
                "담당자나 다음 행동이 빠진 항목 {}건을 확인했어요.",
                missing_refs.len()
            )
        },
    };
    (signal, candidates)
}

fn is_fence_delimiter(trimmed: &str) -> bool {
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

fn extract_conflict_date_label(line: &str, date_str: &str) -> Option<String> {
    let pos = line.find(date_str)?;
    let prefix = line[..pos].trim();
    let sep_pos = prefix.rfind([':', '='])?;
    let raw_label = prefix[..sep_pos]
        .trim_start_matches(['-', '*', '+', '>', '#'])
        .replace("**", "")
        .trim()
        .to_lowercase();
    if raw_label.is_empty() {
        return None;
    }
    CONFLICT_DATE_LABELS
        .iter()
        .find(|&&k| raw_label == k)
        .map(|s| (*s).to_string())
}

fn extract_date_marker(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    for i in 0..=bytes.len() - 10 {
        let slice = &bytes[i..i + 10];
        if slice[0].is_ascii_digit()
            && slice[1].is_ascii_digit()
            && slice[2].is_ascii_digit()
            && slice[3].is_ascii_digit()
            && slice[4] == b'-'
            && slice[5].is_ascii_digit()
            && slice[6].is_ascii_digit()
            && slice[7] == b'-'
            && slice[8].is_ascii_digit()
            && slice[9].is_ascii_digit()
        {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
            let after_ok = i + 10 == bytes.len() || !bytes[i + 10].is_ascii_digit();
            if before_ok && after_ok {
                let candidate = std::str::from_utf8(slice).ok()?;
                if NaiveDate::parse_from_str(candidate, "%Y-%m-%d").is_ok() {
                    return Some(candidate.to_string());
                }
            }
        }
    }
    None
}

fn is_updated_marker(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    line.contains("최종 수정")
        || line.contains("기준일")
        || line.contains("작성일")
        || line.contains("업데이트")
        || lower.contains("updated")
        || lower.contains("last modified")
        || lower.contains("as of")
}

fn extract_markdown_links(line: &str) -> Vec<String> {
    let mut links = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_code = false;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if !in_code && bytes[i] == b']' && i + 1 < bytes.len() && bytes[i + 1] == b'(' {
            let start = i + 2;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b')' {
                end += 1;
            }
            if end < bytes.len() {
                let raw = line[start..end].trim();
                let target = raw
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(|c| c == '<' || c == '>');
                if !target.is_empty() {
                    links.push(target.to_string());
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    links
}

fn is_external_or_anchor(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    target.starts_with('#')
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("data:")
        || lower.starts_with("tel:")
}

fn extract_open_checkbox(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- [ ] ")
        .or_else(|| trimmed.strip_prefix("* [ ] "))
        .or_else(|| trimmed.strip_prefix("+ [ ] "))
}

fn contains_owner_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.contains('@')
        || text.contains("담당")
        || text.contains("소유자")
        || lower.contains("owner:")
        || lower.contains("assignee:")
}

fn contains_next_action_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    extract_date_marker(text).is_some()
        || text.contains("기한")
        || text.contains("다음")
        || lower.contains("due:")
        || lower.contains("next:")
        || lower.contains("by ")
}
