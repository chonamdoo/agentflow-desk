use std::sync::Arc;

use desk_protocol::{
    AfRunUsageRow, AfRunUsageSummary, AfTaskUsageRow, ProviderRegistry, TokenCountsSummary,
    UsageBreakdownResponse, UsageBucket, UsageBudget, UsageBudgetEntry, UsageBudgetsResponse,
    UsageLimitsResponse, UsageRateLimitWindowRecord, UsageReportResponse,
};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::reports_pane::{ReportsPane, ReportsPaneCallbacks};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["reports_pane.rs"];
const LONG_PROJECT_NAME: &str =
    "매우긴프로젝트이름-글로벌결제및보안정산자동검증파이프라인-20261208";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ReportsPane, SOURCES;
    "typical", Typical, typical, || sv(&["사용량 · 리포트", "일별 추이 및 세부 내역"]), None;
    "empty", Empty, empty, || sv(&["사용량 · 리포트"]), None;
    "dense", Dense, dense, || sv(&["사용량 · 리포트", "일별 추이 및 세부 내역", "예산 · 알림"]), None;
    "english", Dense, english, || sv(&["Usage & reports", "Daily trend and breakdown", "Budgets & alerts", "!text:사용량 · 리포트", "!text:예산 · 알림"]), None;
    "blocked", Blocked, blocked, || sv(&["사용량 · 리포트", "리포트를 불러오지 못했습니다: 리포트 데이터를 불러오지 못했습니다."]), None;
    "long-text", LongText, long_text, || sv(&["사용량 · 리포트", "매우긴프로젝트이름-글로벌결제및보안정산자동검증파이프라인-2026…"]), None;
);

fn noop_callbacks() -> ReportsPaneCallbacks {
    ReportsPaneCallbacks {
        on_load_report: Arc::new(|_, _| {}),
        on_load_breakdown: Arc::new(|_, _| {}),
        on_load_limits: Arc::new(|| {}),
        on_load_budgets: Arc::new(|_, _| {}),
        on_load_settings: Arc::new(|_| {}),
        on_save_settings: Arc::new(|_, _| {}),
        on_load_session: Arc::new(|_, _, _| {}),
        on_load_project: Arc::new(|_, _| {}),
        on_export_csv: Arc::new(|_| {}),
        on_open_session: Arc::new(|_| {}),
        on_back_to_settings: Arc::new(|| {}),
    }
}

fn counts(total_tokens: i64, cost_usd: f64, turns: i64) -> TokenCountsSummary {
    TokenCountsSummary {
        input_tokens: total_tokens / 2,
        output_tokens: total_tokens / 4,
        cache_read_tokens: total_tokens / 4,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        display_output_tokens: None,
        total_tokens,
        unknown_token_turns: 0,
        cost_usd,
        known_cost_usd: Some(cost_usd),
        resolved_cost_usd: Some(cost_usd),
        cost_status: "known".to_string(),
        unpriced_turns: 0,
        turns,
    }
}

fn bucket(key: &str, label: &str, total_tokens: i64, cost_usd: f64, turns: i64) -> UsageBucket {
    UsageBucket {
        key: key.to_string(),
        label: label.to_string(),
        totals: counts(total_tokens, cost_usd, turns),
    }
}

fn build_pane(
    fx: &mut FixtureCx,
    report: Option<UsageReportResponse>,
    breakdown: Option<UsageBreakdownResponse>,
    limits: Option<UsageLimitsResponse>,
    budgets: Option<UsageBudgetsResponse>,
    report_error: Option<String>,
) -> GalleryView {
    build_pane_in(
        fx,
        NaraDisplayLang::Ko,
        report,
        breakdown,
        limits,
        budgets,
        report_error,
    )
}

fn build_pane_in(
    fx: &mut FixtureCx,
    lang: NaraDisplayLang,
    report: Option<UsageReportResponse>,
    breakdown: Option<UsageBreakdownResponse>,
    limits: Option<UsageLimitsResponse>,
    budgets: Option<UsageBudgetsResponse>,
    report_error: Option<String>,
) -> GalleryView {
    let theme = fx.theme;
    let entity = fx.app.new(|cx| {
        let mut pane = ReportsPane::new(cx, noop_callbacks());
        pane.display_lang = lang;
        pane.set_theme_mode(theme, cx);
        pane.set_registry(ProviderRegistry::default());
        pane.seed_preview_dates_and_data(
            "2026-11-09".to_string(),
            "2026-12-08".to_string(),
            540,
            report,
            breakdown,
            limits,
            budgets,
            report_error,
            cx,
        );
        pane
    });
    Box::new(move || div().size_full().child(entity.clone()).into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        Some(UsageReportResponse {
            from: "2026-11-09".to_string(),
            to: "2026-12-08".to_string(),
            days: vec!["2026-12-07".to_string(), "2026-12-08".to_string()],
            has_totals: true,
            totals: counts(120_000, 1.84, 14),
            previous_totals: TokenCountsSummary::default(),
            series: Default::default(),
            top_sessions: Vec::new(),
            by_day: vec![
                bucket("2026-12-07", "2026-12-07", 50_000, 0.72, 6),
                bucket("2026-12-08", "2026-12-08", 70_000, 1.12, 8),
            ],
            by_provider: vec![bucket("codex", "Codex", 120_000, 1.84, 14)],
            by_model: vec![bucket("gpt-5", "gpt-5", 120_000, 1.84, 14)],
            by_project: vec![bucket("proj-1", "AgentFlow Desk", 120_000, 1.84, 14)],
            ..Default::default()
        }),
        Some(UsageBreakdownResponse {
            group_by: "provider".to_string(),
            from: "2026-11-09".to_string(),
            to: "2026-12-08".to_string(),
            totals: counts(120_000, 1.84, 14),
            buckets: vec![bucket("codex", "Codex", 120_000, 1.84, 14)],
            af_runs: vec![AfRunUsageRow {
                af_run: "run-typical-1".to_string(),
                af_task: Some("task-auth".to_string()),
                completed: true,
                run_state: Some("DONE".to_string()),
                total_tokens: 120_000,
                cost_usd: Some(1.84),
                known_cost_usd: 1.84,
                turns: 14,
                sessions: 2,
                ..Default::default()
            }],
            af_tasks: vec![AfTaskUsageRow {
                af_run: "run-typical-1".to_string(),
                af_task: "task-auth".to_string(),
                af_runs: vec!["run-typical-1".to_string()],
                completed: true,
                runs: 1,
                completed_runs: 1,
                total_tokens: 120_000,
                cost_usd: Some(1.84),
                known_cost_usd: 1.84,
                turns: 14,
                sessions: 2,
                ..Default::default()
            }],
            af_run_summary: Some(AfRunUsageSummary {
                total_runs: 1,
                completed_runs: 1,
                total_tasks: 1,
                completed_tasks: 1,
                total_tokens: 120_000,
                completed_run_tokens: 120_000,
                completed_task_tokens: 120_000,
                tokens_per_completed_run: Some(120_000.0),
                tokens_per_completed_task: Some(120_000.0),
                cost_usd: Some(1.84),
                known_cost_usd: 1.84,
                turns: 14,
                sessions: 2,
                ..Default::default()
            }),
        }),
        None,
        None,
        None,
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        Some(UsageReportResponse {
            from: "2026-11-09".to_string(),
            to: "2026-12-08".to_string(),
            ..Default::default()
        }),
        None,
        None,
        None,
        None,
    )
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    dense_in(fx, NaraDisplayLang::Ko)
}

fn english(fx: &mut FixtureCx) -> GalleryView {
    dense_in(fx, NaraDisplayLang::En)
}

fn dense_in(fx: &mut FixtureCx, lang: NaraDisplayLang) -> GalleryView {
    build_pane_in(
        fx,
        lang,
        Some(UsageReportResponse {
            from: "2026-11-09".to_string(),
            to: "2026-12-08".to_string(),
            has_totals: true,
            totals: counts(680_000, 11.45, 72),
            by_day: vec![
                bucket("2026-12-05", "2026-12-05", 140_000, 2.15, 16),
                bucket("2026-12-06", "2026-12-06", 180_000, 3.05, 19),
                bucket("2026-12-07", "2026-12-07", 170_000, 2.95, 18),
                bucket("2026-12-08", "2026-12-08", 190_000, 3.30, 19),
            ],
            by_provider: vec![
                bucket("codex", "Codex", 400_000, 6.80, 42),
                bucket("claude", "Claude", 280_000, 4.65, 30),
            ],
            by_model: vec![
                bucket("gpt-5", "gpt-5", 400_000, 6.80, 42),
                bucket("claude-opus-4-6", "claude-opus-4-6", 280_000, 4.65, 30),
            ],
            by_project: vec![bucket("proj-1", "AgentFlow Desk", 680_000, 11.45, 72)],
            ..Default::default()
        }),
        Some(UsageBreakdownResponse {
            group_by: "provider".to_string(),
            from: "2026-11-09".to_string(),
            to: "2026-12-08".to_string(),
            totals: counts(680_000, 11.45, 72),
            buckets: vec![
                bucket("codex", "Codex", 400_000, 6.80, 42),
                bucket("claude", "Claude", 280_000, 4.65, 30),
            ],
            af_runs: vec![
                AfRunUsageRow {
                    af_run: "run-dense-1".to_string(),
                    af_task: Some("task-core".to_string()),
                    completed: true,
                    run_state: Some("DONE".to_string()),
                    total_tokens: 400_000,
                    cost_usd: Some(6.80),
                    known_cost_usd: 6.80,
                    turns: 42,
                    sessions: 3,
                    ..Default::default()
                },
                AfRunUsageRow {
                    af_run: "run-dense-unpriced".to_string(),
                    af_task: Some("task-local".to_string()),
                    completed: false,
                    run_state: Some("WORKING".to_string()),
                    total_tokens: 280_000,
                    cost_usd: None,
                    known_cost_usd: 0.0,
                    unpriced_turns: 30,
                    turns: 30,
                    sessions: 2,
                    ..Default::default()
                },
            ],
            af_tasks: vec![],
            af_run_summary: Some(AfRunUsageSummary {
                total_runs: 2,
                completed_runs: 1,
                total_tasks: 2,
                completed_tasks: 1,
                total_tokens: 680_000,
                completed_run_tokens: 400_000,
                completed_task_tokens: 400_000,
                tokens_per_completed_run: Some(400_000.0),
                tokens_per_completed_task: Some(400_000.0),
                cost_usd: None,
                known_cost_usd: 6.80,
                unpriced_turns: 30,
                turns: 72,
                sessions: 5,
                ..Default::default()
            }),
        }),
        Some(UsageLimitsResponse {
            windows: vec![UsageRateLimitWindowRecord {
                account_id: "acct-1".to_string(),
                provider: "codex".to_string(),
                window_id: "5h".to_string(),
                status: "ok".to_string(),
                used_percent: Some(42.0),
                observed_at: "2026-12-08T09:00:00Z".to_string(),
                ..Default::default()
            }],
        }),
        Some(UsageBudgetsResponse {
            budgets: vec![UsageBudgetEntry {
                budget: UsageBudget {
                    id: "budget-1".to_string(),
                    project_id: None,
                    period: "monthly".to_string(),
                    limit_usd: 50.0,
                    warn_at_percent: 80,
                    enabled: true,
                },
                period_start: Some("2026-12-01".to_string()),
                spent_usd: Some(11.45),
                percent: Some(22.9),
                state: Some("ok".to_string()),
            }],
        }),
        None,
    )
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        None,
        None,
        None,
        None,
        Some("리포트 데이터를 불러오지 못했습니다.".to_string()),
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        Some(UsageReportResponse {
            from: "2026-11-09".to_string(),
            to: "2026-12-08".to_string(),
            has_totals: true,
            totals: counts(210_000, 3.60, 21),
            by_day: vec![bucket("2026-12-08", "2026-12-08", 210_000, 3.60, 21)],
            by_provider: vec![bucket(
                LONG_PROJECT_NAME,
                LONG_PROJECT_NAME,
                210_000,
                3.60,
                21,
            )],
            by_model: vec![bucket("gpt-5", "gpt-5", 210_000, 3.60, 21)],
            by_project: vec![bucket("proj-long", LONG_PROJECT_NAME, 210_000, 3.60, 21)],
            ..Default::default()
        }),
        Some(UsageBreakdownResponse {
            group_by: "provider".to_string(),
            from: "2026-11-09".to_string(),
            to: "2026-12-08".to_string(),
            totals: counts(210_000, 3.60, 21),
            buckets: vec![bucket(
                LONG_PROJECT_NAME,
                LONG_PROJECT_NAME,
                210_000,
                3.60,
                21,
            )],
            ..Default::default()
        }),
        None,
        None,
        None,
    )
}
