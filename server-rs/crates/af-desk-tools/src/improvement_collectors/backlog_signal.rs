use std::collections::{BTreeMap, BTreeSet};

use crate::improvement_collectors::additional_signals::SIGNAL_BACKLOG;
use crate::improvement_collectors::coding_helpers::{dedup_evidence_by_reference, is_non_blank_id};
use crate::improvement_collectors::{
    BacklogItemRecord, CandidateScope, EffortLevel, EvidenceKind, EvidenceRef, EvidenceStrength,
    ImpactLevel, ImprovementScope, RawCandidate, SignalFamily, SignalOutcome, SignalStatus,
};

const DAY_MS: i64 = 86_400_000;
const RECENT_ACTIVITY_WINDOW_MS: i64 = 7 * DAY_MS;

pub fn check_backlog(
    scope: ImprovementScope,
    items: &[BacklogItemRecord],
    as_of_ms: i64,
    stale_backlog_days: i64,
    observed_general_run_ids: &mut BTreeSet<String>,
    observed_coding_run_ids: &mut BTreeSet<String>,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let mut open_count = 0usize;
    let mut recent_active_excluded = 0usize;
    let mut stale_general = Vec::new();
    let mut stale_coding = Vec::new();
    let mut title_groups_general: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();
    let mut title_groups_coding: BTreeMap<String, Vec<EvidenceRef>> = BTreeMap::new();

    for item in items {
        if !is_non_blank_id(&item.id) {
            continue;
        }
        if scope == ImprovementScope::General && item.scope != CandidateScope::General {
            continue;
        }
        match item.scope {
            CandidateScope::General => {
                observed_general_run_ids.insert(item.id.clone());
            }
            CandidateScope::Coding => {
                observed_coding_run_ids.insert(item.id.clone());
            }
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
        let norm_title = item.title.trim().to_lowercase();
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
        let unique = dedup_evidence_by_reference(evidence);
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
            evidence: unique.into_iter().take(6).collect(),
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
        let unique = dedup_evidence_by_reference(evidence);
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
            evidence: unique.into_iter().take(6).collect(),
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
