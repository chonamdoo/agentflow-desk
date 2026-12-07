#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/global_search_modal.rs"]
mod global_search_modal;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/reports_pane.rs"]
mod reports_pane;
#[path = "../src/schedule_pane.rs"]
mod schedule_pane;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

mod bots_pane {
    pub type LayoutProbe = std::sync::Arc<
        std::sync::Mutex<std::collections::BTreeMap<&'static str, gpui::Bounds<gpui::Pixels>>>,
    >;
}

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use desk_protocol::{
    ServerTranscriptSearchHit, SnippetPart, TokenCountsSummary, UsageBreakdownDimension,
    UsageBucket, UsageBudget, UsageBudgetEntry, UsageModelPrice, UsageRateLimitWindowRecord,
    UsageReportResponse,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, ScrollHandle, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};

use crate::global_search_modal::{
    GlobalSearchRenderSnapshot, SearchProjectOption, SearchSessionMeta,
    render_global_search_surface,
};
use crate::reports_pane::{
    ReportChartMetric, ReportProjectOption, ReportRangePreset, ReportsRenderSnapshot,
    render_reports_inner, render_reports_surface,
};
use crate::theme::{ThemeMode, ThemePalette};

const VIEWPORTS: [(f32, f32); 3] = [(900.0, 640.0), (1024.0, 700.0), (1280.0, 800.0)];

fn make_search_fixture(
    hit_count: usize,
) -> (
    Vec<SearchProjectOption>,
    Vec<String>,
    HashMap<String, SearchSessionMeta>,
    Vec<ServerTranscriptSearchHit>,
) {
    let projects = vec![
        SearchProjectOption {
            id: "p-1".to_string(),
            name: "AgentFlow Core".to_string(),
        },
        SearchProjectOption {
            id: "p-2".to_string(),
            name: "긴프로젝트이름-모바일-데스크톱-통합".to_string(),
        },
        SearchProjectOption {
            id: "p-3".to_string(),
            name: "QA Runner".to_string(),
        },
    ];
    let providers = vec![
        "claude".to_string(),
        "codex".to_string(),
        "gemini".to_string(),
    ];
    let mut sessions = HashMap::new();
    sessions.insert(
        "s-1".to_string(),
        SearchSessionMeta {
            id: "s-1".to_string(),
            title: "한국어 다중 줄바꿈 스니펫 및 검색 결과 카드 레이아웃 검증 세션".to_string(),
            project_id: Some("p-1".to_string()),
            provider: "claude".to_string(),
            role: "agent".to_string(),
            status: "idle".to_string(),
            archived: false,
        },
    );
    sessions.insert(
        "s-2".to_string(),
        SearchSessionMeta {
            id: "s-2".to_string(),
            title: "비용 리포트 및 예산 초과 알림 검토".to_string(),
            project_id: Some("p-2".to_string()),
            provider: "codex".to_string(),
            role: "pm".to_string(),
            status: "completed".to_string(),
            archived: true,
        },
    );

    let mut hits = Vec::with_capacity(hit_count);
    for ix in 0..hit_count {
        let sid = if ix % 2 == 0 { "s-1" } else { "s-2" };
        hits.push(ServerTranscriptSearchHit {
            session_id: sid.to_string(),
            thread_id: format!("t-{ix}"),
            item_id: format!("i-{ix}"),
            anchor_item_id: format!("a-{ix}"),
            kind: if ix % 3 == 0 {
                "tool_call".to_string()
            } else {
                "assistant_message".to_string()
            },
            tool_kind: if ix % 3 == 0 {
                Some("command".to_string())
            } else {
                None
            },
            snippet: format!(
                "결과 #{ix}: 검색어 하이라이트와 긴 한국어 설명 문장이 좁은 900x640 창에서도 카드 밖으로 넘치지 않고 자연스럽게 줄바꿈되는지 확인합니다."
            ),
            snippet_parts: vec![
                SnippetPart {
                    text: format!("결과 #{ix}: "),
                    is_match: false,
                },
                SnippetPart {
                    text: "검색어".to_string(),
                    is_match: true,
                },
                SnippetPart {
                    text: " 하이라이트와 긴 한국어 설명 문장이 좁은 900x640 창에서도 카드 밖으로 넘치지 않고 자연스럽게 줄바꿈되는지 확인합니다.".to_string(),
                    is_match: false,
                },
            ],
            created_at: "2026-11-30T08:15:00Z".to_string(),
        });
    }
    (projects, providers, sessions, hits)
}

fn make_reports_fixture(
    populated: bool,
) -> (
    Vec<ReportProjectOption>,
    UsageReportResponse,
    Vec<UsageRateLimitWindowRecord>,
    Vec<UsageBudgetEntry>,
    Vec<UsageModelPrice>,
) {
    let projects = vec![
        ReportProjectOption {
            id: "p-1".to_string(),
            name: "AgentFlow Core".to_string(),
        },
        ReportProjectOption {
            id: "p-2".to_string(),
            name: "Desk GPUI Client".to_string(),
        },
    ];
    if !populated {
        return (
            projects,
            UsageReportResponse {
                from: "2026-11-01".to_string(),
                to: "2026-11-30".to_string(),
                ..Default::default()
            },
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
    }

    let by_day: Vec<UsageBucket> = (1..=14)
        .map(|d| UsageBucket {
            key: format!("2026-11-{d:02}"),
            label: format!("2026-11-{d:02}"),
            totals: TokenCountsSummary {
                input_tokens: 15_000 * d,
                output_tokens: 6_000 * d,
                cache_read_tokens: 30_000 * d,
                cache_write_tokens: 4_000 * d,
                reasoning_tokens: 1_500 * d,
                total_tokens: 56_500 * d,
                cost_usd: 1.35 * (d as f64),
                turns: 3 * d,
            },
        })
        .collect();

    let by_provider = vec![
        UsageBucket {
            key: "claude".to_string(),
            label: "claude".to_string(),
            totals: TokenCountsSummary {
                total_tokens: 3_900_000,
                cost_usd: 94.5,
                turns: 180,
                ..Default::default()
            },
        },
        UsageBucket {
            key: "codex".to_string(),
            label: "codex".to_string(),
            totals: TokenCountsSummary {
                total_tokens: 2_032_500,
                cost_usd: 47.25,
                turns: 135,
                ..Default::default()
            },
        },
    ];

    let report = UsageReportResponse {
        from: "2026-11-01".to_string(),
        to: "2026-11-30".to_string(),
        totals: TokenCountsSummary {
            input_tokens: 1_575_000,
            output_tokens: 630_000,
            cache_read_tokens: 3_150_000,
            cache_write_tokens: 420_000,
            reasoning_tokens: 157_500,
            total_tokens: 5_932_500,
            cost_usd: 141.75,
            turns: 315,
        },
        by_day,
        by_provider,
        by_model: Vec::new(),
        by_project: Vec::new(),
    };

    let limits = vec![
        UsageRateLimitWindowRecord {
            account_id: "acct-claude-1".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "ok".to_string(),
            used_percent: Some(48.0),
            used_percent_at: Some("2026-11-30T08:00:00Z".to_string()),
            resets_at: Some("2026-11-30T11:30:00Z".to_string()),
            observed_at: "2026-11-30T08:00:00Z".to_string(),
            session_id: None,
            stale: false,
        },
        UsageRateLimitWindowRecord {
            account_id: "acct-codex-1".to_string(),
            provider: "codex".to_string(),
            window_id: "weekly".to_string(),
            status: "warning".to_string(),
            used_percent: Some(89.0),
            used_percent_at: Some("2026-11-30T08:00:00Z".to_string()),
            resets_at: Some("2026-12-03T00:00:00Z".to_string()),
            observed_at: "2026-11-30T08:00:00Z".to_string(),
            session_id: None,
            stale: false,
        },
    ];

    let budgets = vec![
        UsageBudgetEntry {
            budget: UsageBudget {
                id: "b-1".to_string(),
                project_id: None,
                period: "monthly".to_string(),
                limit_usd: 200.0,
                warn_at_percent: 80,
                enabled: true,
            },
            period_start: Some("2026-11-01".to_string()),
            spent_usd: Some(141.75),
            percent: Some(70.8),
            state: Some("ok".to_string()),
        },
        UsageBudgetEntry {
            budget: UsageBudget {
                id: "b-2".to_string(),
                project_id: Some("p-1".to_string()),
                period: "daily".to_string(),
                limit_usd: 15.0,
                warn_at_percent: 80,
                enabled: true,
            },
            period_start: Some("2026-11-30".to_string()),
            spent_usd: Some(13.2),
            percent: Some(88.0),
            state: Some("warning".to_string()),
        },
        UsageBudgetEntry {
            budget: UsageBudget {
                id: "b-3".to_string(),
                project_id: None,
                period: "daily".to_string(),
                limit_usd: 5.0,
                warn_at_percent: 80,
                enabled: false,
            },
            period_start: Some("2026-11-30".to_string()),
            spent_usd: Some(18.4),
            percent: Some(368.0),
            state: Some("ok".to_string()),
        },
    ];

    let prices = vec![UsageModelPrice {
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        label: Some("Sonnet 5.5".to_string()),
        input_per_m_tok: 2.0,
        output_per_m_tok: 10.0,
        cache_read_per_m_tok: 0.1,
        cache_write_per_m_tok: 2.5,
        as_of: "2026-11-01".to_string(),
        source_url: None,
    }];

    (projects, report, limits, budgets, prices)
}

fn measure_search_modal(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    hit_count: usize,
    query: &str,
    palette: &'static ThemePalette,
) -> Result<(), String> {
    let (projects, providers, sessions, hits) = make_search_fixture(hit_count);
    let empty_registry = desk_protocol::ProviderRegistry::default();
    let snap = GlobalSearchRenderSnapshot {
        registry: &empty_registry,
        query,
        executed_query: "검색어",
        projects: &projects,
        providers: &providers,
        sessions: &sessions,
        project_filter: None,
        provider_filter: None,
        kind_filter: None,
        hits: &hits,
        selected_index: 0,
        loading: false,
        loading_more: false,
        next_cursor: None,
        error: None,
    };

    let modal_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let modal_children: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let modal_bounds_cap = Rc::clone(&modal_bounds);
    let modal_children_cap = Rc::clone(&modal_children);
    let scroll_handle = ScrollHandle::new();

    let card = render_global_search_surface(&snap, &scroll_handle, None, palette)
        .on_children_prepainted(move |children, _, _| {
            *modal_children_cap.borrow_mut() = children;
        });

    let mut root = div()
        .w(px(win_w))
        .h(px(win_h))
        .p(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *modal_bounds_cap.borrow_mut() = Some(first);
            }
        })
        .child(card)
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(win_w)),
        AvailableSpace::Definite(px(win_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let mb = modal_bounds
        .borrow()
        .ok_or_else(|| "global search modal bounds were not captured".to_string())?;
    let children = modal_children.borrow().clone();
    let mw = f32::from(mb.size.width);
    let mh = f32::from(mb.size.height);
    if mw > win_w + 1.0 || mh > win_h + 1.0 {
        return Err(format!(
            "search modal overflowed {win_w}x{win_h}: measured {mw:.1}x{mh:.1}"
        ));
    }
    if children.len() != 4 {
        return Err(format!(
            "expected 4 modal sections (header, filter, scroll, footer), got {}",
            children.len()
        ));
    }
    for (ix, child) in children.iter().enumerate() {
        let cl = f32::from(child.left());
        let cr = f32::from(child.right());
        let ch = f32::from(child.size.height);
        if cl < f32::from(mb.left()) - 1.5 || cr > f32::from(mb.right()) + 1.5 {
            return Err(format!(
                "search modal child {ix} clipped horizontally at {win_w}x{win_h}: child=[{cl:.1},{cr:.1}] modal=[{:.1},{:.1}]",
                f32::from(mb.left()),
                f32::from(mb.right())
            ));
        }
        if ch <= 0.0 {
            return Err(format!(
                "search modal child {ix} collapsed height={ch:.1} at {win_w}x{win_h}"
            ));
        }
    }
    println!(
        "SEARCH  {:<5} hits={:<2} @ {:4.0}x{:3.0} -> modal={mw:5.1}x{mh:5.1} sections={}",
        palette.mode.label(),
        hit_count,
        win_w,
        win_h,
        children.len()
    );
    Ok(())
}

fn measure_reports_pane(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    populated: bool,
    palette: &'static ThemePalette,
) -> Result<(), String> {
    let pane_w = (win_w - 260.0).max(320.0);
    let pane_h = (win_h - 82.0).max(320.0);
    let (projects, report, limits, budgets, prices) = make_reports_fixture(populated);
    let accounts = [
        reports_pane::ReportQuotaAccount {
            id: "acct-claude-1".into(),
            label: "개인".into(),
            provider: "claude".into(),
            subscribed: true,
        },
        reports_pane::ReportQuotaAccount {
            id: "acct-claude-2".into(),
            label: "회사".into(),
            provider: "claude".into(),
            subscribed: true,
        },
    ];
    let empty_registry = desk_protocol::ProviderRegistry::default();
    let snap = ReportsRenderSnapshot {
        registry: &empty_registry,
        from_date: "2026-11-01",
        to_date: "2026-11-30",
        preset: ReportRangePreset::ThirtyDays,
        dimension: UsageBreakdownDimension::Provider,
        metric: ReportChartMetric::Cost,
        projects: &projects,
        selected_project_id: None,
        selected_day: if populated { Some("2026-11-30") } else { None },
        report: &report,
        buckets: &report.by_provider,
        limits: &limits,
        quota_accounts: if populated { &accounts } else { &[] },
        budgets: &budgets,
        bundled_prices: &prices,
        rate_limit_warn_percent: 85,
    };

    let pane_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let pane_bounds_cap = Rc::clone(&pane_bounds);
    let scroll_handle = ScrollHandle::new();
    let surface = render_reports_surface(&snap, &scroll_handle, None, palette);
    let mut surface_root = div()
        .w(px(pane_w))
        .h(px(pane_h))
        .flex()
        .flex_col()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *pane_bounds_cap.borrow_mut() = Some(first);
            }
        })
        .child(surface)
        .into_any_element();

    let available_pane = size(
        AvailableSpace::Definite(px(pane_w)),
        AvailableSpace::Definite(px(pane_h)),
    );
    surface_root.prepaint_as_root(point(px(0.0), px(0.0)), available_pane, window, cx);

    let pb = pane_bounds
        .borrow()
        .ok_or_else(|| "reports surface bounds were not captured".to_string())?;
    if f32::from(pb.size.width) > pane_w + 1.0 || f32::from(pb.size.height) > pane_h + 1.0 {
        return Err(format!(
            "reports surface overflowed center pane {pane_w}x{pane_h}: {:.1}x{:.1}",
            f32::from(pb.size.width),
            f32::from(pb.size.height)
        ));
    }

    let inner_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let inner_children: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let inner_bounds_cap = Rc::clone(&inner_bounds);
    let inner_children_cap = Rc::clone(&inner_children);

    let inner =
        render_reports_inner(&snap, None, palette).on_children_prepainted(move |children, _, _| {
            *inner_children_cap.borrow_mut() = children;
        });

    let mut inner_host = div()
        .w(px(pane_w))
        .px(px(20.0))
        .py(px(20.0))
        .flex()
        .justify_center()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *inner_bounds_cap.borrow_mut() = Some(first);
            }
        })
        .child(inner)
        .into_any_element();

    let available_inner = size(
        AvailableSpace::Definite(px(pane_w)),
        AvailableSpace::Definite(px(3000.0)),
    );
    inner_host.prepaint_as_root(point(px(0.0), px(0.0)), available_inner, window, cx);

    let ib = inner_bounds
        .borrow()
        .ok_or_else(|| "reports inner column bounds were not captured".to_string())?;
    let children = inner_children.borrow().clone();
    let iw = f32::from(ib.size.width);
    let ih = f32::from(ib.size.height);
    if iw > pane_w - 39.0 {
        return Err(format!(
            "reports inner width {iw:.1} exceeded padded pane width {:.1}",
            pane_w - 40.0
        ));
    }
    if children.len() != 7 {
        return Err(format!(
            "expected 7 reports sections, got {}",
            children.len()
        ));
    }
    for (ix, child) in children.iter().enumerate() {
        let cl = f32::from(child.left());
        let cr = f32::from(child.right());
        let ch = f32::from(child.size.height);
        if cl < f32::from(ib.left()) - 1.5 || cr > f32::from(ib.right()) + 1.5 {
            return Err(format!(
                "reports section {ix} clipped horizontally at {win_w}x{win_h}: child=[{cl:.1},{cr:.1}] inner=[{:.1},{:.1}]",
                f32::from(ib.left()),
                f32::from(ib.right())
            ));
        }
        if ch <= 0.0 {
            return Err(format!(
                "reports section {ix} collapsed height={ch:.1} at {win_w}x{win_h}"
            ));
        }
    }
    let last_bottom = f32::from(children.last().unwrap().bottom());
    let expected_bottom = f32::from(ib.bottom());
    if (expected_bottom - last_bottom).abs() > 1.5 {
        return Err(format!(
            "reports inner container bottom mismatch at {win_w}x{win_h}: inner_bottom={expected_bottom:.1} last_bottom={last_bottom:.1}"
        ));
    }
    println!(
        "REPORTS {:<5} data={} @ {:4.0}x{:3.0} (center={pane_w:.0}x{pane_h:.0}) -> inner={iw:5.1}x{ih:6.1} bottom_delta={:.2}",
        palette.mode.label(),
        if populated { "full " } else { "empty" },
        win_w,
        win_h,
        (expected_bottom - last_bottom).abs()
    );
    Ok(())
}

fn measure_narrow_quota_card(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
) -> Result<(), String> {
    let accounts = [reports_pane::ReportQuotaAccount {
        id: "team-a".into(),
        label: "회사".into(),
        provider: "codex".into(),
        subscribed: true,
    }];
    let width = px(172.0);
    let bounds = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&bounds);
    let empty_registry = desk_protocol::ProviderRegistry::default();
    let grid = reports_pane::render_quota_grid(&empty_registry, &[], &accounts, 85, palette)
        .on_children_prepainted(move |children, _, _| *captured.borrow_mut() = children);
    let mut host = div().w(width).child(grid).into_any_element();
    host.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
        window,
        cx,
    );
    let cards = bounds.borrow();
    if cards.len() != 1
        || cards[0].left() < px(0.0)
        || cards[0].right() > width
        || cards[0].size.width != width
        || cards[0].size.height <= px(0.0)
    {
        return Err(format!("narrow unobserved subscription quota: {cards:?}"));
    }
    Ok(())
}

fn measure_shell_quota(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
) -> Result<(), String> {
    for (pct, status, reset, width) in [
        (Some(0), Some("없음"), Some("12/3 00:00"), 250.0),
        (Some(45), None, None, 120.0),
        (None, Some("최신 한도 미확인"), None, 150.0),
    ] {
        let bounds = Rc::new(RefCell::new(Vec::new()));
        let captured = Rc::clone(&bounds);
        let row = ui_components::render_shell_quota_window(
            "주간".into(),
            pct,
            status,
            reset,
            20.0,
            palette.done,
            palette,
        )
        .on_children_prepainted(move |children, _, _| *captured.borrow_mut() = children);
        let mut host = div()
            .flex()
            .w(px(width))
            .h(px(24.0))
            .font_family(theme::MONO_FONT_FAMILY)
            .text_size(px(10.0))
            .items_center()
            .child(row)
            .into_any_element();
        host.prepaint_as_root(
            point(px(0.0), px(0.0)),
            size(
                AvailableSpace::Definite(px(width)),
                AvailableSpace::Definite(px(24.0)),
            ),
            window,
            cx,
        );
        let children = bounds.borrow();
        let expected = 1
            + usize::from(pct.is_some()) * 2
            + usize::from(status.is_some())
            + usize::from(reset.is_some());
        if children.len() != expected
            || children.iter().any(|b| {
                b.size.width <= px(0.0) || b.right() > px(width + 1.0) || b.bottom() > px(25.0)
            })
            || children
                .windows(2)
                .any(|pair| pair[0].right() > pair[1].left())
        {
            return Err(format!(
                "shell quota geometry: {width}px, {pct:?}, {children:?}"
            ));
        }
        if pct.is_some() {
            let bar = children[2 + usize::from(status.is_some())];
            if bar.size != size(px(20.0), px(4.0)) {
                return Err(format!("quota meter geometry: {bar:?}"));
            }
        }
        println!(
            "QUOTA {} @ {width}px: {pct:?}, {} visible elements",
            palette.mode.label(),
            children.len()
        );
    }
    Ok(())
}

fn run_all_checks(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    let themes = [ThemeMode::Dark, ThemeMode::Light];
    let long_query = "https://example.com/very/long/unspaced/search/query/that/must/stay/clipped/inside/overflow_hidden_input_box";

    for mode in themes {
        let palette = ThemePalette::for_mode(mode);
        if let Err(err) = measure_shell_quota(window, cx, palette) {
            failures.push(err);
        }
        if let Err(err) = measure_narrow_quota_card(window, cx, palette) {
            failures.push(err);
        }
        for (win_w, win_h) in VIEWPORTS {
            for (hit_count, q) in [(0, ""), (4, "검색어"), (18, long_query)] {
                if let Err(err) =
                    measure_search_modal(window, cx, win_w, win_h, hit_count, q, palette)
                {
                    failures.push(err);
                }
            }
            for populated in [false, true] {
                if let Err(err) = measure_reports_pane(window, cx, win_w, win_h, populated, palette)
                {
                    failures.push(err);
                }
            }
        }
    }
    failures
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| run_all_checks(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!("search_reports_layout: all CoreText/Taffy checks passed");
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!(
                            "FAIL: unexpected panic during search/reports layout measurement"
                        );
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
