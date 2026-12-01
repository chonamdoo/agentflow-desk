#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/banners.rs"]
mod banners;
#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/bots_pane.rs"]
mod bots_pane;
#[path = "../src/channels_ops_view.rs"]
mod channels_ops_view;
#[path = "../src/cli.rs"]
mod cli;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/connections_pane.rs"]
mod connections_pane;
#[path = "../src/diff_pane.rs"]
mod diff_pane;
#[path = "../src/genui_view.rs"]
mod genui_view;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/inbox_pane.rs"]
mod inbox_pane;
#[path = "../src/mcp_marketplace_pane.rs"]
mod mcp_marketplace_pane;
#[path = "../src/media_preview.rs"]
mod media_preview;
#[path = "../src/model_picker.rs"]
mod model_picker;
#[path = "../src/provider_accounts_view.rs"]
mod provider_accounts_view;
#[path = "../src/qa_browser_backend.rs"]
mod qa_browser_backend;
#[path = "../src/qa_browser_field.rs"]
mod qa_browser_field;
#[path = "../src/qa_browser_frame.rs"]
mod qa_browser_frame;
#[path = "../src/qa_browser_panel.rs"]
mod qa_browser_panel;
#[path = "../src/qa_pane.rs"]
mod qa_pane;
#[path = "../src/qa_state.rs"]
mod qa_state;
#[path = "../src/remote_attach.rs"]
mod remote_attach;
#[path = "../src/schedule_pane.rs"]
mod schedule_pane;
#[path = "support/send_recovery_layout.rs"]
mod send_recovery_layout;
#[path = "../src/selectable_text.rs"]
mod selectable_text;
#[path = "../src/surface_state.rs"]
mod surface_state;
#[path = "../src/task_pane.rs"]
mod task_pane;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/thread_pane.rs"]
mod thread_pane;
#[path = "../src/ui_components.rs"]
mod ui_components;
#[path = "../src/workbench_git_pane.rs"]
mod workbench_git_pane;
#[path = "../src/workflow_progress.rs"]
mod workflow_progress;
#[path = "support/workflow_progress_layout.rs"]
mod workflow_progress_layout;
#[path = "../src/working_card.rs"]
mod working_card;

mod backend {
    #[derive(Debug, Clone)]
    pub enum BackendMsg {
        RemoteTunnelExited { reason: String },
    }

    #[derive(Debug, Default)]
    pub struct BotChatSettings {
        pub execution_mode: Option<String>,
        pub instructions_md: Option<String>,
    }

    pub fn is_allowed_local_browser_url(raw: &str) -> bool {
        let trimmed = raw.trim();
        !trimmed.is_empty()
            && (trimmed.starts_with("http://127.0.0.1:") || trimmed.starts_with("http://localhost:"))
    }
}

mod add_bot_modal {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotRunEntry {
        pub title: String,
        pub state_label: String,
        pub running: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotMessageEntry {
        pub preview: String,
        pub timestamp_label: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotEntry {
        pub bot_id: String,
        pub slug: String,
        pub name: String,
        pub role: String,
        pub avatar_seed: Option<String>,
        pub origin_template_id: Option<String>,
        pub state: String,
        pub autonomy_level: u8,
        pub exec_host_id: Option<String>,
        pub provider_badge: Option<String>,
        pub active_runs: Vec<PickerBotRunEntry>,
        pub last_message: Option<PickerBotMessageEntry>,
    }
}

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    AbortTarget, AccountAuthState, AccountQuotaSnapshot, AutoFailoverScopes, FailoverModelRef,
    HostCompatibility, HostDeploymentKind, McpCatalogEntry, McpMarketplaceCatalogResponse,
    McpMarketplaceCategory, McpMarketplaceHostCompat, McpMarketplaceHostKind,
    McpMarketplaceInstallView, McpMarketplaceRiskTier, McpMarketplaceTransport,
    McpMarketplaceTrustTier, McpServerSpec, ProfileIsolation, ProviderAccount,
    ProviderAccountAuthMode, ProviderAccountStatus, ProviderAccountWithStatus, ProviderInfo,
    QaAttempt, QaJobState, QaPlatform, QaRequest, QaRequestState, RoomMemberRef, RoomSummary,
    ScheduleCalendarResponse, ScheduleOccurrenceItem, ScheduleRoutineItem, ScheduleUpcomingItem,
};
use desk_protocol::qa_browser::{
    QaBrowserConsoleEntry, QaBrowserDiagnostics, QaBrowserSessionSummary,
    QaBrowserSessionsResponse, QaMobileDevice, QaMobileDevicesResponse,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, Entity,
    IntoElement, ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions,
    canvas, div, point, px, size,
};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use crate::banners::render_abort_request_banner;
use crate::bot_avatars::resolve_bot_avatar;
use crate::bots_pane::{BotListItemView, BotsPane, BotsPaneCallbacks};
use crate::diff_pane::{DiffPane, DiffPaneCallbacks, DiffScopeChoice, InspectorTab};
use crate::inbox_pane::{InboxItemView, InboxPane};
use crate::mcp_marketplace_pane::{McpMarketplaceCallbacks, McpMarketplacePane};
use crate::media_preview::{
    ChatImageRef, IMAGE_PREVIEW_PANE_WIDTH_PX, ImagePreviewGallery, ImagePreviewPanelCallbacks,
    render_image_preview_panel_observed,
};
use crate::model_picker::{PickerModelOption, PickerProvider};
use crate::provider_accounts_view::{
    ProviderAccountsViewState, render_provider_accounts_settings_observed,
};
use crate::qa_browser_backend::BrowserUpdate;
use crate::qa_browser_panel::DiagnosticsTab;
use crate::qa_pane::{QaPane, QaPaneCallbacks};
use crate::schedule_pane::{SchedulePane, SchedulePaneCallbacks};
use crate::surface_state::{PinnedAbortEntry, RequestBanner};
use crate::task_pane::{SidebarCallbacks, TaskListPane, TaskSessionItem};
use crate::theme::{ThemeMode, ThemePalette};
use crate::thread_pane::{ThreadItemView, ThreadPane, ThreadRoleKind};
use crate::working_card::{
    WorkingBotIdentity, WorkingCardData, WorkingDetails, WorkingHeaderKind, WorkingNote,
    WorkingNoteKind, WorkingRoomData, WorkingRoomEntry, WorkingStage, WorkingStep,
    WorkingStepKind, WorkingStepStatus, WorkingVisualState, render_working_room_observed,
};

type ProbeMap = Arc<Mutex<BTreeMap<&'static str, Bounds<Pixels>>>>;

const SIDEBAR_W: f32 = 260.0;
const CHROME_H: f32 = 82.0;
const DIFF_W: f32 = 380.0;
const EPS: f32 = 1.5;

fn new_probe() -> ProbeMap {
    Arc::new(Mutex::new(BTreeMap::new()))
}

fn px_f(v: Pixels) -> f32 {
    f32::from(v)
}

fn right_of(b: Bounds<Pixels>) -> f32 {
    px_f(b.origin.x) + px_f(b.size.width)
}

fn bottom_of(b: Bounds<Pixels>) -> f32 {
    px_f(b.origin.y) + px_f(b.size.height)
}

fn check_no_vertical_crush(
    label: &str,
    b: Bounds<Pixels>,
    failures: &mut Vec<String>,
) {
    let w = px_f(b.size.width);
    let h = px_f(b.size.height);
    if w < 28.0 && h > 44.0 {
        failures.push(format!(
            "{label}: vertical text crush detected w={w:.1} (<28.0) h={h:.1} (>44.0)"
        ));
    }
}

fn check_probe_no_vertical_crush(
    scope: &str,
    map: &BTreeMap<&'static str, Bounds<Pixels>>,
    failures: &mut Vec<String>,
) {
    for (key, b) in map {
        check_no_vertical_crush(&format!("{scope}:{key}"), *b, failures);
    }
}

fn prepaint_sized(
    element: AnyElement,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let mut root = div().w(px(width)).h(px(height)).child(element).into_any_element();
    root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::Definite(px(height)),
        ),
        window,
        cx,
    );
}

fn prepaint_entity_in_window<V: Render + 'static>(
    entity: Entity<V>,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    window.resize(size(px(width), px(height)));
    for _ in 0..2 {
        let capture = Rc::clone(&slot);
        let wrapper = div()
            .w(px(width))
            .h(px(height))
            .on_children_prepainted(move |children, _, _| {
                if let Some(b) = children.first().copied() {
                    *capture.borrow_mut() = Some(b);
                }
            })
            .child(entity.clone());
        prepaint_sized(wrapper.into_any_element(), width, height, window, cx);
    }
    slot.borrow().unwrap_or_default()
}

fn sample_picker_providers() -> Vec<PickerProvider> {
    vec![PickerProvider {
        id: "anthropic".to_string(),
        display_name: "Anthropic".to_string(),
        supports_effort: true,
        discovery_status: None,
        discovery_error: None,
        models: vec![PickerModelOption {
            id: "claude-sonnet-4-5".to_string(),
            label: "Claude Sonnet 4.5 (Reasoning)".to_string(),
            resolved_id: None,
            description: None,
            efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
            default_effort: Some("medium".to_string()),
            is_default: true,
        }],
    }]
}

fn measure_qa_browser_and_diff(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let diff_h = win_h - CHROME_H;
    let probe = new_probe();
    let browser_probe = new_probe();
    let req_id: Arc<Mutex<Option<u64>>> = Arc::new(Mutex::new(None));
    let req_capture = Arc::clone(&req_id);

    let diff_pane = cx.new(|cx| {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let mut pane = DiffPane::new(
            cx,
            DiffScopeChoice::Session,
            rt,
            DiffPaneCallbacks {
                on_reload: Arc::new(|_, _| {}),
                on_refresh_all: Arc::new(|_, _| {}),
                on_read_file: Arc::new(|_, _| {}),
                on_browser_request: Arc::new(move |id, _| {
                    if let Ok(mut guard) = req_capture.lock() {
                        *guard = Some(id);
                    }
                }),
            },
        );
        pane.theme_mode = theme;
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.begin_session_load("sess-1");
        pane.loading = false;
        pane.repo_label = Some("agentflow-desk".to_string());
        pane.set_tab(InspectorTab::Browser, cx);
        pane.set_inspector_context(true, Some("proj-1"), cx);
        pane
    });

    let captured_id = req_id.lock().ok().and_then(|g| *g).unwrap_or(1);
    let session_summary = QaBrowserSessionSummary {
        session_id: "sess-qa-1".to_string(),
        url: "http://127.0.0.1:4173/dashboard".to_string(),
        title: "AgentFlow Dashboard Preview".to_string(),
        preset: "desktop".to_string(),
        width: 1280,
        height: 800,
        is_mobile: false,
        console_error_count: 2,
        network_error_count: 1,
        frame_seq: 1,
    };
    let devices: Vec<QaMobileDevice> = (1..=6)
        .map(|i| QaMobileDevice {
            platform: if i % 2 == 0 {
                QaPlatform::Ios
            } else {
                QaPlatform::Android
            },
            device_id: format!("dev-{i}"),
            name: format!("Pixel / iPhone Device Long Name #{i}"),
            state: "booted".to_string(),
            can_touch: true,
        })
        .collect();
    let sessions: Vec<QaBrowserSessionSummary> = (1..=6)
        .map(|i| QaBrowserSessionSummary {
            session_id: format!("sess-{i}"),
            url: format!("http://127.0.0.1:4173/tab-{i}"),
            title: format!("열려있는 세션 탭 #{i} 긴 제목 테스트"),
            preset: "desktop".to_string(),
            width: 1280,
            height: 800,
            is_mobile: false,
            console_error_count: 0,
            network_error_count: 0,
            frame_seq: 1,
        })
        .collect();

    diff_pane.update(cx, |pane, cx| {
        pane.apply_browser_update(
            captured_id,
            Ok(BrowserUpdate::Inventory {
                browsers: Ok(QaBrowserSessionsResponse {
                    browser_available: true,
                    browser_path: None,
                    sessions,
                }),
                devices: Ok(QaMobileDevicesResponse { devices }),
            }),
            cx,
        );
        pane.browser.update(cx, |browser, _| {
            browser.layout_probe = Some(Arc::clone(&browser_probe));
            browser.session = Some(session_summary.clone());
            browser.diagnostics_tab = Some(DiagnosticsTab::Console);
            browser.diagnostics = Some(QaBrowserDiagnostics {
                session: session_summary,
                console: (0..12)
                    .map(|i| QaBrowserConsoleEntry {
                        level: if i % 3 == 0 { "error" } else { "log" }.to_string(),
                        text: format!("console line #{i}: checking responsive overflow"),
                        ts_ms: 1_700_000_000_000 + i,
                    })
                    .collect(),
                network_errors: Vec::new(),
            });
        });
    });

    let outer = prepaint_entity_in_window(diff_pane.clone(), DIFF_W, diff_h, window, cx);
    let pmap = probe.lock().expect("probe").clone();
    let bmap = browser_probe.lock().expect("bprobe").clone();
    let (diff_hdr, diff_body) = (
        pmap.get("diff-header").copied().unwrap_or_default(),
        pmap.get("diff-body").copied().unwrap_or_default(),
    );
    let (qa_top, qa_canvas, qa_input, qa_drawer, dev_box, dev_inner) = (
        bmap.get("qa-browser-top").copied().unwrap_or_default(),
        bmap.get("qa-browser-canvas").copied().unwrap_or_default(),
        bmap.get("qa-browser-input-row").copied().unwrap_or_default(),
        bmap.get("qa-browser-drawer").copied().unwrap_or_default(),
        bmap.get("qa-device-list-box").copied().unwrap_or_default(),
        bmap.get("qa-device-list-inner").copied().unwrap_or_default(),
    );

    println!(
        "[qa_browser] {win_w}x{win_h} ({theme:?}): diff_outer=({:.1}x{:.1}) diff_hdr_h={:.1} diff_body_h={:.1} diff_body_bottom={:.1} outer_bottom={:.1} | top_h={:.1} canvas_h={:.1} input_bottom={:.1} drawer_h={:.1} drawer_bottom={:.1} | dev_box_h={:.1} dev_inner_h={:.1}",
        px_f(outer.size.width),
        px_f(outer.size.height),
        px_f(diff_hdr.size.height),
        px_f(diff_body.size.height),
        bottom_of(diff_body),
        bottom_of(outer),
        px_f(qa_top.size.height),
        px_f(qa_canvas.size.height),
        bottom_of(qa_input),
        px_f(qa_drawer.size.height),
        bottom_of(qa_drawer),
        px_f(dev_box.size.height),
        px_f(dev_inner.size.height),
    );

    if bottom_of(diff_body) > bottom_of(outer) + EPS {
        failures.push(format!(
            "qa_browser {win_w}x{win_h}: diff_body bottom {:.1} > outer bottom {:.1}",
            bottom_of(diff_body),
            bottom_of(outer)
        ));
    }
    if bottom_of(qa_drawer) > bottom_of(outer) + EPS {
        failures.push(format!(
            "qa_browser {win_w}x{win_h}: drawer bottom {:.1} > outer bottom {:.1}",
            bottom_of(qa_drawer),
            bottom_of(outer)
        ));
    }
    if px_f(qa_canvas.size.height) < 60.0 {
        failures.push(format!(
            "qa_browser {win_w}x{win_h}: canvas crushed to {:.1}px (< 60px)",
            px_f(qa_canvas.size.height)
        ));
    }
}

fn measure_bots_pane(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let pane_w = win_w - SIDEBAR_W;
    let pane_h = win_h - CHROME_H;
    let probe = new_probe();

    let bots_pane = cx.new(|cx| {
        let mut pane = BotsPane::new(
            cx,
            BotsPaneCallbacks {
                on_run_prompt: Arc::new(|_, _| {}),
                on_toggle_state: Arc::new(|_, _| {}),
                on_set_approval_mode: Arc::new(|_, _, _| {}),
                on_toggle_estop: Arc::new(|_| {}),
                on_refresh: Arc::new(|| {}),
                on_resync_bot: Arc::new(|_| {}),
                on_open_web_bots: Arc::new(|| {}),
                on_open_confirm: Arc::new(|| {}),
                on_open_new_session: Arc::new(|| {}),
                on_submit_genui: Arc::new(|_, _, _| {}),
                on_set_browser_capabilities: Arc::new(|_, _, _| {}),
                on_resolve_browser_wall: Arc::new(|_, _, _| {}),
                on_open_mcp_settings: Arc::new(|| {}),
                on_open_routine_modal: Arc::new(|_, _| {}),
                on_toggle_routine_paused: Arc::new(|_, _, _| {}),
                on_delete_routine: Arc::new(|_, _| {}),
                on_dry_run_routine: Arc::new(|_, _| {}),
                on_open_workflow_modal: Arc::new(|_, _| {}),
                on_dry_run_workflow: Arc::new(|_, _| {}),
                on_run_workflow: Arc::new(|_, _| {}),
                on_delete_workflow: Arc::new(|_, _| {}),
                on_inspect_workflow_run: Arc::new(|_| {}),
                on_cancel_workflow_run: Arc::new(|_, _| {}),
                on_complete_workflow_handoff: Arc::new(|_, _, _, _| {}),
                on_upsert_binding: Arc::new(|_, _, _, _| {}),
                on_delete_binding: Arc::new(|_, _| {}),
                on_approve_send_preview: Arc::new(|_| {}),
                on_decide_bot_approval: Arc::new(|_, _| {}),
                on_deny_bot_approval: Arc::new(|_| {}),
                on_update_execution_mode: Arc::new(|_, _| {}),
                on_edit_bot_instructions: Arc::new(|_, _| {}),
                on_update_bot_avatar: Arc::new(|_, _| {}),
                on_update_bot_model: Arc::new(|_, _, _| {}),
                on_delete_bot: Arc::new(|_| {}),
                on_open_connections: Arc::new(|| {}),
                on_approve_qa_request: Arc::new(|_, _| {}),
                on_discard_qa_request: Arc::new(|_| {}),
                on_rerun_qa_job: Arc::new(|_, _| {}),
                on_open_task_qa: Arc::new(|_| {}),
                on_send_room_message: Arc::new(|_, _, _| {}),
                on_advance_room: Arc::new(|_, _| {}),
                on_halt_room: Arc::new(|_| {}),
                on_update_room: Arc::new(|_, _| {}),
                on_archive_room: Arc::new(|_| {}),
                on_open_image_preview: Arc::new(|_, _| {}),
                on_open_loopback_url: Arc::new(|_| {}),
            },
        );
        pane.set_theme(theme, cx);
        pane.layout_probe = Some(Arc::clone(&probe));
        let bot = BotListItemView {
            bot_id: "bot-deep-drill".to_string(),
            slug: "deep-drill".to_string(),
            execution_mode: Some("rewrite_and_execute".to_string()),
            name: "딥 드릴 전략 리서치 & 아키텍처 리뷰어".to_string(),
            role: "심층 코드·디자인 분석".to_string(),
            origin_template_id: None,
            avatar_seed: None,
            state: "active".to_string(),
            autonomy_level: 2,
            approval_mode: Some("ask_dangerous".to_string()),
            exec_tier: 2,
            policy_epoch: 1,
            soul_sha256: Some("abcdef1234567890".to_string()),
            is_primary: true,
        };
        let bot2 = BotListItemView {
            bot_id: "bot-qa-auditor".to_string(),
            slug: "qa-auditor".to_string(),
            execution_mode: None,
            name: "모바일 QA 크로스체크 검증 봇".to_string(),
            role: "QA 검증".to_string(),
            origin_template_id: None,
            avatar_seed: None,
            state: "active".to_string(),
            autonomy_level: 1,
            approval_mode: None,
            exec_tier: 1,
            policy_epoch: 1,
            soul_sha256: None,
            is_primary: false,
        };
        pane.set_bots(vec![bot, bot2], None, cx);
        pane.set_picker_providers(sample_picker_providers(), cx);
        pane.inspector_open = true;
        pane
    });

    let outer = prepaint_entity_in_window(bots_pane.clone(), pane_w, pane_h, window, cx);
    let map = probe.lock().expect("probe").clone();
    check_probe_no_vertical_crush(&format!("bots_pane {win_w}x{win_h}"), &map, failures);
    let center = map.get("bots-body-first").copied().unwrap_or_default();
    let insp = map.get("bots-body-second").copied().unwrap_or_default();
    let hero_id = map.get("bots-hero-identity").copied().unwrap_or_default();
    let hero_text = map.get("bots-hero-text").copied().unwrap_or_default();
    let hero_act = map.get("bots-hero-actions").copied().unwrap_or_default();
    let comp_card = map.get("bots-composer-card").copied().unwrap_or_default();
    let comp_hints = map.get("bots-composer-hints").copied().unwrap_or_default();
    let comp_acts = map.get("bots-composer-actions").copied().unwrap_or_default();
    let picker_b = bots_pane
        .read(cx)
        .model_picker_trigger_bounds
        .lock()
        .ok()
        .and_then(|g| *g)
        .unwrap_or_default();

    println!(
        "[bots_pane bot+insp] {win_w}x{win_h} ({theme:?}): pane={:.1} center={:.1} insp={:.1} | hero_text_w={:.1} hero_act_w={:.1} | comp_card_r={:.1} hints_r={:.1} acts_r={:.1} picker_r={:.1}",
        px_f(outer.size.width),
        px_f(center.size.width),
        px_f(insp.size.width),
        px_f(hero_text.size.width),
        px_f(hero_act.size.width),
        right_of(comp_card),
        right_of(comp_hints),
        right_of(comp_acts),
        right_of(picker_b),
    );

    if right_of(comp_acts) > right_of(comp_card) + EPS {
        failures.push(format!(
            "bots_pane {win_w}x{win_h}: composer actions right {:.1} > card right {:.1}",
            right_of(comp_acts),
            right_of(comp_card)
        ));
    }
    if px_f(hero_text.size.width) < 100.0 && px_f(center.size.width) > 260.0 {
        failures.push(format!(
            "bots_pane {win_w}x{win_h}: hero text crushed to {:.1}px (identity={:.1}, center={:.1})",
            px_f(hero_text.size.width),
            px_f(hero_id.size.width),
            px_f(center.size.width)
        ));
    }

    let strip_w = (px_f(center.size.width) - 64.0).max(200.0);
    if let Some(strip_el) = bots_pane::render_bot_activity_pill_strip(
        &[
            ("tool", "WebSearch", None),
            ("skill", "bug-reproduction", None),
            ("bot", "딥 드릴", None),
            ("tool", "mcp_very_long_tool_name_without_spaces_0123456789abcdef", None),
        ],
        ThemePalette::for_mode(theme),
    ) {
        let s_kids: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
        let s_cap = Rc::clone(&s_kids);
        let strip_wrap = div()
            .w(px(strip_w))
            .child(strip_el.on_children_prepainted(move |children, _, _| {
                *s_cap.borrow_mut() = children;
            }));
        prepaint_sized(strip_wrap.into_any_element(), strip_w, 200.0, window, cx);
        let kids = s_kids.borrow();
        let max_pill_r = kids.iter().map(|b| right_of(*b)).fold(0.0f32, f32::max);
        for (idx, b) in kids.iter().copied().enumerate() {
            check_no_vertical_crush(
                &format!("bots_pane activity strip {win_w}x{win_h}:pill-{idx}"),
                b,
                failures,
            );
        }
        if max_pill_r > strip_w + EPS {
            failures.push(format!(
                "bots_pane activity strip {win_w}x{win_h}: pill right {max_pill_r:.1} > strip {strip_w:.1}"
            ));
        }
    }

    probe.lock().expect("clear").clear();
    bots_pane.update(cx, |pane, cx| {
        let room = RoomSummary {
            room_id: "room-1".to_string(),
            name: "다중 봇 협업 아키텍처 리뷰 및 UI 실측 점검 룸".to_string(),
            mode: "coordinator".to_string(),
            state: "ACTIVE".to_string(),
            turn_owner: Some("bot-deep-drill".to_string()),
            turn_seq: 2,
            hop_count: 1,
            max_hops: 6,
            members: vec![
                RoomMemberRef::Id("bot-deep-drill".to_string()),
                RoomMemberRef::Id("bot-qa-auditor".to_string()),
            ],
            ..Default::default()
        };
        pane.set_rooms(vec![room], cx);
        pane.select_room(Some("room-1".to_string()), cx);
    });

    let room_outer = prepaint_entity_in_window(bots_pane.clone(), pane_w, pane_h, window, cx);
    let rmap = probe.lock().expect("probe").clone();
    let r_badges = rmap.get("bots-room-badges").copied().unwrap_or_default();
    let r_ctrls = rmap.get("bots-room-controls").copied().unwrap_or_default();
    let r_hint = rmap.get("bots-room-hint").copied().unwrap_or_default();
    let r_sub = rmap.get("bots-room-submit").copied().unwrap_or_default();
    println!(
        "[bots_pane room] {win_w}x{win_h} ({theme:?}): pane_r={:.1} badges_r={:.1} ctrls_r={:.1} | hint_r={:.1} submit_l={:.1} submit_r={:.1}",
        right_of(room_outer),
        right_of(r_badges),
        right_of(r_ctrls),
        right_of(r_hint),
        px_f(r_sub.origin.x),
        right_of(r_sub),
    );
    if right_of(r_sub) > right_of(room_outer) + EPS {
        failures.push(format!(
            "bots_pane room {win_w}x{win_h}: submit right {:.1} > pane right {:.1}",
            right_of(r_sub),
            right_of(room_outer)
        ));
    }
    if right_of(r_ctrls) > right_of(room_outer) + EPS {
        failures.push(format!(
            "bots_pane room {win_w}x{win_h}: controls right {:.1} > pane right {:.1}",
            right_of(r_ctrls),
            right_of(room_outer)
        ));
    }
}

fn measure_thread_pane(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let center_w = win_w - SIDEBAR_W - DIFF_W;
    let pane_h = win_h - CHROME_H;
    let probe = new_probe();

    let thread_pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(
            cx,
            Arc::new(|_| {}),
            Arc::new(|| {}),
            Arc::new(|| {}),
        );
        pane.theme_mode = theme;
        pane.show_header = true;
        pane.session_title = "매우 긴 한국어 작업 대화 제목이 상태 배지를 화면 밖으로 밀어내지 않아야 합니다".to_string();
        pane.session_status = "running".to_string();
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.set_model_picker_state(sample_picker_providers(), None, false, cx);
        pane
    });

    let outer = prepaint_entity_in_window(thread_pane.clone(), center_w, pane_h, window, cx);
    let map = probe.lock().expect("probe").clone();
    check_probe_no_vertical_crush(&format!("thread_pane {win_w}x{win_h}"), &map, failures);
    let hdr_title = map.get("thread-header-title").copied().unwrap_or_default();
    let hdr_badge = map.get("thread-header-badge").copied().unwrap_or_default();
    let comp_hints = map.get("thread-composer-hints").copied().unwrap_or_default();
    let comp_acts = map.get("thread-composer-actions").copied().unwrap_or_default();
    let send_btn = map.get("thread-send-btn").copied().unwrap_or_default();

    println!(
        "[thread_pane+diff] {win_w}x{win_h} (center={center_w:.0}, {theme:?}): pane_r={:.1} hdr_title_w={:.1} hdr_badge_r={:.1} | hints_r={:.1} acts_r={:.1} send_r={:.1}",
        right_of(outer),
        px_f(hdr_title.size.width),
        right_of(hdr_badge),
        right_of(comp_hints),
        right_of(comp_acts),
        right_of(send_btn),
    );

    if right_of(hdr_badge) > right_of(outer) + EPS {
        failures.push(format!(
            "thread_pane {win_w}x{win_h}: header badge right {:.1} > pane right {:.1}",
            right_of(hdr_badge),
            right_of(outer)
        ));
    }
    if right_of(send_btn) > right_of(outer) + EPS || right_of(comp_acts) > right_of(outer) + EPS {
        failures.push(format!(
            "thread_pane {win_w}x{win_h}: composer actions/send ({:.1}/{:.1}) > pane right {:.1}",
            right_of(comp_acts),
            right_of(send_btn),
            right_of(outer)
        ));
    }

    measure_thread_continuity(window, cx, &thread_pane, center_w, pane_h, &probe);
}

fn measure_thread_continuity(
    window: &mut Window,
    cx: &mut App,
    pane: &Entity<ThreadPane>,
    width: f32,
    height: f32,
    probe: &ProbeMap,
) {
    let message = |ix: i32| ThreadItemView {
        id: format!("message-{ix}"),
        badge: "에이전트".into(),
        role_kind: ThreadRoleKind::Assistant,
        body: format!("줄바꿈과 대화 위치를 확인하는 메시지 {ix}"),
        meta: None,
        file_evidence: None,
    };
    let mut rows: Vec<_> = (0..30).map(message).collect();
    let refresh = |cx: &mut App, rows: &[ThreadItemView]| {
        pane.update(cx, |pane, cx| {
            pane.set_items("scroll".into(), rows.to_vec());
            cx.notify();
        });
    };
    let draw = |window: &mut Window, cx: &mut App| {
        prepaint_entity_in_window(pane.clone(), width, height, window, cx);
    };
    pane.update(cx, |pane, _| {
        pane.begin_session_load("scroll");
        pane.session_status = "idle".into();
    });
    refresh(cx, &rows);
    draw(window, cx);
    let list = pane.read(cx).transcript_probe().0.clone();
    assert_eq!(list.logical_scroll_top().item_ix, 30);
    list.scroll_to(gpui::ListOffset { item_ix: 8, offset_in_item: px(11.) });
    draw(window, cx);
    let before = list.bounds_for_item(8).expect("visible anchor before update");
    rows.splice(0..0, [message(-2), message(-1)]);
    refresh(cx, &rows);
    draw(window, cx);
    assert!(pane.read(cx).transcript_probe().1.is_none(), "history is not unread");
    rows[2].body.push_str("\n\n긴 문단이 추가되어 이전 메시지 높이가 바뀝니다.");
    rows[31].body.push_str(" 이어지는 답변");
    refresh(cx, &rows);
    draw(window, cx);
    assert!(pane.read(cx).transcript_probe().1.is_none(), "tokens are not messages");
    pane.update(cx, |pane, cx| {
        pane.open_search(window, cx);
        gpui::EntityInputHandler::replace_text_in_range(pane, None, "메시지 30", window, cx);
    });
    draw(window, cx);
    assert_eq!(pane.read(cx).transcript_probe().0.item_count(), 0);
    rows.push(message(30));
    refresh(cx, &rows);
    draw(window, cx);
    assert_eq!(pane.read(cx).transcript_probe().0.item_count(), 1);
    pane.update(cx, |pane, cx| pane.close_search(cx));
    draw(window, cx);
    let after = list.bounds_for_item(10).expect("same visible anchor after insert");
    assert_eq!(list.logical_scroll_top().item_ix, 10);
    assert!((px_f(before.top()) - px_f(after.top())).abs() <= EPS);
    assert_eq!(pane.read(cx).transcript_probe().1, Some("message-30"));
    pane.update(cx, |pane, cx| pane.open_search(window, cx));
    draw(window, cx);
    assert_eq!(pane.read(cx).transcript_probe().1, Some("message-30"));
    pane.update(cx, |pane, cx| pane.close_search(cx));
    draw(window, cx);
    assert_eq!(list.logical_scroll_top().item_ix, 10);
    assert_eq!(list.logical_scroll_top().offset_in_item, px(11.));
    assert_eq!(pane.read(cx).transcript_probe().1, Some("message-30"));
    let (viewport, jump) = {
        let map = probe.lock().unwrap();
        (map["thread-list"], map["thread-jump"])
    };
    println!(
        "[thread continuity] {width}x{height} {:?}: anchor {:.1} → {:.1}, viewport bottom {:.1}, jump top {:.1}",
        pane.read(cx).theme_mode, px_f(before.top()), px_f(after.top()),
        bottom_of(viewport), px_f(jump.top()),
    );
    assert!(viewport.size.height > px(0.) && jump.size.height > px(0.));
    assert!(bottom_of(viewport) <= px_f(jump.top()) + EPS, "jump covers transcript");
    rows.remove(10);
    rows.extend((31..51).map(message));
    refresh(cx, &rows);
    draw(window, cx);
    let top = list.logical_scroll_top();
    assert_eq!(rows[top.item_ix].id, "message-9", "fold should retain next visible row");
    assert_eq!(top.offset_in_item, px(0.));
    assert_eq!(pane.read(cx).transcript_probe().1, Some("message-30"));
    let unread_ix = rows.iter().position(|row| row.id == "message-30").unwrap();
    let unread_top = gpui::ListOffset { item_ix: unread_ix, offset_in_item: px(0.) };
    list.scroll_to(unread_top);
    draw(window, cx);
    let marked_height = list.bounds_for_item(unread_ix).expect("visible unread row").size.height;
    list.scroll_to(gpui::ListOffset { item_ix: list.item_count(), offset_in_item: px(0.) });
    draw(window, cx);
    assert!(pane.read(cx).transcript_probe().1.is_none());
    assert!(!probe.lock().unwrap().contains_key("thread-jump"));
    list.scroll_to(unread_top);
    draw(window, cx);
    let read_height = list.bounds_for_item(unread_ix).expect("visible read row").size.height;
    assert!(marked_height > read_height, "unread divider must add visible height");
    list.scroll_to(gpui::ListOffset { item_ix: list.item_count(), offset_in_item: px(0.) });
    rows.push(message(51));
    refresh(cx, &rows);
    draw(window, cx);
    assert_eq!(list.logical_scroll_top().item_ix, list.item_count());
    list.scroll_to(gpui::ListOffset { item_ix: 4, offset_in_item: px(5.) });
    rows.extend([message(52), message(53)]);
    refresh(cx, &rows);
    assert_eq!(pane.read(cx).transcript_probe().1, Some("message-52"));
    rows.retain(|item| item.id != "message-52");
    refresh(cx, &rows);
    assert_eq!(pane.read(cx).transcript_probe().1, Some("message-53"));
    pane.update(cx, |pane, cx| {
        pane.begin_session_load("another");
        pane.set_items("another".into(), vec![message(1)]);
        cx.notify();
    });
    draw(window, cx);
    assert_eq!(list.logical_scroll_top().item_ix, 1);
    assert!(pane.read(cx).transcript_probe().1.is_none());
    assert!(!probe.lock().unwrap().contains_key("thread-jump"));
}

fn measure_turn_diff(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    use crate::thread_pane::{ThreadItemView, ThreadRoleKind};
    use desk_protocol::Item;
    use serde_json::json;

    for width in [320.0, 780.0] {
        for count in [0, 1, 6, 24, 64] {
            let mut raw = json!({"id":"history","kind":"assistant_message","status":"completed","text":"확인한 파일 기록입니다."});
            if count != 0 {
                let files: Vec<_> = (0..count).map(|n| json!({
                    "path":format!("src/대화/지난_응답의_파일_기록_{n}.rs"),
                    "action":"edit","state":"reported",
                    "patch":"+이전 답변을 다시 열어도 그 답변에 저장된 파일 기록만 보여 줍니다. 긴 변경 내용은 좁은 창에서 여러 줄에 걸쳐 표시합니다."
                })).collect();
                raw["fileEvidence"] = json!({"files":files,"truncated":count == 64});
            }
            let Item::AssistantMessage(message) = serde_json::from_value(raw).unwrap() else {
                panic!("missing assistant message")
            };
            let probe = new_probe();
            let pane = cx.new(|cx| {
                let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
                pane.layout_probe = Some(probe.clone());
                pane.session_id = Some("session".into());
                pane.set_items("session".into(), vec![ThreadItemView {
                    id: message.id, badge: "에이전트".into(), role_kind: ThreadRoleKind::Assistant,
                    body: message.text, meta: None, file_evidence: message.file_evidence,
                }]);
                pane
            });
            for phase in if count == 0 { &["missing"][..] } else { &["compact", "expanded", "collapsed"][..] } {
                if *phase == "expanded" || *phase == "collapsed" {
                    pane.update(cx, |p, cx| p.toggle_file_record(0, "history", cx));
                }
                probe.lock().unwrap().clear();
                let outer = prepaint_entity_in_window(pane.clone(), width, 720.0, window, cx);
                let map = probe.lock().unwrap();
                let case = format!("turn_diff/{phase} width={width} records={count}");
                let Some(summary) = map.get("file-summary").copied() else {
                    failures.push(format!("{case}: missing response summary"));
                    continue;
                };
                let details = map.get("file-details").copied();
                println!("{case} summary={summary:?} details={details:?} title={:?} state={:?} patch={:?}",
                    map.get("file-summary-text"), map.get("file-state-text"), map.get("file-patch-text"));
                if right_of(summary) > right_of(outer) + EPS || summary.origin.x < outer.origin.x
                    || px_f(summary.size.width) < 64.0 || px_f(summary.size.height) > 40.0
                    || px_f(summary.size.height) < 12.0 || details.is_some() != (*phase == "expanded")
                {
                    failures.push(format!("{case}: unexpected compact size or disclosure state"));
                }
                check_probe_no_vertical_crush(&case, &map, failures);
                if count == 0 { continue; }
                let title = map.get("file-summary-text").expect("missing disclosure text");
                if px_f(title.size.width) < 64.0 || px_f(title.size.height) > 28.0
                    || right_of(*title) > right_of(summary) + EPS {
                    failures.push(format!("{case}: clipped disclosure text"));
                }
                if let Some(details) = details {
                    let state = map.get("file-state-text").expect("missing state text");
                    let patch = map.get("file-patch-text").expect("missing patch text");
                    if px_f(details.size.height) < count as f32 * 54.0
                        || px_f(details.origin.y) < bottom_of(summary) - EPS
                        || right_of(details) > right_of(outer) + EPS
                        || px_f(state.size.width) < 64.0 || px_f(state.size.height) > 28.0
                        || px_f(patch.size.width) < 100.0 || px_f(patch.size.height) > 144.0
                        || (width == 320.0 && px_f(patch.size.height) < 32.0)
                        || bottom_of(*patch) > bottom_of(details) + EPS
                        || right_of(*patch) > right_of(details) + EPS
                    {
                        failures.push(format!("{case}: clipped or crushed expanded file record"));
                    }
                }
            }
        }
    }
}

fn measure_task_pane(
    window: &mut Window,
    cx: &mut App,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let task_pane = cx.new(|cx| {
        let mut pane = TaskListPane::new(
            cx,
            SidebarCallbacks {
                on_select_session: Arc::new(|_| {}),
                on_new_session: Arc::new(|| {}),
                on_select_project: Arc::new(|_| {}),
                on_select_project_task: Arc::new(|_, _| {}),
                on_new_task_for_project: Arc::new(|_| {}),
                on_delete_project: Arc::new(|_| {}),
                on_delete_project_task: Arc::new(|_, _| {}),
                on_discard_draft: Arc::new(|_| {}),
                on_add_project: Arc::new(|| {}),
                on_select_bot: Arc::new(|_| {}),
                on_delete_bot: Arc::new(|_| {}),
                on_select_room: Arc::new(|_| {}),
                on_create_room: Arc::new(|| {}),
                on_add_bot: Arc::new(|| {}),
                on_select_home: Arc::new(|| {}),
                on_select_confirm: Arc::new(|| {}),
                on_select_connections: Arc::new(|| {}),
                on_open_workflows: Arc::new(|| {}),
                on_select_schedule: Arc::new(|| {}),
                on_select_settings: Arc::new(|| {}),
                on_open_web: Arc::new(|| {}),
                on_toggle_theme: Arc::new(|| {}),
                on_open_task_qa: Arc::new(|_| {}),
            },
        );
        pane.theme_mode = theme;
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.sessions = vec![TaskSessionItem {
            id: "s-1".to_string(),
            title: "아주 긴 작업 제목이 사이드바 상태 배지를 오른쪽 밖으로 밀어내는지 실측".to_string(),
            status: "running".to_string(),
            project_id: Some("p-1".to_string()),
        }];
        pane.filter_composer.replace_text_in_range(None, "아주");
        pane
    });

    let outer = prepaint_entity_in_window(task_pane.clone(), SIDEBAR_W, win_h, window, cx);
    let map = probe.lock().expect("probe").clone();
    let row_card = map.get("task-row-0-card").copied().unwrap_or_default();
    let row_left = map.get("task-row-0-left").copied().unwrap_or_default();
    let row_badge = map.get("task-row-0-badge").copied().unwrap_or_default();
    let f_input = map.get("tasks-filter-input").copied().unwrap_or_default();
    let f_trail = map.get("tasks-filter-trail").copied().unwrap_or_default();

    println!(
        "[task_pane] {SIDEBAR_W:.0}x{win_h} ({theme:?}): outer_r={:.1} row_card_r={:.1} row_left_r={:.1} row_badge_r={:.1} | filter_input_r={:.1} filter_trail_r={:.1}",
        right_of(outer),
        right_of(row_card),
        right_of(row_left),
        right_of(row_badge),
        right_of(f_input),
        right_of(f_trail),
    );

    if right_of(row_badge) > right_of(row_card) + EPS || px_f(row_badge.size.width) < 10.0 {
        failures.push(format!(
            "task_pane: task row badge clipped/pushed (badge_r={:.1}, badge_w={:.1}, card_r={:.1})",
            right_of(row_badge),
            px_f(row_badge.size.width),
            right_of(row_card)
        ));
    }
    if right_of(f_trail) > right_of(outer) + EPS {
        failures.push(format!(
            "task_pane: filter trailing button {:.1} > outer {:.1}",
            right_of(f_trail),
            right_of(outer)
        ));
    }
}

fn measure_working_card(
    window: &mut Window,
    cx: &mut App,
    width: f32,
    palette: &'static ThemePalette,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let avatar = resolve_bot_avatar(None, "bot-1", palette.agents.len());
    let room = WorkingRoomData {
        id: "wk-room-1".to_string(),
        room_name: "매우 긴 협업 방 이름 — 아키텍처·디자인·프론트엔드·백엔드 동시 검토방".to_string(),
        entries: vec![WorkingRoomEntry {
            card: WorkingCardData {
                id: "wk-1".to_string(),
                header: WorkingHeaderKind::Bot(WorkingBotIdentity {
                    name: "딥 드릴".to_string(),
                    avatar,
                }),
                stage: WorkingStage::UsingTools,
                visual_state: WorkingVisualState::Active,
                elapsed_ms: 12_000,
                phase_label: Some("실측 검증 진행 중".to_string()),
                done_summary: None,
                steps: vec![WorkingStep {
                    kind: WorkingStepKind::RunCommand,
                    label: "cargo clippy --all-targets".to_string(),
                    detail: Some("experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs".to_string()),
                    status: WorkingStepStatus::Done,
                }],
                streaming_prose: None,
                note: Some(WorkingNote {
                    kind: WorkingNoteKind::Warn,
                    lead: Some("긴 주의 제목".to_string()),
                    body: "https://example.com/very/long/unspaced/url/inside/working/note/bar".to_string(),
                }),
                details: WorkingDetails::default(),
                details_expanded: false,
                waiting_in_room: false,
            },
            callbacks: Default::default(),
        }],
        on_stop_all: Some(Arc::new(|_| {})),
    };

    let room_el = render_working_room_observed(&room, palette, Some(Arc::clone(&probe)));
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let capture = Rc::clone(&slot);
    let root = div()
        .w(px(width))
        .on_children_prepainted(move |children, _, _| {
            if let Some(b) = children.first().copied() {
                *capture.borrow_mut() = Some(b);
            }
        })
        .child(room_el);
    prepaint_sized(root.into_any_element(), width, 600.0, window, cx);
    let card_b = slot.borrow().unwrap_or_default();
    let map = probe.lock().expect("probe").clone();
    let r_name = map.get("wk-room-name").copied().unwrap_or_default();
    let r_count = map.get("wk-room-count").copied().unwrap_or_default();
    let r_stop = map.get("wk-room-stop-all").copied().unwrap_or_default();

    println!(
        "[working_card] w={width:.0}: card_r={:.1} name_w={:.1} count_r={:.1} stop_r={:.1}",
        right_of(card_b),
        px_f(r_name.size.width),
        right_of(r_count),
        right_of(r_stop),
    );
    if right_of(r_stop) > right_of(card_b) + EPS {
        failures.push(format!(
            "working_card w={width:.0}: stop_all right {:.1} > card right {:.1}",
            right_of(r_stop),
            right_of(card_b)
        ));
    }
}

fn measure_schedule_pane(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let pane_w = win_w - SIDEBAR_W;
    let pane_h = win_h - CHROME_H;
    let probe = new_probe();
    let schedule_pane = cx.new(|cx| {
        let mut pane = SchedulePane::new(
            cx,
            SchedulePaneCallbacks {
                on_reload_range: Arc::new(|_, _, _, _| {}),
                on_new_schedule: Arc::new(|| {}),
                on_edit_routine: Arc::new(|_, _| {}),
                on_run_routine: Arc::new(|_, _| {}),
                on_toggle_pause: Arc::new(|_, _, _| {}),
                on_open_bot: Arc::new(|_| {}),
                on_open_automations: Arc::new(|| {}),
            },
        );
        pane.set_theme(theme, cx);
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.reload_current_range(cx);
        let (from_ms, to_ms, tz_min) = pane.current_query_window();
        let day_ms = from_ms + 9 * 3_600_000;
        let occurrences: Vec<ScheduleOccurrenceItem> = (0..10)
            .map(|i| ScheduleOccurrenceItem {
                id: format!("occ-{i}"),
                routine_id: format!("rt-{i}"),
                bot_id: "bot-1".to_string(),
                bot_name: "딥 드릴".to_string(),
                bot_avatar_key: None,
                title: format!("일정 항목 #{i} 긴 제목"),
                scheduled_at_ms: day_ms + i * 600_000,
                status: "scheduled".to_string(),
                run_id: None,
                schedule_summary: "0 9 * * *".to_string(),
            })
            .collect();
        let upcoming: Vec<ScheduleUpcomingItem> = (0..3)
            .map(|i| ScheduleUpcomingItem {
                routine_id: format!("rt-{i}"),
                bot_id: "bot-1".to_string(),
                bot_name: "딥 드릴".to_string(),
                bot_avatar_key: None,
                title: format!("예정된 실행 #{i}"),
                scheduled_at_ms: day_ms + i * 3_600_000,
                status: "scheduled".to_string(),
                schedule_summary: "0 9 * * *".to_string(),
            })
            .collect();
        pane.apply_calendar_result(
            1,
            Ok(ScheduleCalendarResponse {
                timezone: if tz_min == 540 { "Asia/Seoul" } else { "UTC" }.to_string(),
                start_ms: from_ms,
                end_ms: to_ms,
                routines: Vec::<ScheduleRoutineItem>::new(),
                occurrences,
                upcoming,
            }),
            cx,
        );
        pane
    });

    let outer = prepaint_entity_in_window(schedule_pane, pane_w, pane_h, window, cx);
    let map = probe.lock().expect("probe").clone();
    let cal_col = map.get("schedule-calendar-col").copied().unwrap_or_default();
    let up_col = map.get("schedule-upcoming-sidebar").copied().unwrap_or_default();
    let week_col0 = map.get("schedule-week-col-0").copied().unwrap_or_default();

    println!(
        "[schedule_pane] {win_w}x{win_h} ({theme:?}): pane={:.1}x{:.1} cal_col={:.1}x{:.1} up_col={:.1}x{:.1} week_col0_w={:.1}",
        px_f(outer.size.width),
        px_f(outer.size.height),
        px_f(cal_col.size.width),
        px_f(cal_col.size.height),
        px_f(up_col.size.width),
        px_f(up_col.size.height),
        px_f(week_col0.size.width),
    );

    if px_f(week_col0.size.width) < 60.0 {
        failures.push(format!(
            "schedule_pane {win_w}x{win_h}: week column starved to {:.1}px (< 60px)",
            px_f(week_col0.size.width)
        ));
    }
}

fn measure_inbox_pane(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let pane_w = win_w - SIDEBAR_W;
    let pane_h = win_h - CHROME_H;
    let probe = new_probe();
    let inbox_pane = cx.new(|cx| {
        let mut pane = InboxPane::new(
            cx,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
        );
        pane.theme_mode = theme;
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.set_items(vec![InboxItemView {
            id: "inbox-1".to_string(),
            kind: "approval".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "매우 긴 승인 요청 제목이 대화·승인·거절·숨기기 버튼을 오른쪽 밖으로 밀어내지 않아야 함".to_string(),
            body: "이 요청은 긴 한국어 설명과 함께 승인 사유를 표시하며 116px 고정 높이에서 잘리지 않아야 합니다.".to_string(),
            project_id: Some("p-1".to_string()),
            session_id: Some("s-1".to_string()),
            request_id: Some("req-1".to_string()),
        }]);
        pane.selected_item_id = Some("inbox-1".to_string());
        pane
    });

    let outer = prepaint_entity_in_window(inbox_pane, pane_w, pane_h, window, cx);
    let map = probe.lock().expect("probe").clone();
    check_probe_no_vertical_crush(&format!("inbox_pane {win_w}x{win_h}"), &map, failures);
    let list_col = map.get("inbox-list-col").copied().unwrap_or_default();
    let detail = map.get("inbox-detail-panel").copied().unwrap_or_default();
    let row_card = map.get("inbox-row-0-card").copied().unwrap_or_default();
    let row_title = map.get("inbox-row-0-title").copied().unwrap_or_default();
    let row_acts = map.get("inbox-row-0-actions").copied().unwrap_or_default();

    println!(
        "[inbox_pane] {win_w}x{win_h} ({theme:?}): pane={:.1} list_w={:.1} detail_w={:.1} | card_r={:.1} title_w={:.1} acts_r={:.1}",
        px_f(outer.size.width),
        px_f(list_col.size.width),
        px_f(detail.size.width),
        right_of(row_card),
        px_f(row_title.size.width),
        right_of(row_acts),
    );

    if px_f(list_col.size.width) < 320.0 && pane_w >= 640.0 {
        failures.push(format!(
            "inbox_pane {win_w}x{win_h}: list_col starved to {:.1}px (< 320px)",
            px_f(list_col.size.width)
        ));
    }
    if right_of(row_acts) > right_of(row_card) + EPS {
        failures.push(format!(
            "inbox_pane {win_w}x{win_h}: row actions right {:.1} > card right {:.1}",
            right_of(row_acts),
            right_of(row_card)
        ));
    }
}

fn measure_qa_marketplace_media_accounts_banners(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let palette = ThemePalette::for_mode(theme);
    let narrow_w = win_w - SIDEBAR_W - DIFF_W;
    let pane_w = win_w - SIDEBAR_W;
    let pane_h = win_h - CHROME_H;

    let qa_probe = new_probe();
    let qa_pane = cx.new(|cx| {
        let mut pane = QaPane::new(QaPaneCallbacks {
            on_open_browser: Arc::new(|| {}),
            on_refresh: Arc::new(|_, _| {}),
            on_create_request: Arc::new(|_, _, _| {}),
            on_approve_request: Arc::new(|_, _| {}),
            on_discard_request: Arc::new(|_| {}),
            on_cancel_job: Arc::new(|_, _, _| {}),
            on_rerun_job: Arc::new(|_, _| {}),
        });
        pane.theme_mode = theme;
        pane.layout_probe = Some(Arc::clone(&qa_probe));
        pane.set_requests(
            vec![QaRequest {
                request_id: "qa-req-1".to_string(),
                project_id: "p-1".to_string(),
                af_run: "run-1".to_string(),
                card_key: None,
                af_request_id: None,
                commit_sha: "abc1234def5678".to_string(),
                suite_id: "smoke".to_string(),
                suite_version: "1".to_string(),
                required_platforms: vec![QaPlatform::Android, QaPlatform::Ios],
                payload_sha256: "deadbeef12345678".to_string(),
                state: QaRequestState::Approved,
                approved_by: Some("owner".to_string()),
                approved_at: None,
                participants: vec!["bot-1".to_string()],
                requested_by_bot_id: None,
                bot_note: Some("확인 요청".to_string()),
                discarded_at: None,
                node_online: true,
                attempts: vec![QaAttempt {
                    attempt: 1,
                    platform: QaPlatform::Android,
                    state: QaJobState::Reported,
                    cause: String::new(),
                    cancel_requested_at: None,
                    node_id: None,
                    reason_code: None,
                    binding_chain: None,
                    result: None,
                    artifacts: vec![],
                }],
                is_af_run_done: false,
            }],
            cx,
        );
        pane
    });
    let qa_outer = prepaint_entity_in_window(qa_pane, narrow_w, pane_h, window, cx);
    let qmap = qa_probe.lock().expect("qprobe").clone();
    let qa_card = qmap.get("qa-platform-card-0").copied().unwrap_or_default();
    println!(
        "[qa_pane] center={narrow_w:.0} ({theme:?}): outer_w={:.1} card0_w={:.1}",
        px_f(qa_outer.size.width),
        px_f(qa_card.size.width)
    );
    if right_of(qa_card) > right_of(qa_outer) + EPS {
        failures.push(format!(
            "qa_pane {win_w}x{win_h}: platform card right {:.1} > outer right {:.1}",
            right_of(qa_card),
            right_of(qa_outer)
        ));
    }

    let tmp_dir = std::env::temp_dir().join(format!("desk-gpui-pane-audit-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let img_path = tmp_dir.join("sample.png");
    if !img_path.exists() {
        let pixels = vec![120u8; 64 * 64 * 4];
        let mut buf = Vec::new();
        let _ = PngEncoder::new(&mut buf).write_image(&pixels, 64, 64, ExtendedColorType::Rgba8);
        let _ = std::fs::write(&img_path, buf);
    }
    let gallery = ImagePreviewGallery::new(
        (0..20)
            .map(|i| ChatImageRef {
                label: format!("스크린샷 시안 번호 #{i} 긴 이름"),
                raw_target: img_path.to_string_lossy().to_string(),
                path: img_path.clone(),
            })
            .collect(),
        0,
    )
    .expect("gallery");
    let preview_children: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let preview_cap = Rc::clone(&preview_children);
    let preview_el = render_image_preview_panel_observed(
        &gallery,
        palette,
        ImagePreviewPanelCallbacks {
            on_prev: Arc::new(|| {}),
            on_next: Arc::new(|| {}),
            on_select: Arc::new(|_| {}),
            on_close: Arc::new(|| {}),
        },
        Some(Rc::new(move |children| {
            *preview_cap.borrow_mut() = children;
        })),
    );
    prepaint_sized(
        preview_el.into_any_element(),
        IMAGE_PREVIEW_PANE_WIDTH_PX,
        pane_h,
        window,
        cx,
    );
    let p_kids = preview_children.borrow();
    let stage_h = p_kids.get(1).map(|b| px_f(b.size.height)).unwrap_or(0.0);
    let footer_h = p_kids.get(2).map(|b| px_f(b.size.height)).unwrap_or(0.0);
    println!(
        "[media_preview] {}x{pane_h:.0} (20 imgs, {theme:?}): stage_h={stage_h:.1} footer_h={footer_h:.1}",
        IMAGE_PREVIEW_PANE_WIDTH_PX
    );
    if stage_h < 120.0 {
        failures.push(format!(
            "media_preview {win_w}x{win_h}: 20 images crushed stage_h to {stage_h:.1}px (< 120px)"
        ));
    }
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let acct_probe = new_probe();
    let acct_state = ProviderAccountsViewState {
        registry: Default::default(),
        installed_providers: vec![ProviderInfo {
            id: "anthropic".to_string(),
            display_name: "Anthropic".to_string(),
            capabilities: Default::default(),
            models: vec![],
        }],
        disabled_providers: vec![],
        accounts: vec![
            ProviderAccountWithStatus {
                account: ProviderAccount {
                    id: "acct-custom-1".to_string(),
                    provider_kind: "anthropic".to_string(),
                    label: "프로덕션 메인 구독 계정 긴 라벨".to_string(),
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: ProfileIsolation::IsolatedDir,
                    profile_dir: None,
                    vault_secret_ref: None,
                    endpoint_url: None,
                    enabled: true,
                    priority: 0,
                    default_model: None,
                    default_effort: None,
                    created_at: String::new(),
                    updated_at: String::new(),
                    archived_at: None,
                },
                status: ProviderAccountStatus {
                    account_id: "acct-custom-1".to_string(),
                    auth_state: AccountAuthState::Ready,
                    account_email: Some("owner@example.com".to_string()),
                    login_expires_at: None,
                    quota_snapshot: AccountQuotaSnapshot {
                        worst_remaining_percent: Some(82.0),
                        ..Default::default()
                    },
                    cooldown_until: None,
                    last_checked_at: None,
                    host_compatibility: HostCompatibility::LocalAndCloud,
                    error_message: None,
                },
            },
            ProviderAccountWithStatus {
                account: ProviderAccount {
                    id: "acct-custom-2".to_string(),
                    provider_kind: "openai".to_string(),
                    label: "보조 계정".to_string(),
                    auth_mode: ProviderAccountAuthMode::ApiKey,
                    profile_isolation: ProfileIsolation::IsolatedDir,
                    profile_dir: None,
                    vault_secret_ref: None,
                    endpoint_url: None,
                    enabled: true,
                    priority: 1,
                    default_model: None,
                    default_effort: None,
                    created_at: String::new(),
                    updated_at: String::new(),
                    archived_at: None,
                },
                status: ProviderAccountStatus {
                    account_id: "acct-custom-2".to_string(),
                    auth_state: AccountAuthState::Ready,
                    account_email: None,
                    login_expires_at: None,
                    quota_snapshot: AccountQuotaSnapshot::default(),
                    cooldown_until: None,
                    last_checked_at: None,
                    host_compatibility: HostCompatibility::LocalAndCloud,
                    error_message: None,
                },
            },
        ],
        host_kind: HostDeploymentKind::LocalMac,
        is_b_off: false,
        windows: vec![],
        auto_switch_on_limit: true,
        return_on_reset: true,
        scopes: AutoFailoverScopes::default(),
        failover_chain: vec![FailoverModelRef {
            provider: "anthropic".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            effort: None,
            account_id: Some("acct-custom-1".to_string()),
        }],
        busy: false,
        error_message: None,
        probing_account_id: None,
        login_command: None,
        login_command_notice: None,
    };
    let acct_el = render_provider_accounts_settings_observed(
        &acct_state,
        palette,
        |_| {},
        Some(Arc::clone(&acct_probe)),
    );
    let acct_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let acct_cap = Rc::clone(&acct_slot);
    prepaint_sized(
        div()
            .w(px(pane_w))
            .on_children_prepainted(move |children, _, _| {
                if let Some(b) = children.first().copied() {
                    *acct_cap.borrow_mut() = Some(b);
                }
            })
            .child(acct_el)
            .into_any_element(),
        pane_w,
        pane_h,
        window,
        cx,
    );
    let amap = acct_probe.lock().expect("aprobe").clone();
    check_probe_no_vertical_crush(&format!("provider_accounts {win_w}x{win_h}"), &amap, failures);
    let acct_info = amap.get("acct-row-0-info").copied().unwrap_or_default();
    let acct_acts = amap.get("acct-row-0-actions").copied().unwrap_or_default();
    let acct_outer = acct_slot.borrow().unwrap_or_default();
    println!(
        "[provider_accounts] w={pane_w:.0} ({theme:?}): outer_r={:.1} info_w={:.1} actions_r={:.1}",
        right_of(acct_outer),
        px_f(acct_info.size.width),
        right_of(acct_acts),
    );
    if right_of(acct_acts) > right_of(acct_outer) + EPS {
        failures.push(format!(
            "provider_accounts {win_w}x{win_h}: actions right {:.1} > outer right {:.1}",
            right_of(acct_acts),
            right_of(acct_outer)
        ));
    }

    let abort_entry = PinnedAbortEntry {
        card_key: "very-long-card-key-identifier-without-spaces-0123456789".to_string(),
        pinned_target: AbortTarget::Run {
            run: "run_very_long_identifier_0123456789abcdef0123456789abcdef".to_string(),
            project: "proj".to_string(),
        },
        banner: RequestBanner::Unknown {
            target: AbortTarget::Run {
                run: "run_very_long_identifier_0123456789abcdef0123456789abcdef".to_string(),
                project: "proj".to_string(),
            },
            board_shows_no_marker: false,
        },
        want_cancel: true,
    };
    if let Some(banner_el) = render_abort_request_banner(&abort_entry, true, palette, |_, _| {}) {
        let b_kids: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
        let b_cap = Rc::clone(&b_kids);
        let wrapped = div()
            .w(px(narrow_w))
            .child(banner_el.on_children_prepainted(move |children, _, _| {
                *b_cap.borrow_mut() = children;
            }));
        prepaint_sized(wrapped.into_any_element(), narrow_w, 300.0, window, cx);
        let kids = b_kids.borrow();
        let right_max = kids.iter().map(|b| right_of(*b)).fold(0.0f32, f32::max);
        println!(
            "[banners abort] w={narrow_w:.0} ({theme:?}): max_child_r={right_max:.1} limit={narrow_w:.1}"
        );
        if right_max > narrow_w + EPS {
            failures.push(format!(
                "banners abort w={narrow_w:.0}: child right {right_max:.1} > container {narrow_w:.1}"
            ));
        }
    }

    let mcp_probe = new_probe();
    let mcp_pane = cx.new(|cx| {
        let mut pane = McpMarketplacePane::new(
            cx,
            McpMarketplaceCallbacks {
                on_refresh: Arc::new(|| {}),
                on_open_install: Arc::new(|_, _| {}),
                on_test_install: Arc::new(|_| {}),
                on_toggle_install: Arc::new(|_, _| {}),
                on_uninstall: Arc::new(|_| {}),
                on_open_connector_wizard: Arc::new(|_| {}),
            },
        );
        pane.theme_mode = theme;
        pane.layout_probe = Some(Arc::clone(&mcp_probe));
        let mut refs = BTreeMap::new();
        refs.insert("API_KEY".to_string(), "vault:1".to_string());
        pane.installs = vec![McpMarketplaceInstallView {
            install_id: "inst-1".to_string(),
            catalog_id: "cat-1".to_string(),
            name: "long-mcp-server".to_string(),
            title_ko: "아주 긴 MCP 서버 제목이 테스트·켜기·설정·제거 버튼을 밀어내지 않는지 확인".to_string(),
            publisher: "AgentFlow".to_string(),
            trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::Stdio,
            risk_tier: McpMarketplaceRiskTier::ReadOnly,
            pinned_version: "1.2.3".to_string(),
            enabled: true,
            spec_without_secrets: McpServerSpec::Stdio {
                command: "npx".to_string(),
                args: vec![
                    "-y".to_string(),
                    "@very-long-scope/mcp-server-with-extremely-long-package-name@1.2.3".to_string(),
                ],
                env: None,
                cwd: None,
                enabled: Some(true),
            },
            vault_refs: refs,
            target_providers: vec![],
            target_bot_ids: vec![],
            tool_manifest_sha256: None,
            last_test_ok: Some(true),
            last_test_error: None,
            last_tool_count: Some(5),
            discovered_tools: vec![],
            installed_at: 0,
            updated_at: 0,
        }];
        pane.catalog = Some(McpMarketplaceCatalogResponse {
            entries: vec![McpCatalogEntry {
                id: "cat-1".to_string(),
                name: "long-mcp-server".to_string(),
                title_ko: "아주 긴 카탈로그 MCP 서버".to_string(),
                summary_ko: "설명".to_string(),
                publisher: "LongPublisherNameWithoutOverflow".to_string(),
                trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
                category: McpMarketplaceCategory::DevCode,
                transport: McpMarketplaceTransport::Stdio,
                host_compat: McpMarketplaceHostCompat::Both,
                risk_tier: McpMarketplaceRiskTier::ReadOnly,
                default_action_classes: vec![],
                pinned_package: None,
                command_template: None,
                url_template: None,
                required_secrets: vec![],
                config_fields: vec![],
                expected_tools_preview: vec![],
                tags: vec![],
            }],
            source: "builtin".to_string(),
            current_host_kind: McpMarketplaceHostKind::LocalMac,
            remote_updated_at: None,
        });
        pane
    });
    let mcp_outer = prepaint_entity_in_window(mcp_pane, pane_w, pane_h, window, cx);
    let mmap = mcp_probe.lock().expect("mprobe").clone();
    check_probe_no_vertical_crush(&format!("mcp_marketplace {win_w}x{win_h}"), &mmap, failures);
    let mcp_btns = mmap.get("mcp-inst-btns").copied().unwrap_or_default();
    println!(
        "[mcp_marketplace] w={pane_w:.0} ({theme:?}): outer_r={:.1} inst_btns_r={:.1}",
        right_of(mcp_outer),
        right_of(mcp_btns)
    );
    if right_of(mcp_btns) > right_of(mcp_outer) + EPS {
        failures.push(format!(
            "mcp_marketplace {win_w}x{win_h}: inst btns right {:.1} > outer right {:.1}",
            right_of(mcp_btns),
            right_of(mcp_outer)
        ));
    }
}

fn run_audit(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    if std::env::args().skip(1).any(|arg| arg == "send_recovery") {
        send_recovery_layout::measure(window, cx);
        return failures;
    }
    measure_turn_diff(window, cx, &mut failures);
    if std::env::args().skip(1).any(|arg| arg == "turn_diff") {
        return failures;
    }
    let viewports = [(900.0f32, 640.0f32), (1024.0f32, 700.0f32), (1280.0f32, 800.0f32)];
    let themes = [ThemeMode::Dark, ThemeMode::Light];
    let thread_only = std::env::args().any(|arg| arg == "--thread-continuity");

    for theme in themes {
        for &(win_w, win_h) in &viewports {
            if thread_only {
                measure_thread_pane(window, cx, win_w, win_h, theme, &mut failures);
                continue;
            }
            measure_qa_browser_and_diff(window, cx, win_w, win_h, theme, &mut failures);
            measure_bots_pane(window, cx, win_w, win_h, theme, &mut failures);
            measure_thread_pane(window, cx, win_w, win_h, theme, &mut failures);
            measure_task_pane(window, cx, win_h, theme, &mut failures);
            measure_working_card(
                window,
                cx,
                win_w - SIDEBAR_W - DIFF_W,
                ThemePalette::for_mode(theme),
                &mut failures,
            );
            measure_schedule_pane(window, cx, win_w, win_h, theme, &mut failures);
            measure_inbox_pane(window, cx, win_w, win_h, theme, &mut failures);
            measure_qa_marketplace_media_accounts_banners(
                window,
                cx,
                win_w,
                win_h,
                theme,
                &mut failures,
            );
        }
    }
    failures
}

struct AuditRoot;

impl Render for AuditRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_bounds, window, cx| {
                if std::env::args().any(|arg| arg == "workflow_progress") {
                    if catch_unwind(AssertUnwindSafe(|| workflow_progress_layout::run(window, cx))).is_err() {
                        std::process::exit(1);
                    }
                    return;
                }
                let outcome = catch_unwind(AssertUnwindSafe(|| run_audit(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!("pane_layout_audit: all checks passed");
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for f in &failures {
                            eprintln!("FAIL: {f}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: panic during pane_layout_audit");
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
            |_, cx| cx.new(|_| AuditRoot),
        ) {
            eprintln!("FAIL: failed to open hidden audit window: {err}");
            std::process::exit(1);
        }
    });
}
