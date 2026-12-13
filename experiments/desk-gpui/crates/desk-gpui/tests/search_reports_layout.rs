use crate::reports_pane;
use crate::theme;
use crate::ui_components;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, ServerTranscriptSearchHit, ServerTranscriptSearchQuery,
    ServerTranscriptSearchResponse, SnippetPart, StartSessionOutcome, StartSessionRequest,
    TokenCountsSummary, UsageBreakdownDimension, UsageBucket, UsageBudget, UsageBudgetEntry,
    UsageModelPrice, UsageRateLimitWindowRecord, UsageReportResponse, WhenBusy,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AvailableSpace, Bounds, Context, Entity,
    EntityInputHandler, IntoElement, Keystroke, Modifiers, ParentElement, Pixels, Render,
    ScrollHandle, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};

use crate::global_search_modal::{
    DirectoryEntry, GlobalSearchCallbacks, GlobalSearchClickProbe, GlobalSearchModal,
    GlobalSearchRenderSnapshot, SearchAuthState, SearchErrorKind, SearchProjectOption,
    SearchSessionMeta, render_global_search_surface,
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
                ..Default::default()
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
            ..Default::default()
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
        include_archived: false,
        hits: &hits,
        selected_index: 0,
        loading: false,
        loading_more: false,
        next_cursor: (hit_count > 0).then_some("50"),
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
        af_runs: &[],
        af_tasks: &[],
        af_run_summary: None,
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

fn verify_project_picker(
    cx: &mut App,
    projects: &[desk_protocol::Project],
    expected_id: &str,
) -> Result<(), String> {
    for (mode, width, height) in [
        (ThemeMode::Light, 1440.0, 900.0),
        (ThemeMode::Dark, 900.0, 480.0),
    ] {
        let entries = crate::project_directory(projects, crate::ProjectPicker::Switch);
        if entries.len() != 100 {
            return Err(format!("expected 100 live projects, got {}", entries.len()));
        }
        let last = entries.last().expect("100 entries").id.clone();
        let picks = Rc::new(RefCell::new(Vec::<String>::new()));
        let callback = Rc::clone(&picks);
        let holder = Rc::new(RefCell::new(None));
        let output = Rc::clone(&holder);
        let picker = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(width), px(height)),
                    ))),
                    show: false,
                    focus: true,
                    ..Default::default()
                },
                move |_, cx| {
                    let entity = cx.new(|cx| {
                        let mut modal = GlobalSearchModal::new(
                            cx,
                            GlobalSearchCallbacks {
                                on_search: Arc::new(|_, _, _| {
                                    panic!("project names reached transcript search")
                                }),
                                on_jump: Arc::new(|_, _, _| {
                                    panic!("project selection jumped to a transcript")
                                }),
                                on_close: Arc::new(|| {}),
                            },
                        );
                        modal.set_theme_mode(mode, cx);
                        modal.open_directory(
                            "프로젝트 전환",
                            entries,
                            Some(Rc::new(move |id, _, _| {
                                callback.borrow_mut().push(id.to_owned())
                            })),
                            cx,
                        );
                        modal
                    });
                    *output.borrow_mut() = Some(entity.clone());
                    entity
                },
            )
            .map_err(|e| format!("open project picker: {e}"))?;
        let modal = holder.borrow_mut().take().ok_or("missing picker entity")?;
        let window: AnyWindowHandle = picker.into();
        window
            .update(cx, |_, window, cx| {
                let key = |name: &str, window: &mut Window, cx: &mut App| {
                    window.dispatch_keystroke(
                        Keystroke {
                            modifiers: Modifiers::default(),
                            key: name.to_owned(),
                            key_char: None,
                        },
                        cx,
                    );
                    window.draw(cx).clear();
                };
                modal.update(cx, |m, cx| m.open_and_focus(window, cx));
                window.draw(cx).clear();
                key("end", window, cx);
                key("enter", window, cx);
                modal.update(cx, |m, cx| {
                    let next = Rc::clone(&picks);
                    m.open_directory(
                        "프로젝트 전환",
                        crate::project_directory(projects, crate::ProjectPicker::Switch),
                        Some(Rc::new(move |id, _, _| {
                            next.borrow_mut().push(id.to_owned())
                        })),
                        cx,
                    );
                    m.open_and_focus(window, cx);
                    m.replace_text_in_range(None, "없는결과", window, cx);
                });
                window.draw(cx).clear();
                key("enter", window, cx);
                modal.update(cx, |m, cx| {
                    m.replace_text_in_range(Some(0..4), "한글끝번호100", window, cx);
                });
                window.draw(cx).clear();
                key("enter", window, cx);
                window.remove_window();
            })
            .map_err(|e| format!("drive project picker: {e}"))?;
        if picks.borrow().as_slice() != [last, expected_id.to_owned()] {
            return Err(format!(
                "End, empty and Korean selection: {:?}",
                picks.borrow()
            ));
        }
    }
    Ok(())
}

fn http_patch_json(
    base_url: &str,
    token: &str,
    path: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let body_bytes = serde_json::to_vec(body).map_err(|e| format!("serialize PATCH: {e}"))?;
    let mut stream =
        TcpStream::connect(host_port).map_err(|e| format!("connect PATCH {path}: {e}"))?;
    let req = format!(
        "PATCH {path} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream
        .write_all(req.as_bytes())
        .and_then(|()| stream.write_all(&body_bytes))
        .map_err(|e| format!("write PATCH {path}: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read PATCH {path}: {e}"))?;
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed PATCH response for {path}"))?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.contains(" 201 ") {
        return Err(format!(
            "PATCH {path} unexpected status={status_line} body={resp_body}"
        ));
    }
    serde_json::from_str(resp_body).map_err(|e| format!("parse PATCH {path}: {e}"))
}

fn http_delete_json(base_url: &str, token: &str, path: &str) -> Result<serde_json::Value, String> {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let mut stream =
        TcpStream::connect(host_port).map_err(|e| format!("connect DELETE {path}: {e}"))?;
    let req = format!(
        "DELETE {path} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write DELETE {path}: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read DELETE {path}: {e}"))?;
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed DELETE response for {path}"))?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.contains(" 204 ") {
        return Err(format!(
            "DELETE {path} unexpected status={status_line} body={resp_body}"
        ));
    }
    if resp_body.trim().is_empty() {
        Ok(serde_json::json!({ "ok": true }))
    } else {
        serde_json::from_str(resp_body).map_err(|e| format!("parse DELETE {path}: {e}"))
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_guarded_server(
    server_bin: &Path,
    root: &Path,
    token_file: &Path,
    migrations_dir: &Path,
    port: u16,
    version: &str,
) -> Result<(String, ChildGuard), String> {
    let port_str = port.to_string();
    let mut cmd = Command::new(server_bin);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        &port_str,
        "--version",
        version,
    ])
    .arg("--token-file")
    .arg(token_file)
    .arg("--lock-home")
    .arg(root.join("lock"))
    .arg("--data-dir")
    .arg(root.join("data"))
    .arg("--migrations-dir")
    .arg(migrations_dir)
    .env("HOME", root.join("home"))
    .env("AFDESK_HOME", root.join("afdesk-home"))
    .env("AFDESK_DATA_DIR", root.join("data"))
    .env("AFDESK_LOCK_HOME", root.join("lock"))
    .env("AFDESK_TEST", "1")
    .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
    .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
    .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
    .env_remove("AGY_HOME")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn af-desk-server ({version}): {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("missing af-desk-server stdout ({version})"))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    let _ = tx.send(Err(
                        "af-desk-server exited before emitting ready".to_string()
                    ));
                    break;
                }
                Ok(_) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim())
                        && v["ready"] == true
                        && let Some(u) = v["url"].as_str()
                    {
                        let _ = tx.send(Ok(u.to_string()));
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(format!("read ready line: {e}")));
                    break;
                }
            }
        }
    });
    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(url)) => Ok((url, ChildGuard(Some(child)))),
        Ok(Err(err)) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(err)
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(format!(
                "timed out waiting 15s for af-desk-server ready ({version})"
            ))
        }
    }
}

fn synthetic_search_response(
    query: &str,
    item_id: &str,
    next_cursor: Option<&str>,
) -> ServerTranscriptSearchResponse {
    ServerTranscriptSearchResponse {
        query: query.to_string(),
        hits: vec![ServerTranscriptSearchHit {
            session_id: "sess-race".to_string(),
            thread_id: "thr-race".to_string(),
            item_id: item_id.to_string(),
            anchor_item_id: item_id.to_string(),
            kind: "assistant_message".to_string(),
            tool_kind: None,
            snippet: format!("matched {query} ({item_id})"),
            snippet_parts: Vec::new(),
            created_at: "2026-12-13T00:00:00Z".to_string(),
        }],
        next_cursor: next_cursor.map(str::to_string),
    }
}

fn verify_late_401_and_auth_epoch_modal_races(cx: &mut App) -> Result<(), String> {
    let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
    let issued_gens: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let issued_gens_cb = Arc::clone(&issued_gens);
    let click_probe: GlobalSearchClickProbe = Rc::new(RefCell::new(HashMap::new()));
    let click_probe_init = Rc::clone(&click_probe);
    let modal_holder: Rc<RefCell<Option<Entity<GlobalSearchModal>>>> = Rc::new(RefCell::new(None));
    let modal_holder_init = Rc::clone(&modal_holder);
    let modal_win: AnyWindowHandle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: true,
                ..Default::default()
            },
            move |_, cx| {
                let entity = cx.new(|cx| {
                    let mut m = GlobalSearchModal::new(
                        cx,
                        GlobalSearchCallbacks {
                            on_search: Arc::new(move |gen_id, _, _| {
                                issued_gens_cb.lock().expect("lock gens").push(gen_id);
                            }),
                            on_jump: Arc::new(|_, _, _| {}),
                            on_close: Arc::new(|| {}),
                        },
                    );
                    m.click_probe = Some(click_probe_init);
                    m
                });
                *modal_holder_init.borrow_mut() = Some(entity.clone());
                entity
            },
        )
        .map_err(|e| format!("open race modal window: {e}"))?
        .into();
    let modal = modal_holder
        .borrow()
        .clone()
        .ok_or_else(|| "race modal entity missing".to_string())?;

    let submit_query = |window: &mut Window, cx: &mut App, text: &str| -> Result<u64, String> {
        let before = issued_gens.lock().expect("gens").len();
        modal.update(cx, |m, cx| {
            m.replace_text_in_range(None, text, window, cx);
        });
        window.draw(cx).clear();
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
        let guard = issued_gens.lock().expect("gens");
        if guard.len() <= before {
            return Err(format!("expected on_search for query '{text}'"));
        }
        Ok(*guard.last().expect("last gen"))
    };

    modal_win
        .update(cx, |_, window, cx| {
            modal.update(cx, |m, cx| {
                m.open_and_focus(window, cx);
            });
            let req1 = submit_query(window, cx, "r3-step-1")?;
            modal.update(cx, |m, cx| {
                m.replace_text_in_range(Some(0..9), "", window, cx);
            });
            let req2 = submit_query(window, cx, "r3-step-2")?;
            modal.update(cx, |m, cx| {
                m.replace_text_in_range(Some(0..9), "", window, cx);
            });
            let req3 = submit_query(window, cx, "r3-step-3")?;
            if !modal.read(cx).is_loading() {
                return Err("expected req3 to be loading before responses".to_string());
            }

            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    req2,
                    false,
                    Ok(synthetic_search_response("r3-step-2", "item-2", None)),
                    cx,
                );
            });
            {
                let m = modal.read(cx);
                if !m.is_loading()
                    || m.visible_hit_count() != 0
                    || m.highest_auth_ok_gen_for_test() != req2
                    || m.auth_state_for_test() != SearchAuthState::Valid
                {
                    return Err(format!(
                        "req2 ok should record auth-success gen without clearing req3 loading: loading={} hits={} ok_gen={} auth={:?}",
                        m.is_loading(),
                        m.visible_hit_count(),
                        m.highest_auth_ok_gen_for_test(),
                        m.auth_state_for_test()
                    ));
                }
            }

            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    req1,
                    false,
                    Err("http error 401: stale unauthorized".to_string()),
                    cx,
                );
            });
            {
                let m = modal.read(cx);
                if !m.is_loading()
                    || m.error_kind().is_some()
                    || m.error_message().is_some()
                    || m.auth_state_for_test() != SearchAuthState::Valid
                {
                    return Err(format!(
                        "R3 counterexample failed: delayed req1 401 clobbered req3 loading or auth: loading={} err_kind={:?} auth={:?}",
                        m.is_loading(),
                        m.error_kind(),
                        m.auth_state_for_test()
                    ));
                }
            }

            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    req3,
                    false,
                    Ok(synthetic_search_response("r3-step-3", "item-3", Some("cursor-50"))),
                    cx,
                );
            });
            window.draw(cx).clear();
            {
                let m = modal.read(cx);
                if m.is_loading()
                    || m.visible_hit_count() != 1
                    || m.executed_query_for_test() != "r3-step-3"
                    || m.error_kind().is_some()
                    || m.highest_auth_ok_gen_for_test() != req3
                {
                    return Err(format!(
                        "req3 ok did not adopt cleanly after ignored req1 401: loading={} hits={} q={}",
                        m.is_loading(),
                        m.visible_hit_count(),
                        m.executed_query_for_test()
                    ));
                }
            }

            let load_more = click_probe
                .borrow()
                .get("global-search-load-more")
                .cloned()
                .ok_or_else(|| "expected load-more button for cursor-50".to_string())?;
            load_more(window, cx);
            let req_page2 = *issued_gens
                .lock()
                .expect("gens")
                .last()
                .ok_or_else(|| "missing gen for load-more termination check".to_string())?;
            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    req_page2,
                    true,
                    Ok(synthetic_search_response(
                        "r3-step-3",
                        "item-3",
                        Some("cursor-50"),
                    )),
                    cx,
                );
            });
            window.draw(cx).clear();
            if click_probe.borrow().contains_key("global-search-load-more") {
                return Err(
                    "expected pagination to terminate when current item IDs and cursor do not advance"
                        .to_string(),
                );
            }

            let req_active_401 = {
                modal.update(cx, |m, cx| {
                    m.replace_text_in_range(Some(0..9), "", window, cx);
                });
                submit_query(window, cx, "r3-active-401")?
            };
            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    req_active_401,
                    false,
                    Err("http error 401: revoked".to_string()),
                    cx,
                );
            });
            {
                let m = modal.read(cx);
                if m.is_loading()
                    || m.visible_hit_count() != 0
                    || m.error_kind() != Some(SearchErrorKind::AuthRevoked)
                    || m.auth_state_for_test()
                        != (SearchAuthState::Revoked {
                            at_gen: req_active_401,
                        })
                {
                    return Err(format!(
                        "expected active 401 to expire auth and clear hits, got kind={:?} auth={:?}",
                        m.error_kind(),
                        m.auth_state_for_test()
                    ));
                }
            }

            modal.update(cx, |m, cx| {
                m.on_transport_disconnected(cx);
                m.on_transport_disconnected(cx);
                m.on_transport_reconnected(false, cx);
                m.open_and_focus(window, cx);
            });
            if modal.read(cx).error_kind() != Some(SearchErrorKind::AuthRevoked) {
                return Err(format!(
                    "expected AuthRevoked preserved across disconnects/reconnect/reopen, got {:?}",
                    modal.read(cx).error_kind()
                ));
            }

            modal.update(cx, |m, cx| {
                m.set_snapshot_context(
                    vec![SearchProjectOption {
                        id: "p-revoked".to_string(),
                        name: "Revoked Project".to_string(),
                    }],
                    HashMap::new(),
                    cx,
                );
                m.open_directory(
                    "검색할 프로젝트",
                    vec![DirectoryEntry {
                        id: "p-revoked".to_string(),
                        title: "Revoked Project".to_string(),
                        detail: "p-revoked".to_string(),
                    }],
                    None,
                    cx,
                );
            });
            window.draw(cx).clear();
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: "escape".to_string(),
                    key_char: None,
                },
                cx,
            );
            window.draw(cx).clear();
            {
                let m = modal.read(cx);
                if m.error_kind() != Some(SearchErrorKind::AuthRevoked)
                    || m.error_message().is_none()
                    || m.auth_state_for_test()
                        != (SearchAuthState::Revoked {
                            at_gen: req_active_401,
                        })
                {
                    return Err(format!(
                        "expected AuthRevoked preserved after cancelling project directory, got kind={:?} msg={:?} auth={:?}",
                        m.error_kind(),
                        m.error_message(),
                        m.auth_state_for_test()
                    ));
                }
            }

            modal.update(cx, |m, cx| {
                m.open_directory(
                    "검색할 프로젝트",
                    vec![DirectoryEntry {
                        id: "p-revoked".to_string(),
                        title: "Revoked Project".to_string(),
                        detail: "p-revoked".to_string(),
                    }],
                    None,
                    cx,
                );
            });
            window.draw(cx).clear();
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: "enter".to_string(),
                    key_char: None,
                },
                cx,
            );
            window.draw(cx).clear();
            modal.update(cx, |m, cx| {
                m.close_search();
                m.open_and_focus(window, cx);
            });
            window.draw(cx).clear();
            {
                let m = modal.read(cx);
                if m.error_kind() != Some(SearchErrorKind::AuthRevoked)
                    || m.error_message().is_none()
                    || m.auth_state_for_test()
                        != (SearchAuthState::Revoked {
                            at_gen: req_active_401,
                        })
                {
                    return Err(format!(
                        "expected AuthRevoked preserved after selecting project directory and reopening modal, got kind={:?} msg={:?} auth={:?}",
                        m.error_kind(),
                        m.error_message(),
                        m.auth_state_for_test()
                    ));
                }
            }

            let epoch_before_reset = modal.read(cx).auth_epoch_for_test();
            modal.update(cx, |m, cx| {
                m.reset_connection(cx);
            });
            if modal.read(cx).auth_epoch_for_test() != epoch_before_reset + 1
                || modal.read(cx).error_kind().is_some()
            {
                return Err("expected reset_connection to bump auth_epoch and clear AuthRevoked".to_string());
            }

            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    req_active_401,
                    false,
                    Err("http error 401: old epoch".to_string()),
                    cx,
                );
                m.apply_search_result(
                    req3,
                    false,
                    Ok(synthetic_search_response("r3-step-3", "item-3", None)),
                    cx,
                );
            });
            if modal.read(cx).error_kind().is_some()
                || modal.read(cx).highest_auth_ok_gen_for_test() != 0
            {
                return Err(
                    "expected previous auth_epoch responses (both 401 and Ok) ignored after reset_connection"
                        .to_string(),
                );
            }

            modal.update(cx, |m, cx| {
                m.open_and_focus(window, cx);
            });
            let req_late_closed = submit_query(window, cx, "late-closed")?;
            modal.update(cx, |m, cx| {
                m.on_transport_disconnected(cx);
                m.on_transport_disconnected(cx);
                m.on_transport_reconnected(false, cx);
                m.apply_search_result(
                    req_late_closed,
                    false,
                    Err("http error 401: revoked while closed".to_string()),
                    cx,
                );
            });
            if modal.read(cx).error_kind() != Some(SearchErrorKind::AuthRevoked) {
                return Err(format!(
                    "expected late 401 on same auth_epoch to survive duplicate disconnects and closed reconnect, got {:?}",
                    modal.read(cx).error_kind()
                ));
            }

            modal.update(cx, |m, cx| {
                m.reset_connection(cx);
                m.open_and_focus(window, cx);
            });
            let _ = submit_query(window, cx, "offline-check")?;
            modal.update(cx, |m, cx| {
                m.on_transport_disconnected(cx);
            });
            if modal.read(cx).error_kind() != Some(SearchErrorKind::Offline) {
                return Err(format!(
                    "expected Offline after disconnect, got {:?}",
                    modal.read(cx).error_kind()
                ));
            }
            let before_reconn = issued_gens.lock().expect("gens").len();
            modal.update(cx, |m, cx| {
                m.on_transport_reconnected(true, cx);
            });
            if modal.read(cx).error_kind().is_some()
                || issued_gens.lock().expect("gens").len() <= before_reconn
            {
                return Err(
                    "expected open-modal reconnect to clear Offline and re-trigger search"
                        .to_string(),
                );
            }

            modal.update(cx, |m, cx| {
                m.reset_connection(cx);
                m.open_and_focus(window, cx);
            });
            let rec_old = submit_query(window, cx, "rec-old")?;
            modal.update(cx, |m, cx| {
                m.replace_text_in_range(Some(0..7), "", window, cx);
            });
            let rec_new = submit_query(window, cx, "rec-new")?;
            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    rec_old,
                    false,
                    Err("http error 401: stale older 401".to_string()),
                    cx,
                );
                m.apply_search_result(
                    rec_new,
                    false,
                    Ok(synthetic_search_response("rec-new", "item-rec", None)),
                    cx,
                );
            });
            {
                let m = modal.read(cx);
                if m.visible_hit_count() != 1
                    || m.executed_query_for_test() != "rec-new"
                    || m.error_kind().is_some()
                    || m.auth_state_for_test() != SearchAuthState::Valid
                {
                    return Err(format!(
                        "expected newer active Ok after older 401 to recover and adopt hits, got hits={} q={} err={:?} auth={:?}",
                        m.visible_hit_count(),
                        m.executed_query_for_test(),
                        m.error_kind(),
                        m.auth_state_for_test()
                    ));
                }
            }

            let ov_old = {
                modal.update(cx, |m, cx| {
                    m.replace_text_in_range(Some(0..7), "", window, cx);
                });
                submit_query(window, cx, "ov-old")?
            };
            let ov_new = {
                modal.update(cx, |m, cx| {
                    m.replace_text_in_range(Some(0..6), "", window, cx);
                });
                submit_query(window, cx, "ov-new")?
            };
            modal.update(cx, |m, cx| {
                m.apply_search_result(
                    ov_old,
                    false,
                    Err("http error 401: revoked".to_string()),
                    cx,
                );
                m.apply_search_result(
                    ov_new,
                    false,
                    Err("transport error: disconnected".to_string()),
                    cx,
                );
            });
            if modal.read(cx).error_kind() != Some(SearchErrorKind::AuthRevoked) {
                return Err(format!(
                    "expected active Offline after AuthRevoked not to overwrite AuthRevoked, got {:?}",
                    modal.read(cx).error_kind()
                ));
            }

            window.remove_window();
            Ok(())
        })
        .map_err(|e| format!("drive race modal window: {e}"))??;

    println!(
        "search_reports_layout: [aux-component] R3 late-401 ordering & auth_epoch state machine passed"
    );
    Ok(())
}

fn verify_global_search_real_server_e2e(cx: &mut App) -> Result<(), String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .ancestors()
        .find(|a| {
            a.join("server-rs/Cargo.toml").is_file()
                && a.join("server-rs/crates/af-desk-db/migrations").is_dir()
        })
        .ok_or_else(|| "locate repo root".to_string())?
        .to_path_buf();
    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    let server_bin = if let Some(explicit) = std::env::var_os("AF_DESK_SERVER_BIN")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        explicit
    } else {
        let target_dir = std::env::var_os("CARGO_TARGET_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| repo_root.join("server-rs/target"));
        let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()))
            .current_dir(&repo_root)
            .args([
                "build",
                "--locked",
                "--quiet",
                "--manifest-path",
                &repo_root.join("server-rs/Cargo.toml").display().to_string(),
                "--target-dir",
                &target_dir.display().to_string(),
                "-p",
                "af-desk-server",
                "--bin",
                "af-desk-server",
            ])
            .status()
            .map_err(|e| format!("spawn cargo build af-desk-server: {e}"))?;
        if !status.success() {
            return Err("cargo build af-desk-server failed".to_string());
        }
        target_dir.join(format!(
            "debug/af-desk-server{}",
            std::env::consts::EXE_SUFFIX
        ))
    };
    if !server_bin.is_file() {
        return Err(format!(
            "af-desk-server missing at {}",
            server_bin.display()
        ));
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g21-e2e-{}-{nanos}", std::process::id()));
    for sub in ["home", "afdesk-home", "data", "lock", "bin", "project"] {
        std::fs::create_dir_all(root.join(sub))
            .map_err(|e| format!("create temp dir {sub}: {e}"))?;
    }
    let _dir_guard = TempDirGuard(root.clone());

    let claude_bin = root.join("bin/claude");
    std::fs::write(
        &claude_bin,
        "#!/bin/sh\nprintf '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\",\"session_id\":\"fake-res-1\"}\\n'\nexit 0\n",
    )
    .map_err(|e| format!("write fake claude: {e}"))?;
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod fake claude: {e}"))?;
    std::fs::write(
        root.join("data/tools.lock.json"),
        serde_json::json!({
            "schema": 1,
            "providers": {
                "claude": { "path": claude_bin.display().to_string() }
            }
        })
        .to_string(),
    )
    .map_err(|e| format!("write tools.lock.json: {e}"))?;

    let token = "g21-e2e-token-0123456789abcdef0123456789abcdef";
    let token_file = root.join("install-token");
    std::fs::write(&token_file, format!("{token}\n"))
        .map_err(|e| format!("write token file: {e}"))?;
    std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod token file: {e}"))?;

    let (base_url, child_guard) = spawn_guarded_server(
        &server_bin,
        &root,
        &token_file,
        &migrations_dir,
        0,
        "0.1.0-g21-e2e",
    )?;
    let bound_port: u16 = base_url
        .rsplit(':')
        .next()
        .and_then(|s| s.trim_end_matches('/').parse().ok())
        .ok_or_else(|| format!("parse server port from {base_url}"))?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("build tokio runtime: {e}"))?;
    let client = DeskClient::new(
        DeskConfig::new(&base_url, token).map_err(|e| format!("desk config: {e}"))?,
    )
    .map_err(|e| format!("desk client: {e}"))?;
    let mut ids = HashSet::new();
    let mut last_id = String::new();
    for index in 1..=100 {
        let folder = root.join("project").join(format!("picker-{index:03}"));
        std::fs::create_dir_all(&folder).map_err(|e| format!("picker {index}: {e}"))?;
        let reply = super::composer_real_server_journey::http_post_json(
            &base_url,
            token,
            "/api/projects",
            &serde_json::json!({
                "name": format!("한글 프로젝트 이름이 긴 작업 공간의 선택 검증 · 한글끝번호{index:03}"),
                "path": folder,
            }),
        );
        last_id = reply["project"]["id"]
            .as_str()
            .ok_or_else(|| format!("missing project ID for {index}"))?
            .to_owned();
        ids.insert(last_id.clone());
    }
    let mut snapshot = rt
        .block_on(client.get_snapshot())
        .map_err(|e| format!("project snapshot: {e}"))?;
    snapshot.projects.retain(|p| ids.contains(&p.id));
    verify_project_picker(cx, &snapshot.projects, &last_id)?;
    let session_id = rt.block_on(async {
        let outcome = client
            .start_session_with_input(
                &StartSessionRequest {
                    provider: Some("claude".to_string()),
                    purpose: Some("Search E2E".to_string()),
                    title: Some("G21 Search Session".to_string()),
                    create_worktree: Some(false),
                    ..Default::default()
                },
                Some("G21-E2E-MATCH item #00"),
                &[],
            )
            .await
            .map_err(|e| format!("start_session_with_input: {e}"))?;
        let sid = match outcome {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => return Err(format!("unexpected StartSessionOutcome: {other:?}")),
        };
        for idx in 1..=54usize {
            let msg = format!("G21-E2E-MATCH item #{idx:02}");
            client
                .send_session_message(&sid, &msg, WhenBusy::Queue)
                .await
                .map_err(|e| format!("send_session_message #{idx}: {e}"))?;
        }
        Ok::<_, String>(sid)
    })?;

    let independent_page1 = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "G21-E2E-MATCH".to_string(),
                project_id: None,
                session_id: None,
                include_archived: None,
                limit: Some(50),
                cursor: None,
            }),
        )
        .map_err(|e| format!("independent page 1 search: {e}"))?;
    let independent_page2 = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "G21-E2E-MATCH".to_string(),
                project_id: None,
                session_id: None,
                include_archived: None,
                limit: Some(50),
                cursor: independent_page1.next_cursor.clone(),
            }),
        )
        .map_err(|e| format!("independent page 2 search: {e}"))?;
    let independent_hits: Vec<ServerTranscriptSearchHit> = independent_page1
        .hits
        .iter()
        .chain(independent_page2.hits.iter())
        .cloned()
        .collect();
    if independent_page1.hits.len() != 50
        || independent_page2.hits.len() < 5
        || independent_page2.next_cursor.is_some()
    {
        return Err(format!(
            "unexpected independent pagination: p1={} p2={} next={:?}",
            independent_page1.hits.len(),
            independent_page2.hits.len(),
            independent_page2.next_cursor
        ));
    }
    let session_snap = rt
        .block_on(client.get_session_snapshot(&session_id, None))
        .map_err(|e| format!("get_session_snapshot: {e}"))?;
    let snapshot_item_keys: HashSet<(String, String)> = session_snap
        .items
        .iter()
        .filter_map(|it| {
            it.item
                .id()
                .map(|item_id| (it.thread_id.clone(), item_id.to_string()))
        })
        .collect();
    for hit in &independent_hits {
        if hit.session_id != session_id
            || !snapshot_item_keys.contains(&(hit.thread_id.clone(), hit.item_id.clone()))
        {
            return Err(format!(
                "independent search hit {:?} missing from original session snapshot",
                (
                    hit.session_id.as_str(),
                    hit.thread_id.as_str(),
                    hit.item_id.as_str()
                )
            ));
        }
    }

    let issued: Arc<Mutex<Vec<(u64, ServerTranscriptSearchQuery, bool)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let issued_cb = Arc::clone(&issued);
    let jumped: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let jumped_cb = Arc::clone(&jumped);
    let click_probe: GlobalSearchClickProbe = Rc::new(RefCell::new(HashMap::new()));
    let click_probe_init = Rc::clone(&click_probe);
    let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
    let modal_holder: Rc<RefCell<Option<Entity<GlobalSearchModal>>>> = Rc::new(RefCell::new(None));
    let modal_holder_init = Rc::clone(&modal_holder);
    let session_id_init = session_id.clone();
    let e2e_win: AnyWindowHandle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: true,
                ..Default::default()
            },
            move |_, cx| {
                let entity = cx.new(|cx| {
                    let mut m = GlobalSearchModal::new(
                        cx,
                        GlobalSearchCallbacks {
                            on_search: Arc::new(move |gen_id, query, append| {
                                issued_cb
                                    .lock()
                                    .expect("lock issued")
                                    .push((gen_id, query, append));
                            }),
                            on_jump: Arc::new(move |sid, tid, aid| {
                                jumped_cb.lock().expect("lock jumped").push((sid, tid, aid));
                            }),
                            on_close: Arc::new(|| {}),
                        },
                    );
                    m.click_probe = Some(click_probe_init);
                    m.set_snapshot_context(
                        Vec::new(),
                        HashMap::from([(
                            session_id_init.clone(),
                            SearchSessionMeta {
                                id: session_id_init.clone(),
                                title: "G21 Search Session".to_string(),
                                project_id: None,
                                provider: "claude".to_string(),
                                role: "agent".to_string(),
                                status: "running".to_string(),
                                archived: false,
                            },
                        )]),
                        cx,
                    );
                    m
                });
                *modal_holder_init.borrow_mut() = Some(entity.clone());
                entity
            },
        )
        .map_err(|e| format!("open e2e modal window: {e}"))?
        .into();

    let modal = modal_holder
        .borrow()
        .clone()
        .ok_or_else(|| "modal entity missing".to_string())?;

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.open_and_focus(window, cx);
            m.replace_text_in_range(None, "NO-SUCH-QUERY-G21-ZERO", window, cx);
        });
        window.draw(cx).clear();
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });
    let (gen_zero, q_zero, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "zero-hit on_search was not triggered".to_string())?;
    let zero_resp = rt
        .block_on(client.search_transcripts_server(&q_zero))
        .map_err(|e| format!("zero-hit server search: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_zero, false, Ok(zero_resp), cx);
        });
        window.draw(cx).clear();
    });
    {
        let m = modal.read(cx);
        if m.visible_hit_count() != 0
            || m.error_message().is_some()
            || m.executed_query_for_test() != "NO-SUCH-QUERY-G21-ZERO"
        {
            return Err(format!(
                "expected clean 0-hit result distinct from error: hits={} err={:?} q={}",
                m.visible_hit_count(),
                m.error_message(),
                m.executed_query_for_test()
            ));
        }
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.replace_text_in_range(Some(0..22), "G21-E2E-MATCH", window, cx);
        });
        window.draw(cx).clear();
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });

    let (gen1, q1, append1) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "page 1 on_search was not triggered".to_string())?;
    if append1
        || q1.cursor.is_some()
        || q1.q != "G21-E2E-MATCH"
        || q1.include_archived != Some(false)
    {
        return Err(format!("unexpected page 1 query: append={append1}, {q1:?}"));
    }

    let page1 = rt
        .block_on(client.search_transcripts_server(&q1))
        .map_err(|e| format!("page 1 server search: {e}"))?;
    if page1.hits.len() != 50 || page1.next_cursor.is_none() {
        return Err(format!(
            "expected 50 hits with next_cursor on page 1, got len={}, cursor={:?}",
            page1.hits.len(),
            page1.next_cursor
        ));
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen1, false, Ok(page1.clone()), cx);
        });
        window.draw(cx).clear();
        let handler = click_probe
            .borrow()
            .get("global-search-load-more")
            .cloned()
            .ok_or_else(|| "load-more handler missing after page 1".to_string());
        if let Ok(click) = handler {
            click(window, cx);
        }
    });

    let (gen2, q2, append2) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "page 2 on_search was not triggered by clicking load-more".to_string())?;
    if !append2 || q2.cursor != page1.next_cursor {
        return Err(format!(
            "unexpected page 2 query: append={append2}, cursor={:?}, expected={:?}",
            q2.cursor, page1.next_cursor
        ));
    }

    let page2 = rt
        .block_on(client.search_transcripts_server(&q2))
        .map_err(|e| format!("page 2 server search: {e}"))?;
    if page2.hits.len() < 5 || page2.next_cursor.is_some() {
        return Err(format!(
            "expected >= 5 hits with None cursor on page 2, got len={}, cursor={:?}",
            page2.hits.len(),
            page2.next_cursor
        ));
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen2, true, Ok(page2.clone()), cx);
        });
        window.draw(cx).clear();
        for _ in 0..52 {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: "down".to_string(),
                    key_char: None,
                },
                cx,
            );
            window.draw(cx).clear();
        }
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });
    if click_probe.borrow().contains_key("global-search-load-more") {
        return Err(
            "expected load-more button to disappear once pagination is exhausted".to_string(),
        );
    }
    if modal.read(cx).selected_index() != 52 || modal.read(cx).scroll_offset_y() >= 0.0 {
        return Err(format!(
            "expected keyboard navigation to row 52 with scrolled viewport, got idx={} offset_y={}",
            modal.read(cx).selected_index(),
            modal.read(cx).scroll_offset_y()
        ));
    }

    let mut all_ids = HashSet::new();
    for hit in page1.hits.iter().chain(page2.hits.iter()) {
        all_ids.insert(hit.item_id.clone());
    }
    let expected_total = page1.hits.len() + page2.hits.len();
    if all_ids.len() != expected_total || expected_total < 55 {
        return Err(format!(
            "expected >= 55 unique hits across pages, got unique={} total={}",
            all_ids.len(),
            expected_total
        ));
    }
    let expected_52 = independent_hits
        .get(52)
        .ok_or_else(|| "missing 52nd independent hit".to_string())?;
    let modal_hit_52 = modal
        .read(cx)
        .hit_at(52)
        .ok_or_else(|| "missing 52nd modal hit".to_string())?;
    if modal_hit_52.item_id != expected_52.item_id
        || modal_hit_52.thread_id != expected_52.thread_id
        || modal_hit_52.session_id != expected_52.session_id
    {
        return Err(format!(
            "52nd hit mismatch vs independent server query: modal={modal_hit_52:?} expected={expected_52:?}"
        ));
    }
    let jumps = jumped.lock().expect("lock jumped").clone();
    if jumps.len() != 1
        || jumps[0]
            != (
                expected_52.session_id.clone(),
                expected_52.thread_id.clone(),
                expected_52.anchor_item_id.clone(),
            )
    {
        return Err(format!(
            "expected Enter at row 52 to jump to 52nd independent hit, got {jumps:?}"
        ));
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_provider_filter(Some("codex".to_string()), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != 0 || modal.read(cx).error_message().is_some() {
        return Err("expected codex filter to show 0 hits without error".to_string());
    }
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_provider_filter(None, cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != expected_total {
        return Err(format!(
            "expected clearing provider filter to restore {expected_total} hits, got {}",
            modal.read(cx).visible_hit_count()
        ));
    }

    http_patch_json(
        &base_url,
        token,
        &format!("/api/sessions/{session_id}"),
        &serde_json::json!({ "title": "G21 Search Session Renamed" }),
    )?;
    rt.block_on(client.archive_session(&session_id, false))
        .map_err(|e| format!("archive_session: {e}"))?;
    let before_archive_reqs = issued.lock().expect("lock issued").len();
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_snapshot_context(
                Vec::new(),
                HashMap::from([(
                    session_id.clone(),
                    SearchSessionMeta {
                        id: session_id.clone(),
                        title: "G21 Search Session Renamed".to_string(),
                        project_id: None,
                        provider: "claude".to_string(),
                        role: "agent".to_string(),
                        status: "idle".to_string(),
                        archived: true,
                    },
                )]),
                cx,
            );
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).hit_session_title(&session_id) != Some("G21 Search Session Renamed")
        || issued.lock().expect("lock issued").len() <= before_archive_reqs
    {
        return Err(
            "expected snapshot archive/rename update to refresh title and invalidate stale search"
                .to_string(),
        );
    }
    let _ = super::composer_real_server_journey::http_post_json(
        &base_url,
        token,
        &format!("/api/sessions/{session_id}/unarchive"),
        &serde_json::json!({}),
    );

    let pair_issued = super::composer_real_server_journey::http_post_json(
        &base_url,
        token,
        "/api/network/mobile-pair",
        &serde_json::json!({ "allowLoopback": true, "scope": "mobile:standard" }),
    );
    let pair_code = pair_issued["code"]
        .as_str()
        .ok_or_else(|| format!("missing pair code: {pair_issued}"))?;
    let pair_host = pair_issued["host"]
        .as_str()
        .ok_or_else(|| format!("missing pair host: {pair_issued}"))?;
    let pair_env = pair_issued["environmentId"]
        .as_str()
        .ok_or_else(|| format!("missing pair environmentId: {pair_issued}"))?;
    let exchanged = super::composer_real_server_journey::http_post_json(
        &base_url,
        "",
        "/api/auth/pair/exchange",
        &serde_json::json!({
            "code": pair_code,
            "deviceName": "gpui-g21-rd987",
            "platform": "macos",
            "env": pair_env,
            "host": pair_host,
        }),
    );
    let paired_device_id = exchanged["sessionId"]
        .as_str()
        .ok_or_else(|| format!("missing paired sessionId: {exchanged}"))?
        .to_string();
    let paired_token = exchanged["sessionToken"]
        .as_str()
        .ok_or_else(|| format!("missing paired sessionToken: {exchanged}"))?
        .to_string();
    let paired_client = DeskClient::new(
        DeskConfig::new(&base_url, &paired_token).map_err(|e| format!("paired config: {e}"))?,
    )
    .map_err(|e| format!("paired client: {e}"))?;
    http_delete_json(
        &base_url,
        token,
        &format!("/api/network/devices/{paired_device_id}"),
    )?;

    let (gen_revoked, q_revoked, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen for real revoked device check".to_string())?;
    let revoked_err = match rt.block_on(paired_client.search_transcripts_server(&q_revoked)) {
        Ok(resp) => {
            return Err(format!(
                "expected revoked paired device to fail with 401, got {} hits",
                resp.hits.len()
            ));
        }
        Err(err) => err.to_string(),
    };
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_revoked, false, Err(revoked_err), cx);
            m.on_transport_disconnected(cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).error_kind() != Some(SearchErrorKind::AuthRevoked)
        || modal.read(cx).visible_hit_count() != 0
    {
        return Err(format!(
            "expected real revoked device 401 to stay AuthRevoked across disconnect, got {:?}",
            modal.read(cx).error_kind()
        ));
    }

    drop(child_guard);
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.reset_connection(cx);
            m.open_and_focus(window, cx);
            m.replace_text_in_range(None, "G21-E2E-MATCH", window, cx);
        });
        window.draw(cx).clear();
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            cx,
        );
    });
    let (gen_offline, q_offline, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen for offline check".to_string())?;
    let offline_err = match rt.block_on(client.search_transcripts_server(&q_offline)) {
        Ok(_) => return Err("expected search to fail after server shutdown".to_string()),
        Err(err) => err.to_string(),
    };
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_offline, false, Err(offline_err), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).error_kind() != Some(SearchErrorKind::Offline) {
        return Err(format!(
            "expected real server shutdown to classify as Offline, got {:?}",
            modal.read(cx).error_kind()
        ));
    }

    let (_restarted_url, _restarted_guard) = spawn_guarded_server(
        &server_bin,
        &root,
        &token_file,
        &migrations_dir,
        bound_port,
        "0.1.0-g21-e2e-restart",
    )?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.on_transport_reconnected(true, cx);
        });
        window.draw(cx).clear();
    });
    let (gen_recovered, q_recovered, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after server restart reconnect".to_string())?;
    let recovered_page = rt
        .block_on(client.search_transcripts_server(&q_recovered))
        .map_err(|e| format!("recovered server search: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_recovered, false, Ok(recovered_page), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).error_kind().is_some() || modal.read(cx).visible_hit_count() != 50 {
        return Err(format!(
            "expected recovery after same-port restart, got hits={} err={:?}",
            modal.read(cx).visible_hit_count(),
            modal.read(cx).error_kind()
        ));
    }

    let archived_sid = expected_52.session_id.clone();
    rt.block_on(client.archive_session(&archived_sid, false))
        .map_err(|e| format!("archive session for C02 E2E: {e}"))?;
    let default_server_resp = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery::new("G21-E2E-MATCH")),
        )
        .map_err(|e| format!("default omitted includeArchived check: {e}"))?;
    if default_server_resp.hits.is_empty() {
        return Err(
            "expected server default (omitted includeArchived) to preserve includeArchived=true"
                .to_string(),
        );
    }

    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.set_snapshot_context(
                Vec::new(),
                HashMap::from([(
                    archived_sid.clone(),
                    SearchSessionMeta {
                        id: archived_sid.clone(),
                        title: "G21 Search Session".to_string(),
                        project_id: None,
                        provider: "claude".to_string(),
                        role: "agent".to_string(),
                        status: "archived".to_string(),
                        archived: true,
                    },
                )]),
                cx,
            );
        });
        window.draw(cx).clear();
    });
    let (gen_active_after_archive, q_active_after_archive, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after archiving session".to_string())?;
    if q_active_after_archive.include_archived != Some(false) {
        return Err(format!(
            "expected active search after archive to send includeArchived=false, got {q_active_after_archive:?}"
        ));
    }
    let active_after_archive = rt
        .block_on(client.search_transcripts_server(&q_active_after_archive))
        .map_err(|e| format!("active search after archive: {e}"))?;
    if !active_after_archive.hits.is_empty() {
        return Err(format!(
            "expected 0 active hits after archiving session, got {}",
            active_after_archive.hits.len()
        ));
    }
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(
                gen_active_after_archive,
                false,
                Ok(active_after_archive),
                cx,
            );
        });
        window.draw(cx).clear();
        if let Some(toggle) = click_probe
            .borrow()
            .get("global-search-include-archived")
            .cloned()
        {
            toggle(window, cx);
        }
        window.draw(cx).clear();
    });
    if !modal.read(cx).include_archived() {
        return Err(
            "expected include-archived toggle pill click to enable include_archived".to_string(),
        );
    }
    let (gen_with_archived, q_with_archived, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after enabling include_archived".to_string())?;
    if q_with_archived.include_archived != Some(true) {
        return Err(format!(
            "expected include_archived toggle ON to send includeArchived=true, got {q_with_archived:?}"
        ));
    }
    let archived_page = rt
        .block_on(client.search_transcripts_server(&q_with_archived))
        .map_err(|e| format!("search with includeArchived=true: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_with_archived, false, Ok(archived_page), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != 50 {
        return Err(format!(
            "expected 50 hits when include_archived=true, got {}",
            modal.read(cx).visible_hit_count()
        ));
    }
    let _ = e2e_win.update(cx, |_, window, cx| {
        if let Some(toggle) = click_probe
            .borrow()
            .get("global-search-include-archived")
            .cloned()
        {
            toggle(window, cx);
        }
        window.draw(cx).clear();
    });
    let (gen_active_again, q_active_again, _) = issued
        .lock()
        .expect("lock issued")
        .last()
        .cloned()
        .ok_or_else(|| "missing gen after disabling include_archived".to_string())?;
    if modal.read(cx).include_archived() || q_active_again.include_archived != Some(false) {
        return Err(format!(
            "expected include_archived toggle OFF to send includeArchived=false, got flag={} q={q_active_again:?}",
            modal.read(cx).include_archived()
        ));
    }
    let active_again = rt
        .block_on(client.search_transcripts_server(&q_active_again))
        .map_err(|e| format!("search after disabling include_archived: {e}"))?;
    let _ = e2e_win.update(cx, |_, window, cx| {
        modal.update(cx, |m, cx| {
            m.apply_search_result(gen_active_again, false, Ok(active_again), cx);
        });
        window.draw(cx).clear();
    });
    if modal.read(cx).visible_hit_count() != 0 {
        return Err(format!(
            "expected 0 hits after toggling include_archived OFF, got {}",
            modal.read(cx).visible_hit_count()
        ));
    }

    let _ = e2e_win.update(cx, |_, window, _| {
        window.remove_window();
    });
    println!(
        "search_reports_layout: real-server + GPUI pagination/scroll/auth/restart E2E passed ({} + {} = {})",
        page1.hits.len(),
        page2.hits.len(),
        expected_total
    );
    Ok(())
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        if let Err(err) = verify_late_401_and_auth_epoch_modal_races(cx) {
            eprintln!("FAIL: {err}");
            std::process::exit(1);
        }
        if let Err(err) = verify_global_search_real_server_e2e(cx) {
            eprintln!("FAIL: {err}");
            std::process::exit(1);
        }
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
