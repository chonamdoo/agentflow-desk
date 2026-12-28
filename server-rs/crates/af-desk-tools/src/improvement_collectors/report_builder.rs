use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::improvement_collectors::additional_signals::{
    SIGNAL_BACKLOG, SIGNAL_COST, SIGNAL_PERFORMANCE, SIGNAL_RECURRENCE, SIGNAL_UNUSED_CODE,
};
use crate::improvement_collectors::coding_signals::{
    SIGNAL_ARCHITECTURE_BOUNDARIES, SIGNAL_BUILD_TEST_REGRESSIONS, SIGNAL_DEAD_OR_UNWIRED_SURFACES,
    SIGNAL_RUN_OUTCOMES, SIGNAL_TEST_HYGIENE,
};
use crate::improvement_collectors::scope_guard::{ByteBudget, ScopeGuard};
use crate::improvement_collectors::universal_signals::{
    SIGNAL_BROKEN_INTERNAL_LINKS, SIGNAL_MISSING_NEXT_ACTIONS, SIGNAL_STALE_OR_CONFLICTING_DOCS,
    SIGNAL_WORKFLOW_FRICTION,
};
use crate::improvement_collectors::{
    CandidateScope, DroppedCandidate, EvidenceKind, EvidenceRef, ImprovementCandidate,
    ImprovementCollectorReport, ImprovementScope, RawCandidate, ScopeBoundary, SignalOutcome,
};

pub const REPORT_SCHEMA: &str = "project-improvement-collector-report/1";
pub const MAX_CANDIDATES: usize = 3;
pub const EMPTY_CANDIDATES_SUMMARY_KO: &str = "이번 점검에서 바꿀 만한 항목이 없어요.";
pub const GENERAL_SKIPPED_CODING_NOTICE_KO: &str =
    "일반 프로젝트라 개발 관련 항목은 건너뛰었어요. 기록과 문서만 점검했어요.";

pub struct ReportTarget<'a> {
    pub project_name: &'a str,
    pub as_of_ms: i64,
}

#[derive(Debug, Default)]
pub struct EvidenceVerificationContext {
    pub observed_general_run_ids: BTreeSet<String>,
    pub observed_coding_run_ids: BTreeSet<String>,
    pub verified_line_counts: BTreeMap<PathBuf, usize>,
}

fn is_coding_only_action_kind(action_kind: &str) -> bool {
    let lower = action_kind.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "delegate-af"
            | "delegate_af"
            | "code-patch"
            | "code_patch"
            | "open-pr"
            | "open_pr"
            | "git-commit"
            | "git_commit"
            | "refactor"
    ) || lower.contains("delegate-af")
        || lower.contains("delegate_af")
}

pub fn is_coding_only_signal_key(signal_key: &str) -> bool {
    matches!(
        signal_key,
        SIGNAL_RUN_OUTCOMES
            | SIGNAL_ARCHITECTURE_BOUNDARIES
            | SIGNAL_TEST_HYGIENE
            | SIGNAL_BUILD_TEST_REGRESSIONS
            | SIGNAL_DEAD_OR_UNWIRED_SURFACES
            | SIGNAL_UNUSED_CODE
    )
}

fn is_allowed_general_signal_key(signal_key: &str) -> bool {
    matches!(
        signal_key,
        SIGNAL_STALE_OR_CONFLICTING_DOCS
            | SIGNAL_BROKEN_INTERNAL_LINKS
            | SIGNAL_WORKFLOW_FRICTION
            | SIGNAL_MISSING_NEXT_ACTIONS
            | SIGNAL_PERFORMANCE
            | SIGNAL_RECURRENCE
            | SIGNAL_COST
            | SIGNAL_BACKLOG
    )
}

fn is_allowed_coding_signal_key(signal_key: &str) -> bool {
    is_coding_only_signal_key(signal_key)
        || matches!(
            signal_key,
            SIGNAL_PERFORMANCE | SIGNAL_RECURRENCE | SIGNAL_COST | SIGNAL_BACKLOG
        )
}

fn push_dropped(
    dropped: &mut Vec<DroppedCandidate>,
    scope: ImprovementScope,
    id: String,
    signal_key: String,
    reason_code: &str,
) {
    if scope == ImprovementScope::General
        && (reason_code == "general_project" || is_coding_only_signal_key(&signal_key))
    {
        dropped.push(DroppedCandidate {
            id: format!("excluded-{}", dropped.len() + 1),
            signal_key: "excluded".to_string(),
            reason_code: reason_code.to_string(),
        });
    } else {
        dropped.push(DroppedCandidate {
            id,
            signal_key,
            reason_code: reason_code.to_string(),
        });
    }
}

pub fn build_unified_report(
    target: ReportTarget<'_>,
    guard: &ScopeGuard,
    signals: Vec<SignalOutcome>,
    raw_candidates: Vec<RawCandidate>,
    scope_boundary: ScopeBoundary,
    ctx: &mut EvidenceVerificationContext,
    budget: &mut ByteBudget,
) -> ImprovementCollectorReport {
    let project_name = target.project_name;
    let as_of_ms = target.as_of_ms;
    let mut verified_candidates = Vec::new();
    let mut dropped_candidates = Vec::new();
    let report_scope = guard.scope();

    for candidate in raw_candidates {
        let has_coding_action = is_coding_only_action_kind(&candidate.action_kind);
        let has_file_or_command_evidence = candidate
            .evidence
            .iter()
            .any(|e| matches!(e.kind, EvidenceKind::FileLine | EvidenceKind::Command));

        if report_scope == ImprovementScope::General {
            if candidate.scope == CandidateScope::Coding
                || is_coding_only_signal_key(&candidate.signal_key)
                || !is_allowed_general_signal_key(&candidate.signal_key)
                || has_coding_action
                || has_file_or_command_evidence
            {
                push_dropped(
                    &mut dropped_candidates,
                    report_scope,
                    candidate.id,
                    candidate.signal_key,
                    "general_project",
                );
                continue;
            }
        } else {
            let valid_signal = match candidate.scope {
                CandidateScope::General => {
                    is_allowed_general_signal_key(&candidate.signal_key)
                        && !has_coding_action
                        && !has_file_or_command_evidence
                }
                CandidateScope::Coding => is_allowed_coding_signal_key(&candidate.signal_key),
            };
            if !valid_signal {
                push_dropped(
                    &mut dropped_candidates,
                    report_scope,
                    candidate.id,
                    candidate.signal_key,
                    "invalid_signal_scope",
                );
                continue;
            }
        }

        if !has_valid_evidence(&candidate.evidence) {
            push_dropped(
                &mut dropped_candidates,
                report_scope,
                candidate.id,
                candidate.signal_key,
                "missing_evidence",
            );
            continue;
        }

        let allow_artifacts = candidate.signal_key == SIGNAL_UNUSED_CODE;
        if candidate.scope == CandidateScope::Coding {
            let has_doc_line = candidate
                .evidence
                .iter()
                .any(|e| e.kind == EvidenceKind::DocLine);
            let outside_code_scope = candidate
                .evidence
                .iter()
                .filter(|e| e.kind == EvidenceKind::FileLine)
                .any(|e| {
                    parse_file_line_ref(&e.reference).is_none_or(|(path, _)| {
                        if allow_artifacts {
                            !guard.allows_code_or_artifact_file(path)
                        } else {
                            !guard.allows_code_file(path)
                        }
                    })
                });
            if has_doc_line || outside_code_scope {
                push_dropped(
                    &mut dropped_candidates,
                    report_scope,
                    candidate.id,
                    candidate.signal_key,
                    "outside_code_scope",
                );
                continue;
            }
        }

        if !all_evidence_verified(
            guard,
            candidate.scope,
            allow_artifacts,
            &candidate.evidence,
            ctx,
            budget,
        ) {
            push_dropped(
                &mut dropped_candidates,
                report_scope,
                candidate.id,
                candidate.signal_key,
                "unverified_evidence",
            );
            continue;
        }

        verified_candidates.push(candidate);
    }

    verified_candidates.sort_by(|a, b| {
        b.impact
            .rank()
            .cmp(&a.impact.rank())
            .then_with(|| b.recurrence_count.cmp(&a.recurrence_count))
            .then_with(|| b.evidence_strength.rank().cmp(&a.evidence_strength.rank()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut candidates = Vec::with_capacity(verified_candidates.len().min(MAX_CANDIDATES));
    for (idx, item) in verified_candidates.into_iter().enumerate() {
        if idx < MAX_CANDIDATES {
            candidates.push(ImprovementCandidate {
                rank: idx + 1,
                id: item.id,
                signal_key: item.signal_key,
                scope: item.scope,
                title: item.title,
                action_kind: item.action_kind,
                impact: item.impact,
                recurrence_count: item.recurrence_count,
                evidence_strength: item.evidence_strength,
                effort: item.effort,
                evidence: item.evidence,
                summary: item.summary,
                verification: item.verification,
                rollback: item.rollback,
                refutation_verdict: "proceed".to_string(),
                refutation_note: item.refutation_note,
            });
        } else {
            push_dropped(
                &mut dropped_candidates,
                report_scope,
                item.id,
                item.signal_key,
                "capped_max_3",
            );
        }
    }

    let requires_owner_selection = !candidates.is_empty();
    let skipped_notice = if report_scope == ImprovementScope::General {
        Some(GENERAL_SKIPPED_CODING_NOTICE_KO.to_string())
    } else {
        None
    };

    let summary_ko = if candidates.is_empty() {
        EMPTY_CANDIDATES_SUMMARY_KO.to_string()
    } else if report_scope == ImprovementScope::General {
        format!(
            "읽기 전용 점검에서 바꿀 만한 제안 {}건을 정리했어요. 하나를 고르기 전에는 원본을 바꾸지 않아요.",
            candidates.len()
        )
    } else {
        format!(
            "읽기 전용 점검에서 근거가 확인된 상위 후보 {}건을 정리했어요. 소유자 1건 선택 전에는 변경하지 않아요.",
            candidates.len()
        )
    };

    let mut report = ImprovementCollectorReport {
        schema: REPORT_SCHEMA.to_string(),
        project_name: project_name.to_string(),
        as_of_ms,
        improvement_scope: report_scope,
        code_scope_globs: guard.code_scope_globs().to_vec(),
        read_only: true,
        skipped_notice,
        summary_ko,
        requires_owner_selection,
        max_candidates: MAX_CANDIDATES,
        signals,
        candidates,
        dropped_candidates,
        scope_boundary,
        markdown_summary: String::new(),
    };
    report.markdown_summary = render_markdown_summary(&report);
    report
}

pub fn has_valid_evidence(evidence: &[EvidenceRef]) -> bool {
    if evidence.is_empty() {
        return false;
    }
    evidence.iter().all(|e| match e.kind {
        EvidenceKind::FileLine | EvidenceKind::DocLine => {
            parse_file_line_ref(&e.reference).is_some()
        }
        EvidenceKind::RunId | EvidenceKind::Command => !e.reference.trim().is_empty(),
    })
}

fn all_evidence_verified(
    guard: &ScopeGuard,
    candidate_scope: CandidateScope,
    allow_artifacts: bool,
    evidence: &[EvidenceRef],
    ctx: &mut EvidenceVerificationContext,
    budget: &mut ByteBudget,
) -> bool {
    evidence.iter().all(|ev| match ev.kind {
        EvidenceKind::FileLine => {
            candidate_scope == CandidateScope::Coding
                && parse_file_line_ref(&ev.reference).is_some_and(|(path, line)| {
                    let allowed = if allow_artifacts {
                        guard.allows_code_or_artifact_file(path)
                    } else {
                        guard.allows_code_file(path)
                    };
                    allowed
                        && guard.verify_file_line_exists_cached(
                            path,
                            line,
                            budget,
                            &mut ctx.verified_line_counts,
                        )
                })
        }
        EvidenceKind::DocLine => {
            candidate_scope == CandidateScope::General
                && parse_file_line_ref(&ev.reference).is_some_and(|(path, line)| {
                    guard.allows_doc_file(path)
                        && guard.verify_file_line_exists_cached(
                            path,
                            line,
                            budget,
                            &mut ctx.verified_line_counts,
                        )
                })
        }
        EvidenceKind::RunId => match candidate_scope {
            CandidateScope::General => ctx.observed_general_run_ids.contains(&ev.reference),
            CandidateScope::Coding => ctx.observed_coding_run_ids.contains(&ev.reference),
        },
        EvidenceKind::Command => false,
    })
}

pub fn parse_file_line_ref(reference: &str) -> Option<(&str, usize)> {
    let (path, line_raw) = reference.rsplit_once(':')?;
    if path.is_empty() || path.contains('\\') || path.chars().any(char::is_control) {
        return None;
    }
    if line_raw.is_empty() || !line_raw.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let line_no = line_raw.parse::<usize>().ok()?;
    if line_no == 0 {
        return None;
    }
    Some((path, line_no))
}

pub fn render_markdown_summary(report: &ImprovementCollectorReport) -> String {
    match report.improvement_scope {
        ImprovementScope::General => render_general_markdown(report),
        ImprovementScope::Mixed | ImprovementScope::Coding => render_coding_markdown(report),
    }
}

fn render_general_markdown(report: &ImprovementCollectorReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "## 프로젝트 점검 요약");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- **점검 대상**: `{}` (읽기 전용, 원본 변경 0건)",
        report.project_name
    );
    let _ = writeln!(
        out,
        "- **채택 후보 수**: `{}/3`건 (제외: `{}`건)",
        report.candidates.len(),
        report.dropped_candidates.len()
    );
    if let Some(notice) = &report.skipped_notice {
        let _ = writeln!(out, "- **안내**: {notice}");
    }
    let _ = writeln!(out);

    if report.candidates.is_empty() {
        let _ = writeln!(out, "{EMPTY_CANDIDATES_SUMMARY_KO}");
    } else {
        let _ = writeln!(
            out,
            "| 순위 | 제안 제목 | 제안 종류 | 근거 강도 | 효과 | 노력 |"
        );
        let _ = writeln!(out, "|---|---|---|---|---|---|");
        for c in &report.candidates {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} |",
                c.rank,
                c.title,
                c.action_kind,
                c.evidence_strength.label_ko(),
                c.impact.label_ko(),
                c.effort.label_ko()
            );
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "### 제안 상세 (최대 3건)");
        for c in &report.candidates {
            let refs = c
                .evidence
                .iter()
                .map(|e| e.reference.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out);
            let _ = writeln!(
                out,
                "#### #{} {} ({})",
                c.rank,
                c.title,
                c.evidence_strength.label_ko()
            );
            let _ = writeln!(out, "- **효과**: {}", c.summary);
            let _ = writeln!(out, "- **확인한 근거**: `{refs}`");
            let _ = writeln!(out, "- **반증 확인**: 통과 — {}", c.refutation_note);
            let _ = writeln!(out, "- **확인 방법**: {}", c.verification);
            let _ = writeln!(out, "- **되돌리기**: {}", c.rollback);
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "### 확인한 범위와 확인하지 못한 범위");
    let _ = writeln!(out);
    let verified = if report.scope_boundary.verified_scope.is_empty() {
        "없음".to_string()
    } else {
        report.scope_boundary.verified_scope.join(" · ")
    };
    let unverified = if report.scope_boundary.unverified_scope.is_empty() {
        "없음".to_string()
    } else {
        report.scope_boundary.unverified_scope.join(" · ")
    };
    let _ = writeln!(out, "- **확인한 범위**: {verified}");
    let _ = writeln!(out, "- **확인하지 못한 범위**: {unverified}");

    if report.requires_owner_selection {
        let _ = writeln!(out);
        let _ = writeln!(out, "### 다음 행동 (1건 선택)");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "위 제안 중 **1건(번호)**을 골라 주시면 초안 결과물로 정리하겠습니다. 고르시기 전에는 아무것도 바꾸지 않습니다."
        );
    }
    out
}

fn render_coding_markdown(report: &ImprovementCollectorReport) -> String {
    let mut out = String::new();
    let scope_label = match report.improvement_scope {
        ImprovementScope::Mixed => "mixed",
        ImprovementScope::Coding => "coding",
        ImprovementScope::General => "general",
    };
    let globs_label = if report.code_scope_globs.is_empty() {
        "해당 없음".to_string()
    } else {
        report.code_scope_globs.join(", ")
    };

    let _ = writeln!(out, "## 프로젝트 개선 점검 요약");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- **점검 범위(`ImprovementScope`)**: `{scope_label}` (읽기 전용, 원본 변경 0건)"
    );
    let _ = writeln!(
        out,
        "- **코드 허용 범위(`codeScopeGlobs`)**: `{globs_label}`"
    );
    let _ = writeln!(
        out,
        "- **채택 후보 수**: `{}/3`건 (제외: `{}`건)",
        report.candidates.len(),
        report.dropped_candidates.len()
    );
    let _ = writeln!(out);

    if report.candidates.is_empty() {
        let _ = writeln!(out, "{EMPTY_CANDIDATES_SUMMARY_KO}");
    } else {
        let _ = writeln!(
            out,
            "| 순위 | 후보 제목 | 범위(`scope`) | 근거 강도 | 효과(Impact) | 노력/위험 |"
        );
        let _ = writeln!(out, "|---|---|---|---|---|---|");
        for c in &report.candidates {
            let c_scope = match c.scope {
                CandidateScope::General => "general",
                CandidateScope::Coding => "coding",
            };
            let _ = writeln!(
                out,
                "| {} | {} | `{c_scope}` | `{}` | `{}` | `{}` |",
                c.rank,
                c.title,
                c.evidence_strength.label_en(),
                c.impact.label_ko(),
                c.effort.label_ko()
            );
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "### 후보 상세 (최대 3건)");
        for c in &report.candidates {
            let c_scope = match c.scope {
                CandidateScope::General => "general",
                CandidateScope::Coding => "coding",
            };
            let refs = c
                .evidence
                .iter()
                .map(|e| e.reference.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out);
            let _ = writeln!(
                out,
                "#### #{} {} (`scope: {c_scope}`, `{}`)",
                c.rank,
                c.title,
                c.evidence_strength.label_en()
            );
            let _ = writeln!(out, "- **영향(`impact`)**: {}", c.summary);
            let _ = writeln!(out, "- **관측 근거(`evidence`)**: `{refs}`");
            let _ = writeln!(
                out,
                "- **반증 결과(`refutation`)**: `{}` — {}",
                c.refutation_verdict, c.refutation_note
            );
            let _ = writeln!(out, "- **검증 방법(`verification`)**: {}", c.verification);
            let _ = writeln!(out, "- **노력·위험(`effort/risk`)**: {}", c.rollback);
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "### 검증 경계 (`verifiedScope` / `unverifiedScope`)");
    let _ = writeln!(out);
    let verified = if report.scope_boundary.verified_scope.is_empty() {
        "없음".to_string()
    } else {
        report.scope_boundary.verified_scope.join(" · ")
    };
    let unverified = if report.scope_boundary.unverified_scope.is_empty() {
        "없음".to_string()
    } else {
        report.scope_boundary.unverified_scope.join(" · ")
    };
    let _ = writeln!(out, "- **`verifiedScope`**: {verified}");
    let _ = writeln!(out, "- **`unverifiedScope`**: {unverified}");

    if report.requires_owner_selection {
        let _ = writeln!(out);
        let _ = writeln!(out, "### 다음 행동 (소유자 1건 선택)");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "위 후보 중 **1건(번호)**을 선택해 주시면 승인 절차를 거쳐 진행하겠습니다. 선택 전에는 원본을 바꾸지 않습니다."
        );
    }
    out
}

pub fn render_offline_html(report: &ImprovementCollectorReport) -> String {
    let title = if report.improvement_scope == ImprovementScope::General {
        "프로젝트 점검 리포트"
    } else {
        "프로젝트 개선 리포트"
    };
    let mut cards_html = String::new();
    if report.candidates.is_empty() {
        let _ = write!(
            cards_html,
            "<p class=\"meta\">{EMPTY_CANDIDATES_SUMMARY_KO}</p>"
        );
    } else {
        for c in &report.candidates {
            let badge_class = match c.evidence_strength.label_en() {
                "Strong" => "badge badge-strong",
                "Worth exploring" => "badge badge-worth",
                _ => "badge badge-spec",
            };
            let badge_text = if report.improvement_scope == ImprovementScope::General {
                c.evidence_strength.label_ko()
            } else {
                c.evidence_strength.label_en()
            };
            let refs = c
                .evidence
                .iter()
                .map(|e| safe_html(&e.reference))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(
                cards_html,
                "<article class=\"panel\"><div class=\"card-head\"><h3>#{} {}</h3><span class=\"{badge_class}\">{}</span></div><p class=\"meta\">근거: <code>{refs}</code></p><p>{}</p></article>",
                c.rank,
                safe_html(&c.title),
                safe_html(badge_text),
                safe_html(&c.summary),
            );
        }
    }
    let verified_items = report
        .scope_boundary
        .verified_scope
        .iter()
        .map(|s| format!("<li>{}</li>", safe_html(s)))
        .collect::<String>();
    let unverified_items = report
        .scope_boundary
        .unverified_scope
        .iter()
        .map(|s| format!("<li>{}</li>", safe_html(s)))
        .collect::<String>();
    let (v_title, u_title) = if report.improvement_scope == ImprovementScope::General {
        ("확인한 범위", "확인하지 못한 범위")
    } else {
        ("verifiedScope", "unverifiedScope")
    };
    format!(
        "<!DOCTYPE html><html lang=\"ko\"><head><meta charset=\"utf-8\" /><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" /><title>{title}</title><style>:root{{color-scheme:light dark;--bg:#f6f7f9;--card:#fff;--ink:#171a1f;--muted:#596373;--line:#d8dee6;--strong-bg:#e6f4ea;--strong-ink:#137333;--worth-bg:#fef7e0;--worth-ink:#8a5300;--spec-bg:#eef2ff;--spec-ink:#3949ab}}body{{margin:0;padding:24px;font-family:-apple-system,BlinkMacSystemFont,sans-serif;background:var(--bg);color:var(--ink)}}.wrap{{max-width:960px;margin:0 auto;display:grid;gap:16px}}.panel{{background:var(--card);border:1px solid var(--line);border-radius:12px;padding:18px 20px}}.meta{{color:var(--muted);font-size:13px}}.card-head{{display:flex;justify-content:space-between;align-items:center;gap:8px}}.badge{{padding:2px 10px;border-radius:999px;font-size:12px;font-weight:600}}.badge-strong{{background:var(--strong-bg);color:var(--strong-ink)}}.badge-worth{{background:var(--worth-bg);color:var(--worth-ink)}}.badge-spec{{background:var(--spec-bg);color:var(--spec-ink)}}</style></head><body><main class=\"wrap\"><section class=\"panel\"><h1>{title}</h1><p class=\"meta\">대상: {} · 읽기 전용 (원본 변경 0건) · 후보: {}/3건</p></section><section class=\"panel\"><h2>후보 목록 (최대 3건)</h2>{cards_html}</section><section class=\"panel\"><h3>{v_title}</h3><ul>{verified_items}</ul><h3>{u_title}</h3><ul>{unverified_items}</ul></section></main></body></html>",
        safe_html(&report.project_name),
        report.candidates.len(),
    )
}

fn safe_html(raw: &str) -> String {
    escape_html(&strip_external_urls(raw))
}

fn strip_external_urls(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = find_url_scheme_start(rest) {
        out.push_str(&rest[..idx]);
        let after_scheme = &rest[idx..];
        let end = after_scheme
            .find(|c: char| {
                c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | ',' | ';' | '<')
            })
            .unwrap_or(after_scheme.len());
        out.push_str("[외부 주소 제외]");
        rest = &after_scheme[end..];
    }
    out.push_str(rest);
    out
}

fn find_url_scheme_start(s: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    match (lower.find("http://"), lower.find("https://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
