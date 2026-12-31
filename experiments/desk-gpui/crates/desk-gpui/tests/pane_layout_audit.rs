use crate::bots_pane;
#[path = "support/moved_chat_layout.rs"]
mod moved_chat_layout;
#[path = "support/send_recovery_layout.rs"]
mod send_recovery_layout;
#[path = "support/workflow_progress_layout.rs"]
mod workflow_progress_layout;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::qa_browser::{
    QaBrowserConsoleEntry, QaBrowserDiagnostics, QaBrowserSessionSummary,
    QaBrowserSessionsResponse, QaMobileDevice, QaMobileDevicesResponse,
};
use desk_protocol::types::{
    SessionFileListResponse, SessionGitStatusFile, SessionGitStatusResponse,
};
use desk_protocol::{
    AbortTarget, AccountAuthState, AccountQuotaSnapshot, ActiveComputerSessionDto,
    ComputerHelperSigning, ComputerStatusDto, DiffChange, DiffFile, DiffResult, DiffScope,
    DiffTurn, HostCompatibility, HostDeploymentKind, McpCatalogEntry,
    McpMarketplaceCatalogResponse, McpMarketplaceCategory, McpMarketplaceHostCompat,
    McpMarketplaceHostKind, McpMarketplaceInstallView, McpMarketplaceRiskTier,
    McpMarketplaceTransport, McpMarketplaceTrustTier, McpServerSpec, PermissionProbeState,
    ProfileIsolation, ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
    ProviderAccountWithStatus, ProviderInfo, QaArtifact, QaAttempt, QaJobState, QaPlatform,
    QaRequest, QaRequestState, RoomDetail, RoomMemberRef, RoomMessage, RoomProgressEvent,
    RoomSummary, ScheduleCalendarResponse, ScheduleOccurrenceItem, ScheduleRoutineItem,
    ScheduleUpcomingItem, SessionWorkItem,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, Entity,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, Styled, Window, WindowBounds,
    WindowOptions, canvas, div, point, px, size,
};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use crate::agent_config_pane::{
    AgentConfigLayoutProbe, AgentConfigPane, AgentConfigProjectRef, AgentConfigSessionRef,
    AgentConfigSnapshotData, AgentConfigTab,
};
use crate::automations_pane::{AutomationsPane, AutomationsPaneCallbacks, AutomationsTab};
use crate::banners::render_abort_request_banner;
use crate::bot_avatars::resolve_bot_avatar;
use crate::bots_pane::{BotListItemView, BotsPane, BotsPaneCallbacks};
use crate::connections_pane::{ConnectionsPane, ConnectionsPaneCallbacks, ConnectionsTab};
use crate::diff_pane::{DiffPane, DiffPaneCallbacks, DiffScopeChoice, InspectorTab};
use crate::factory_incidents_pane::{FactoryIncidentsPane, FactoryIncidentsTab};
use crate::features::qa::browser_backend::BrowserUpdate;
use crate::features::qa::browser_panel::DiagnosticsTab;
use crate::features::qa::pane::{
    QaArtifactPreviewState, QaArtifactTarget, QaPane, QaPaneCallbacks,
};
use crate::health_studio::{HealthStudioCallbacks, HealthStudioPane, HealthStudioTab};
use crate::inbox_pane::{InboxItemView, InboxPane};
use crate::mcp_marketplace_pane::{McpMarketplaceCallbacks, McpMarketplacePane};
use crate::media_preview::{
    ChatImageRef, IMAGE_PREVIEW_PANE_WIDTH_PX, ImagePreviewGallery, ImagePreviewPanelCallbacks,
    render_image_preview_panel_observed,
};
use crate::mobile_pairing_view::{MobilePairingCallbacks, MobilePairingView};
use crate::model_picker::{PickerModelOption, PickerProvider};
use crate::provider_accounts_view::{
    ProviderAccountsViewState, render_provider_accounts_settings_observed,
};
use crate::reports_pane::{
    ReportChartMetric, ReportProjectOption, ReportRangePreset, ReportsRenderSnapshot,
    render_reports_surface,
};
use crate::schedule_pane::{
    CalendarAvailability, SchedulePane, SchedulePaneCallbacks, ScheduleViewMode,
};
use crate::settings_pane::{SettingsLayoutProbe, SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::setup_view::{SetupViewState, render_onboarding};
use crate::studios_think_pane::{StudiosThinkCallbacks, StudiosThinkPane, StudiosThinkTab};
use crate::surface_state::{PinnedAbortEntry, RequestBanner};
use crate::task_pane::{
    BotSidebarItem, ProjectSidebarItem, ProjectTaskSidebarItem, RoomSidebarItem, SidebarCallbacks,
    SidebarSelection, TaskListPane, TaskSessionItem,
};
use crate::theme::{ThemeMode, ThemePalette, sidebar_scroll, space};
use crate::thread_pane::{
    ThreadItemView, ThreadPane, ThreadRoleKind, WORK_ITEMS_LIST_MAX_H_PX,
    thread_list_has_top_overflow,
};
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::{
    ChildLayoutProbe, probe_div_children, render_connections_channel_chips, render_custom_flow_chip,
};
use crate::workbench_git_pane::{WorkbenchGitCallbacks, WorkbenchGitPane, WorkbenchSectionTab};
use crate::working_card::{
    WorkingBotIdentity, WorkingCardData, WorkingDetails, WorkingHeaderKind, WorkingNote,
    WorkingNoteKind, WorkingRoomData, WorkingRoomEntry, WorkingStage, WorkingStep, WorkingStepKind,
    WorkingStepStatus, WorkingVisualState, render_working_room_observed,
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

fn check_no_vertical_crush(label: &str, b: Bounds<Pixels>, failures: &mut Vec<String>) {
    let w = px_f(b.size.width);
    let h = px_f(b.size.height);
    if w < 28.0 && h > 44.0 {
        failures.push(format!(
            "{label}: vertical text crush detected w={w:.1} (<28.0) h={h:.1} (>44.0)"
        ));
    }
}

const CHIP_SINGLE_LINE_MAX_H_PX: f32 = 36.0;
const CTA_SINGLE_LINE_MAX_H_PX: f32 = 36.0;
const UNDERLINE_TAB_SINGLE_LINE_MAX_H_PX: f32 = 42.0;

fn check_single_line_control_not_wrapped(
    label: &str,
    b: Bounds<Pixels>,
    max_h: f32,
    failures: &mut Vec<String>,
) {
    let w = px_f(b.size.width);
    let h = px_f(b.size.height);
    if w <= 0.0 || h <= 0.0 {
        failures.push(format!("{label}: zero-size chip/pill ({w:.1}x{h:.1})"));
        return;
    }
    if h > max_h {
        failures.push(format!(
            "{label}: control wrapped past single line h={h:.1} (>{max_h:.1}) w={w:.1}"
        ));
        return;
    }
    if (w < 48.0 && h > 40.0) || (h > 44.0 && h > w * 1.15) {
        failures.push(format!(
            "{label}: vertical noodle crush detected w={w:.1} h={h:.1}"
        ));
    }
}

fn check_chip_or_pill_not_crushed(label: &str, b: Bounds<Pixels>, failures: &mut Vec<String>) {
    check_single_line_control_not_wrapped(label, b, CHIP_SINGLE_LINE_MAX_H_PX, failures);
}

fn require_probed_tag(
    scope: &str,
    probed: &[(String, Bounds<Pixels>)],
    tag: &str,
    failures: &mut Vec<String>,
) -> Option<Bounds<Pixels>> {
    match probed.iter().find(|(t, _)| t == tag).map(|(_, b)| *b) {
        Some(b) => Some(b),
        None => {
            failures.push(format!(
                "{scope}: missing required layout probe tag '{tag}'"
            ));
            None
        }
    }
}

fn audit_probed_children(
    scope: &str,
    outer: Bounds<Pixels>,
    probed: &[(String, Bounds<Pixels>)],
    required_tags: &[&str],
    chip_prefixes: &[&str],
    chip_exact_tags: &[&str],
    failures: &mut Vec<String>,
) {
    if probed.is_empty() {
        failures.push(format!("{scope}: layout probe recorded zero children"));
        return;
    }
    for req in required_tags {
        let _ = require_probed_tag(scope, probed, req, failures);
    }
    let mut grouped: BTreeMap<String, Vec<(String, Bounds<Pixels>)>> = BTreeMap::new();
    for (tag, b) in probed {
        let w = px_f(b.size.width);
        let h = px_f(b.size.height);
        if w <= 0.0 || h <= 0.0 {
            failures.push(format!("{scope}: zero-size {tag} ({w:.1}x{h:.1})"));
        }
        check_no_vertical_crush(&format!("{scope}:{tag}"), *b, failures);
        let is_chip = chip_prefixes.iter().any(|p| tag.starts_with(p))
            || chip_exact_tags.iter().any(|e| tag == e);
        if is_chip {
            check_chip_or_pill_not_crushed(&format!("{scope}:{tag}"), *b, failures);
        }
        if right_of(*b) > right_of(outer) + EPS || px_f(b.origin.x) < px_f(outer.origin.x) - EPS {
            failures.push(format!(
                "{scope}: {tag} horizontal overflow [{:.1}..{:.1}] outside [{:.1}..{:.1}]",
                px_f(b.origin.x),
                right_of(*b),
                px_f(outer.origin.x),
                right_of(outer)
            ));
        }
        if let Some(prefix) = tag.split('[').next() {
            grouped
                .entry(prefix.to_string())
                .or_default()
                .push((tag.clone(), *b));
        }
    }
    for (group, items) in &grouped {
        check_siblings_no_overlap(&format!("{scope}:{group}"), items, failures);
    }
}

fn check_siblings_no_overlap(
    scope: &str,
    items: &[(String, Bounds<Pixels>)],
    failures: &mut Vec<String>,
) {
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            if rects_overlap(items[i].1, items[j].1) {
                failures.push(format!(
                    "{scope}: overlap between {} ({:.1},{:.1} {:.1}x{:.1}) and {} ({:.1},{:.1} {:.1}x{:.1})",
                    items[i].0,
                    px_f(items[i].1.origin.x),
                    px_f(items[i].1.origin.y),
                    px_f(items[i].1.size.width),
                    px_f(items[i].1.size.height),
                    items[j].0,
                    px_f(items[j].1.origin.x),
                    px_f(items[j].1.origin.y),
                    px_f(items[j].1.size.width),
                    px_f(items[j].1.size.height),
                ));
            }
        }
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

fn prepaint_sized(element: AnyElement, width: f32, height: f32, window: &mut Window, cx: &mut App) {
    let mut root = div()
        .w(px(width))
        .h(px(height))
        .child(element)
        .into_any_element();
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

fn prepaint_entity_with_probe<V: Render + 'static>(
    entity: Entity<V>,
    probe: &ChildLayoutProbe,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> (Bounds<Pixels>, Vec<(String, Bounds<Pixels>)>) {
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    window.resize(size(px(width), px(height)));
    for _ in 0..2 {
        probe.borrow_mut().clear();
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
    (slot.borrow().unwrap_or_default(), probe.borrow().clone())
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
            service_tiers: Vec::new(),
        }],
    }]
}

type DiffReloadLog = Arc<Mutex<Vec<(DiffScopeChoice, Option<String>)>>>;

fn measure_diff_workbench_git_sync_and_turns(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let diff_probe = new_probe();
    let wb_probe: crate::ui_components::ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
    let reloads: DiffReloadLog = Arc::new(Mutex::new(Vec::new()));
    let reloads_cap = Arc::clone(&reloads);
    let diff_pane = cx.new(|cx| {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let mut pane = DiffPane::new(
            cx,
            DiffScopeChoice::Uncommitted,
            rt,
            DiffPaneCallbacks {
                on_reload: Arc::new(move |scope, turn_id| {
                    if let Ok(mut guard) = reloads_cap.lock() {
                        guard.push((scope, turn_id));
                    }
                }),
                on_refresh_all: Arc::new(|_, _| {}),
                on_read_file: Arc::new(|_, _| {}),
                on_browser_request: Arc::new(|_, _| {}),
            },
        );
        pane.theme_mode = ThemeMode::Dark;
        pane.layout_probe = Some(Arc::clone(&diff_probe));
        pane.workbench_git.update(cx, |wb, _| {
            wb.layout_probe = Some(Rc::clone(&wb_probe));
        });
        pane.begin_session_load("sess-g36-g37");
        pane.set_tab(InspectorTab::Workbench, cx);
        pane.set_inspector_context(true, Some("proj-1"), cx);
        pane
    });

    let _ = prepaint_entity_in_window(diff_pane.clone(), DIFF_W, 640.0, window, cx);
    let initial_hdr_h = wb_probe
        .borrow()
        .iter()
        .find(|(tag, _)| tag == "wb-git-hdr[0]")
        .map(|(_, b)| px_f(b.size.height))
        .unwrap_or(0.0);

    wb_probe.borrow_mut().clear();
    diff_pane.update(cx, |pane, cx| {
        pane.apply_git_status(SessionGitStatusResponse {
            branch: Some(
                "agy/very-long-branch-name-to-verify-workbench-git-sync-wraps".to_string(),
            ),
            base_branch: Some("main".to_string()),
            ahead: 3,
            behind: 2,
            files: vec![SessionGitStatusFile {
                path: "src/lib.rs".to_string(),
                status: "M ".to_string(),
                session_path: Some("src/lib.rs".to_string()),
                project_path: Some("src/lib.rs".to_string()),
            }],
        });
        cx.notify();
    });
    let _ = prepaint_entity_in_window(diff_pane.clone(), DIFF_W, 640.0, window, cx);
    let synced_hdr_h = wb_probe
        .borrow()
        .iter()
        .find(|(tag, _)| tag == "wb-git-hdr[0]")
        .map(|(_, b)| px_f(b.size.height))
        .unwrap_or(0.0);
    if synced_hdr_h <= initial_hdr_h + 6.0 {
        failures.push(format!(
            "diff_pane sync_workbench_git did not refresh WorkbenchGitPane header after apply_git_status (initial_h={initial_hdr_h:.1}, synced_h={synced_hdr_h:.1})"
        ));
    }

    diff_pane.update(cx, |pane, cx| {
        pane.set_tab(InspectorTab::Changes, cx);
        let list: SessionFileListResponse = serde_json::from_value(serde_json::json!({
            "root": "/repo",
            "entries": [{"path": "src/lib.rs", "kind": "file", "sizeBytes": 120}]
        }))
        .unwrap();
        pane.apply_file_list(list);
        pane.apply_result(
            "sess-g36-g37".to_string(),
            DiffResult {
                scope: DiffScope::Uncommitted,
                files: vec![DiffFile {
                    path: "src/lib.rs".to_string(),
                    previous_path: None,
                    session_path: Some("src/lib.rs".to_string()),
                    project_path: Some("src/lib.rs".to_string()),
                    change: DiffChange::Modify,
                    additions: 2,
                    deletions: 1,
                    binary: false,
                    patch: "@@ -1,2 +1,3 @@\n fn a() {}\n+fn b() {}\n".to_string(),
                }],
                turns: vec![
                    DiffTurn {
                        id: "turn-1".to_string(),
                        index: 1,
                        label: "1턴".to_string(),
                        at: "2026-12-07T00:00:00Z".to_string(),
                    },
                    DiffTurn {
                        id: "turn-2".to_string(),
                        index: 2,
                        label: "2턴".to_string(),
                        at: "2026-12-07T00:01:00Z".to_string(),
                    },
                ],
                against: None,
            },
        );
        pane.switch_scope(DiffScopeChoice::Turn, Some("turn-2".to_string()), cx);
    });
    let _ = prepaint_entity_in_window(diff_pane.clone(), DIFF_W, 640.0, window, cx);
    let pmap = diff_probe.lock().expect("probe").clone();
    let pill0 = pmap
        .get("diff-turn-bar-pill-0")
        .copied()
        .unwrap_or_default();
    let pill_last = pmap
        .get("diff-turn-bar-pill-last")
        .copied()
        .unwrap_or_default();
    if px_f(pill0.size.width) <= 0.0 || px_f(pill_last.size.width) <= 0.0 {
        failures.push("diff_pane turns selector bar pills were not rendered".to_string());
    }
    if px_f(pill_last.origin.x) <= px_f(pill0.origin.x) {
        failures.push(format!(
            "diff_pane turns selector bar should render 2 distinct turn pills (p0={pill0:?}, plast={pill_last:?})"
        ));
    }
    let recorded_reloads = reloads.lock().expect("reloads").clone();
    if recorded_reloads.last() != Some(&(DiffScopeChoice::Turn, Some("turn-2".to_string()))) {
        failures.push(format!(
            "diff_pane switch_scope did not fire Turn reload: {recorded_reloads:?}"
        ));
    }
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
            touch_blocked_reason: None,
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
        bmap.get("qa-browser-input-row")
            .copied()
            .unwrap_or_default(),
        bmap.get("qa-browser-drawer").copied().unwrap_or_default(),
        bmap.get("qa-device-list-box").copied().unwrap_or_default(),
        bmap.get("qa-device-list-inner")
            .copied()
            .unwrap_or_default(),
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

fn rects_overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let ax0 = px_f(a.origin.x);
    let ay0 = px_f(a.origin.y);
    let ax1 = right_of(a);
    let ay1 = bottom_of(a);
    let bx0 = px_f(b.origin.x);
    let by0 = px_f(b.origin.y);
    let bx1 = right_of(b);
    let by1 = bottom_of(b);
    ax0 < bx1 - EPS && bx0 < ax1 - EPS && ay0 < by1 - EPS && by0 < ay1 - EPS
}

fn measure_qa_mobile_device_rows(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let panel_w = DIFF_W;
    let panel_h = 756.0;
    let keys = [
        "qa-device-row-0",
        "qa-device-row-1",
        "qa-device-row-2",
        "qa-device-row-3",
        "qa-device-row-2-badge",
        "qa-device-row-2-label",
        "qa-device-row-2-boot",
        "qa-device-row-3-badge",
        "qa-device-row-3-label",
        "qa-device-row-3-boot",
    ];
    let mut maps: Vec<(
        ThemeMode,
        std::collections::BTreeMap<&'static str, Bounds<Pixels>>,
    )> = Vec::new();

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let probe = new_probe();
        let req_id: Arc<Mutex<Option<u64>>> = Arc::new(Mutex::new(None));
        let req_capture = Arc::clone(&req_id);
        let panel = cx.new(|cx| {
            let mut p = crate::features::qa::browser_panel::QaBrowserPanel::new(
                Arc::new(move |id, _| {
                    if let Ok(mut guard) = req_capture.lock() {
                        *guard = Some(id);
                    }
                }),
                cx,
            );
            p.set_capabilities(Some(all_available_caps()), cx);
            p.layout_probe = Some(Arc::clone(&probe));
            p.set_context(true, theme, Some("proj-1"), cx);
            p
        });
        let captured_id = req_id.lock().ok().and_then(|g| *g).unwrap_or(1);
        let devices = vec![
            QaMobileDevice {
                platform: QaPlatform::Android,
                device_id: "emulator-5554".to_string(),
                name: "Medium_Phone".to_string(),
                state: "device".to_string(),
                can_touch: true,
                touch_blocked_reason: None,
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "ios-booted-1".to_string(),
                name: "iPhone 18 Pro".to_string(),
                state: "Booted".to_string(),
                can_touch: false,
                touch_blocked_reason: Some(
                    "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
                        .to_string(),
                ),
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "ios-booting-1".to_string(),
                name: "iPhone 17".to_string(),
                state: "Booting".to_string(),
                can_touch: false,
                touch_blocked_reason: Some(
                    "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
                        .to_string(),
                ),
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "ios-shutdown-1".to_string(),
                name: "AF-Chat-QA".to_string(),
                state: "Shutdown".to_string(),
                can_touch: false,
                touch_blocked_reason: Some(
                    "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
                        .to_string(),
                ),
            },
        ];
        panel.update(cx, |p, cx| {
            p.apply_update(
                captured_id,
                Ok(BrowserUpdate::Inventory {
                    browsers: Ok(QaBrowserSessionsResponse {
                        browser_available: true,
                        browser_path: None,
                        sessions: Vec::new(),
                    }),
                    devices: Ok(QaMobileDevicesResponse { devices }),
                }),
                cx,
            );
        });

        let outer = prepaint_entity_in_window(panel, panel_w, panel_h, window, cx);
        let bmap = probe.lock().expect("probe").clone();
        let dev_box = bmap.get("qa-device-list-box").copied().unwrap_or(outer);
        let r0 = bmap.get("qa-device-row-0").copied().unwrap_or_default();
        let r1 = bmap.get("qa-device-row-1").copied().unwrap_or_default();
        let r2 = bmap.get("qa-device-row-2").copied().unwrap_or_default();
        let r3 = bmap.get("qa-device-row-3").copied().unwrap_or_default();
        let r2_badge = bmap
            .get("qa-device-row-2-badge")
            .copied()
            .unwrap_or_default();
        let r2_label = bmap
            .get("qa-device-row-2-label")
            .copied()
            .unwrap_or_default();
        let r2_boot = bmap
            .get("qa-device-row-2-boot")
            .copied()
            .unwrap_or_default();
        let r3_badge = bmap
            .get("qa-device-row-3-badge")
            .copied()
            .unwrap_or_default();
        let r3_label = bmap
            .get("qa-device-row-3-label")
            .copied()
            .unwrap_or_default();
        let r3_boot = bmap
            .get("qa-device-row-3-boot")
            .copied()
            .unwrap_or_default();

        println!(
            "[qa_mobile_devices] ({theme:?}) box=({:.1}x{:.1} r={:.1}) | r0_android=({:.1}x{:.1}) r1_ios=({:.1}x{:.1}) r2_booting=({:.1}x{:.1} boot={:.1}x{:.1}) r3_shutdown=({:.1}x{:.1} boot={:.1}x{:.1})",
            px_f(dev_box.size.width),
            px_f(dev_box.size.height),
            right_of(dev_box),
            px_f(r0.size.width),
            px_f(r0.size.height),
            px_f(r1.size.width),
            px_f(r1.size.height),
            px_f(r2.size.width),
            px_f(r2.size.height),
            px_f(r2_boot.size.width),
            px_f(r2_boot.size.height),
            px_f(r3.size.width),
            px_f(r3.size.height),
            px_f(r3_boot.size.width),
            px_f(r3_boot.size.height),
        );

        for key in keys {
            let b = bmap.get(key).copied().unwrap_or_default();
            let w = px_f(b.size.width);
            let h = px_f(b.size.height);
            if w <= 0.0 || h <= 0.0 {
                failures.push(format!(
                    "qa_mobile_devices ({theme:?}): {key} missing or zero-sized ({w:.1}x{h:.1})"
                ));
            }
            if w < 40.0 && h > 44.0 {
                failures.push(format!(
                    "qa_mobile_devices ({theme:?}): {key} vertically crushed ({w:.1}x{h:.1})"
                ));
            }
            if right_of(b) > right_of(dev_box) + EPS {
                failures.push(format!(
                    "qa_mobile_devices ({theme:?}): {key} right {:.1} clips box right {:.1}",
                    right_of(b),
                    right_of(dev_box)
                ));
            }
        }

        let rows = [r0, r1, r2, r3];
        for i in 0..rows.len() {
            for j in (i + 1)..rows.len() {
                if rects_overlap(rows[i], rows[j]) {
                    failures.push(format!(
                        "qa_mobile_devices ({theme:?}): row {i} overlaps row {j}"
                    ));
                }
            }
        }
        for (name, row, badge, label, boot) in [
            ("row-2-booting", r2, r2_badge, r2_label, r2_boot),
            ("row-3-shutdown", r3, r3_badge, r3_label, r3_boot),
        ] {
            if right_of(badge) > px_f(label.origin.x) + EPS {
                failures.push(format!(
                    "qa_mobile_devices ({theme:?}): {name} badge right {:.1} overlaps label left {:.1}",
                    right_of(badge),
                    px_f(label.origin.x)
                ));
            }
            if right_of(label) > px_f(boot.origin.x) + EPS {
                failures.push(format!(
                    "qa_mobile_devices ({theme:?}): {name} label right {:.1} overlaps boot left {:.1}",
                    right_of(label),
                    px_f(boot.origin.x)
                ));
            }
            if right_of(boot) > right_of(row) + EPS {
                failures.push(format!(
                    "qa_mobile_devices ({theme:?}): {name} boot right {:.1} clips row right {:.1}",
                    right_of(boot),
                    right_of(row)
                ));
            }
        }

        maps.push((theme, bmap));
    }

    if maps.len() == 2 {
        let dark = &maps[0].1;
        let light = &maps[1].1;
        for key in keys {
            if let (Some(d), Some(l)) = (dark.get(key), light.get(key)) {
                let dw = (px_f(d.size.width) - px_f(l.size.width)).abs();
                let dh = (px_f(d.size.height) - px_f(l.size.height)).abs();
                if dw > 1.5 || dh > 1.5 {
                    failures.push(format!(
                        "qa_mobile_devices symmetry: {key} dark=({:.1}x{:.1}) light=({:.1}x{:.1}) exceeds 1.5px",
                        px_f(d.size.width),
                        px_f(d.size.height),
                        px_f(l.size.width),
                        px_f(l.size.height),
                    ));
                }
            }
        }
    }
}

fn measure_qa_ios_touch_blocked_banner(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let panel_w = DIFF_W;
    let panel_h = 756.0;
    let ios_reason = "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다.";
    let mut banner_bounds: Vec<(ThemeMode, Bounds<Pixels>, Bounds<Pixels>)> = Vec::new();

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let probe = new_probe();
        let req_id: Arc<Mutex<Option<u64>>> = Arc::new(Mutex::new(None));
        let req_capture = Arc::clone(&req_id);
        let device_input_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let device_input_capture = Arc::clone(&device_input_count);
        let panel = cx.new(|cx| {
            let mut p = crate::features::qa::browser_panel::QaBrowserPanel::new(
                Arc::new(move |id, cmd| {
                    if let Ok(mut guard) = req_capture.lock() {
                        *guard = Some(id);
                    }
                    if matches!(
                        cmd,
                        crate::features::qa::browser_backend::BrowserCommand::DeviceInput(..)
                    ) {
                        device_input_capture.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                }),
                cx,
            );
            p.set_capabilities(Some(all_available_caps()), cx);
            p.layout_probe = Some(Arc::clone(&probe));
            p.set_context(true, theme, Some("proj-1"), cx);
            p
        });
        let captured_id = req_id.lock().ok().and_then(|g| *g).unwrap_or(1);
        let devices = vec![
            QaMobileDevice {
                platform: QaPlatform::Android,
                device_id: "emulator-5554".to_string(),
                name: "Medium_Phone".to_string(),
                state: "device".to_string(),
                can_touch: true,
                touch_blocked_reason: None,
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "ios-booted-1".to_string(),
                name: "iPhone 18 Pro".to_string(),
                state: "Booted".to_string(),
                can_touch: false,
                touch_blocked_reason: Some(ios_reason.to_string()),
            },
        ];
        panel.update(cx, |p, cx| {
            p.apply_update(
                captured_id,
                Ok(BrowserUpdate::Inventory {
                    browsers: Ok(QaBrowserSessionsResponse {
                        browser_available: true,
                        browser_path: None,
                        sessions: Vec::new(),
                    }),
                    devices: Ok(QaMobileDevicesResponse { devices }),
                }),
                cx,
            );
            p.focus_mobile_device(
                Some("ios".to_string()),
                Some("ios-booted-1".to_string()),
                cx,
            );
            if p.status.is_some() {
                failures.push(format!(
                    "qa_ios_touch_blocked ({theme:?}): expected empty status before input attempt"
                ));
            }
        });

        let outer = prepaint_entity_in_window(panel.clone(), panel_w, panel_h, window, cx);
        let bmap = probe.lock().expect("probe").clone();
        let canvas_b = bmap.get("qa-browser-canvas").copied().unwrap_or_default();
        let banner_b = bmap
            .get("qa-browser-input-row")
            .copied()
            .unwrap_or_default();
        if px_f(banner_b.size.width) <= 100.0 || px_f(banner_b.size.height) < 24.0 {
            failures.push(format!(
                "qa_ios_touch_blocked ({theme:?}): notice banner too small ({:.1}x{:.1})",
                px_f(banner_b.size.width),
                px_f(banner_b.size.height),
            ));
        }
        if right_of(banner_b) > right_of(outer) + EPS
            || bottom_of(banner_b) > bottom_of(outer) + EPS
        {
            failures.push(format!(
                "qa_ios_touch_blocked ({theme:?}): notice banner overflows outer"
            ));
        }
        if rects_overlap(canvas_b, banner_b) {
            failures.push(format!(
                "qa_ios_touch_blocked ({theme:?}): notice banner overlaps canvas"
            ));
        }
        if px_f(canvas_b.size.height) < 60.0 {
            failures.push(format!(
                "qa_ios_touch_blocked ({theme:?}): canvas crushed to {:.1}px",
                px_f(canvas_b.size.height)
            ));
        }

        panel.update(cx, |p, cx| {
            p.submit_text(cx);
            if p.status.as_deref() != Some(ios_reason) {
                failures.push(format!(
                    "qa_ios_touch_blocked ({theme:?}): submit_text did not surface blocked reason: {:?}",
                    p.status
                ));
            }
            p.status = None;
            p.handle_canvas_mouse_down(point(px(12.0), px(12.0)), None, window, cx);
            if p.status.as_deref() != Some(ios_reason) {
                failures.push(format!(
                    "qa_ios_touch_blocked ({theme:?}): canvas click did not surface blocked reason after reset: {:?}",
                    p.status
                ));
            }
        });
        if device_input_count.load(std::sync::atomic::Ordering::SeqCst) != 0 {
            failures.push(format!(
                "qa_ios_touch_blocked ({theme:?}): unexpected DeviceInput command dispatched for iOS"
            ));
        }

        let outer_after = prepaint_entity_in_window(panel.clone(), panel_w, panel_h, window, cx);
        let bmap_after = probe.lock().expect("probe").clone();
        let banner_after = bmap_after
            .get("qa-browser-input-row")
            .copied()
            .unwrap_or_default();
        let canvas_after = bmap_after
            .get("qa-browser-canvas")
            .copied()
            .unwrap_or_default();
        if right_of(banner_after) > right_of(outer_after) + EPS
            || bottom_of(banner_after) > bottom_of(outer_after) + EPS
            || rects_overlap(canvas_after, banner_after)
            || px_f(canvas_after.size.height) < 60.0
        {
            failures.push(format!(
                "qa_ios_touch_blocked ({theme:?}): layout regressed after blocked input status"
            ));
        }
        banner_bounds.push((theme, banner_b, banner_after));

        panel.update(cx, |p, cx| {
            p.focus_mobile_device(
                Some("android".to_string()),
                Some("emulator-5554".to_string()),
                cx,
            );
            if p.status.is_some() {
                failures.push(format!(
                    "qa_ios_touch_blocked ({theme:?}): switching to Android did not clear status"
                ));
            }
        });
    }

    if banner_bounds.len() == 2 {
        let (_, d_before, d_after) = banner_bounds[0];
        let (_, l_before, l_after) = banner_bounds[1];
        for (tag, d, l) in [
            ("initial", d_before, l_before),
            ("after_status", d_after, l_after),
        ] {
            let dw = (px_f(d.size.width) - px_f(l.size.width)).abs();
            let dh = (px_f(d.size.height) - px_f(l.size.height)).abs();
            if dw > 1.5 || dh > 1.5 {
                failures.push(format!(
                    "qa_ios_touch_blocked symmetry ({tag}): dark=({:.1}x{:.1}) light=({:.1}x{:.1}) exceeds 1.5px",
                    px_f(d.size.width),
                    px_f(d.size.height),
                    px_f(l.size.width),
                    px_f(l.size.height),
                ));
            }
        }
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
                on_open_routine_modal: Arc::new(|_, _| {}),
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
                on_update_room: Arc::new(|_, _, _| {}),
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
            conversation_id: Some("conv-bot-deep-drill".to_string()),
            project_id: None,
            avatar_seed: None,
            exec_host_id: None,
            state: "active".to_string(),
            autonomy_level: 2,
            approval_mode: Some("ask_dangerous".to_string()),
            write_mode: None,
            effective_write_scope: None,
            exec_tier: 2,
            policy_epoch: 1,
            soul_sha256: Some("abcdef1234567890".to_string()),
            instructions_md: None,
            is_primary: true,
        };
        let bot2 = BotListItemView {
            bot_id: "bot-qa-auditor".to_string(),
            slug: "qa-auditor".to_string(),
            execution_mode: None,
            name: "모바일 QA 크로스체크 검증 봇".to_string(),
            role: "QA 검증".to_string(),
            origin_template_id: None,
            conversation_id: Some("conv-bot-qa-auditor".to_string()),
            project_id: None,
            avatar_seed: None,
            exec_host_id: None,
            state: "active".to_string(),
            autonomy_level: 1,
            approval_mode: None,
            write_mode: None,
            effective_write_scope: None,
            exec_tier: 1,
            policy_epoch: 1,
            soul_sha256: None,
            instructions_md: None,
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
    let comp_acts = map
        .get("bots-composer-actions")
        .copied()
        .unwrap_or_default();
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
            (
                "tool",
                "mcp_very_long_tool_name_without_spaces_0123456789abcdef",
                None,
            ),
        ],
        ThemePalette::for_mode(theme),
    ) {
        let s_kids: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
        let s_cap = Rc::clone(&s_kids);
        let strip_wrap =
            div()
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

    for (mode_tag, owner, state, app, summary) in [
        (
            "bot",
            "bot",
            "bot_active",
            Some("Safari"),
            Some("검색 결과 페이지에서 주요 표를 확인하고 있습니다."),
        ),
        (
            "user",
            "user",
            "user_takeover",
            Some("Notes"),
            Some("직접 제어 중 · 입력 완료 후 봇에게 돌려줄 수 있습니다."),
        ),
    ] {
        probe.lock().expect("clear").clear();
        bots_pane.update(cx, |pane, cx| {
            pane.set_computer_status(
                &ComputerStatusDto {
                    platform: "macos".to_string(),
                    helper_available: true,
                    helper_path: None,
                    accessibility_granted: true,
                    screen_recording_granted: true,
                    permissions_verified: Some(true),
                    accessibility_state: PermissionProbeState::Granted,
                    screen_recording_state: PermissionProbeState::Granted,
                    session_locked: false,
                    signing: None,
                    active_sessions: vec![ActiveComputerSessionDto {
                        bot_id: "bot-deep-drill".to_string(),
                        takeover_state: state.to_string(),
                        arbiter_owner: owner.to_string(),
                        active_app: app.map(ToOwned::to_owned),
                        last_action_summary: summary.map(ToOwned::to_owned),
                        updated_at: "2026-12-02T12:00:00Z".to_string(),
                    }],
                    estop_active: false,
                },
                cx,
            );
        });
        let _ = prepaint_entity_in_window(bots_pane.clone(), pane_w, pane_h, window, cx);
        let cmap = probe.lock().expect("cprobe").clone();
        check_probe_no_vertical_crush(
            &format!("bots_computer_banner:{mode_tag} {win_w}x{win_h} ({theme:?})"),
            &cmap,
            failures,
        );
        let c_center = cmap.get("bots-body-first").copied().unwrap_or_default();
        let banner = cmap
            .get("bots-computer-banner")
            .copied()
            .unwrap_or_default();
        let info = cmap
            .get("bots-computer-banner-info")
            .copied()
            .unwrap_or_default();
        let actions = cmap
            .get("bots-computer-banner-actions")
            .copied()
            .unwrap_or_default();
        let toggle_btn = cmap
            .get("bots-computer-banner-toggle")
            .copied()
            .unwrap_or_default();
        let stop_btn = cmap
            .get("bots-computer-banner-stop")
            .copied()
            .unwrap_or_default();

        let top_pad = px_f(info.origin.y).min(px_f(actions.origin.y)) - px_f(banner.origin.y);
        let bottom_pad = bottom_of(banner) - bottom_of(info).max(bottom_of(actions));
        println!(
            "[bots_computer_banner:{mode_tag}] {win_w}x{win_h} ({theme:?}): banner={:.1}x{:.1} info={:.1}x{:.1} actions={:.1}x{:.1} toggle={:.1}x{:.1} stop={:.1}x{:.1} pad=({:.1},{:.1})",
            px_f(banner.size.width),
            px_f(banner.size.height),
            px_f(info.size.width),
            px_f(info.size.height),
            px_f(actions.size.width),
            px_f(actions.size.height),
            px_f(toggle_btn.size.width),
            px_f(toggle_btn.size.height),
            px_f(stop_btn.size.width),
            px_f(stop_btn.size.height),
            top_pad,
            bottom_pad,
        );

        for (name, b) in [
            ("banner", banner),
            ("info", info),
            ("actions", actions),
            ("toggle", toggle_btn),
            ("stop", stop_btn),
        ] {
            if px_f(b.size.width) <= 0.0 || px_f(b.size.height) <= 0.0 {
                failures.push(format!(
                    "bots_computer_banner:{mode_tag} {win_w}x{win_h} ({theme:?}): zero-size {name}"
                ));
            }
            if right_of(b) > right_of(banner) + EPS {
                failures.push(format!(
                    "bots_computer_banner:{mode_tag} {win_w}x{win_h} ({theme:?}): {name} right {:.1} > banner right {:.1}",
                    right_of(b),
                    right_of(banner)
                ));
            }
        }
        if right_of(banner) > right_of(c_center) + EPS {
            failures.push(format!(
                "bots_computer_banner:{mode_tag} {win_w}x{win_h} ({theme:?}): banner right {:.1} > center right {:.1}",
                right_of(banner),
                right_of(c_center)
            ));
        }
        if (top_pad - bottom_pad).abs() > EPS {
            failures.push(format!(
                "bots_computer_banner:{mode_tag} {win_w}x{win_h} ({theme:?}): asymmetric vertical padding top={top_pad:.1} bottom={bottom_pad:.1}"
            ));
        }
    }

    bots_pane.update(cx, |pane, cx| {
        pane.inspector_open = false;
        cx.notify();
    });
    let stream_chunks = [
        "버",
        "그 조사 결과입니다. ",
        "**원인 분석**: `bots_pane.rs`의 스트리밍 카드가 첫 토큰부터 글자가 세로로 좌측 한 줄로 쌓이지 않고 카드 내부 전체 너비에 맞춰 자연스럽게 줄바꿈되어야 합니다.\n\n- 항목 1: 한국어 다중 줄바꿈 검증\n- 항목 2: 코드 블록과 인라인 마크다운 검증\n\n```rust\nlet full_width = true;\n```",
    ];
    let mut first_stream_body_w: Option<f32> = None;
    let mut accumulated_stream = String::new();
    for (step_ix, chunk) in stream_chunks.into_iter().enumerate() {
        accumulated_stream.push_str(chunk);
        probe.lock().expect("clear").clear();
        bots_pane.update(cx, |pane, cx| {
            pane.apply_chat_delta(
                "bot-deep-drill",
                Some("conv-bot-deep-drill"),
                "msg-stream-1",
                (step_ix + 1) as u64,
                chunk,
                cx,
            );
        });
        prepaint_sized(
            div()
                .w(px(pane_w))
                .h(px(pane_h))
                .child(bots_pane.clone())
                .into_any_element(),
            pane_w,
            pane_h,
            window,
            cx,
        );
        let smap = probe.lock().expect("sprobe").clone();
        let s_card = smap
            .get("bots-stream-msg-card")
            .copied()
            .unwrap_or_default();
        let s_hdr = smap
            .get("bots-stream-msg-header")
            .copied()
            .unwrap_or_default();
        let s_body = smap
            .get("bots-stream-msg-body")
            .copied()
            .unwrap_or_default();
        let card_w = px_f(s_card.size.width);
        let card_inner_w = (card_w - 34.0).max(1.0);
        let body_w = px_f(s_body.size.width);
        let body_h = px_f(s_body.size.height);
        let hdr_w = px_f(s_hdr.size.width);
        let hdr_h = px_f(s_hdr.size.height);
        if first_stream_body_w.is_none() {
            first_stream_body_w = Some(body_w);
        }
        println!(
            "[bots_stream_msg step={}] {win_w}x{win_h} ({theme:?}): card={:.1}x{:.1} hdr={:.1}x{:.1} body={:.1}x{:.1}",
            step_ix + 1,
            card_w,
            px_f(s_card.size.height),
            hdr_w,
            hdr_h,
            body_w,
            body_h,
        );
        if body_w < card_inner_w * 0.7 {
            failures.push(format!(
                "bots_stream_msg step={} {win_w}x{win_h} ({theme:?}): body_w {body_w:.1} < 70% of card_inner_w {card_inner_w:.1}",
                step_ix + 1,
            ));
        }
        if (body_w < 40.0 && body_h > 44.0) || (hdr_w < 40.0 && hdr_h > 44.0) {
            failures.push(format!(
                "bots_stream_msg step={} {win_w}x{win_h} ({theme:?}): vertical crush body={body_w:.1}x{body_h:.1} hdr={hdr_w:.1}x{hdr_h:.1}",
                step_ix + 1,
            ));
        }
        if right_of(s_body) > right_of(s_card) + EPS {
            failures.push(format!(
                "bots_stream_msg step={} {win_w}x{win_h} ({theme:?}): body right {:.1} > card right {:.1}",
                step_ix + 1,
                right_of(s_body),
                right_of(s_card),
            ));
        }
    }

    probe.lock().expect("clear").clear();
    bots_pane.update(cx, |pane, cx| {
        pane.apply_chat_done(
            "bot-deep-drill",
            Some("conv-bot-deep-drill"),
            "msg-stream-1",
            &accumulated_stream,
            cx,
        );
    });
    prepaint_sized(
        div()
            .w(px(pane_w))
            .h(px(pane_h))
            .child(bots_pane.clone())
            .into_any_element(),
        pane_w,
        pane_h,
        window,
        cx,
    );
    let fmap = probe.lock().expect("fprobe").clone();
    let f_card = fmap
        .get("bots-stream-msg-card")
        .copied()
        .unwrap_or_default();
    let f_body = fmap
        .get("bots-stream-msg-body")
        .copied()
        .unwrap_or_default();
    let final_body_w = px_f(f_body.size.width);
    if let Some(first_w) = first_stream_body_w
        && (first_w - final_body_w).abs() > EPS
    {
        failures.push(format!(
            "bots_stream_msg {win_w}x{win_h} ({theme:?}): first-token body_w {first_w:.1} != finalized body_w {final_body_w:.1} (card={:.1})",
            px_f(f_card.size.width),
        ));
    }

    probe.lock().expect("clear").clear();
    bots_pane.update(cx, |pane, cx| {
        let room = RoomSummary {
            room_id: "room-1".to_string(),
            name: "다중 봇 협업 아키텍처 리뷰 및 UI 실측 점검 룸".to_string(),
            mode: "coordinator".to_string(),
            state: "TURN_ACTIVE".to_string(),
            turn_owner: Some("bot-deep-drill".to_string()),
            turn_seq: 2,
            hop_count: 1,
            max_hops: 6,
            active_chain_tokens_used: Some(14_200),
            active_chain_token_budget: Some(40_000),
            members: vec![
                RoomMemberRef::Id("bot-deep-drill".to_string()),
                RoomMemberRef::Id("bot-qa-auditor".to_string()),
            ],
            ..Default::default()
        };
        let detail = RoomDetail {
            room: room.clone(),
            messages: vec![
                RoomMessage {
                    message_id: "rm-1".to_string(),
                    room_id: "room-1".to_string(),
                    sender_role: "user".to_string(),
                    sender_bot_id: None,
                    content: "@deep-drill 현재 그룹 대화에서 스트리밍 레이아웃 버그를 조사해 주세요.".to_string(),
                    ..Default::default()
                },
                RoomMessage {
                    message_id: "rm-2".to_string(),
                    room_id: "room-1".to_string(),
                    sender_role: "bot".to_string(),
                    sender_bot_id: Some("bot-deep-drill".to_string()),
                    content: "**버그 조사 결과**입니다. `bots_pane.rs` 그룹 대화 카드에서 텍스트가 좌측 한 글자 폭으로 세로로 그려지지 않고 카드 내부 전체 폭을 사용해 정상적으로 여러 줄 렌더링되어야 합니다.\n\n| 항목 | 결과 | 근거 |\n| --- | --- | --- |\n| 레이아웃 | 통과 | [명세](/workspace/spec.md:54) |\n\n- 첫 번째 확인 항목: 한국어 다중 줄바꿈\n- 두 번째 확인 항목: 코드 블록 렌더링\n\n```rust\nlet room_full_width = true;\n```".to_string(),
                    handoff_summary: Some("그룹 대화 카드의 메타 행·요약·본문 폭을 전체 카드 내부 너비로 고정했습니다.".to_string()),
                    hop: Some(1),
                    provider: Some("claude".to_string()),
                    ..Default::default()
                },
            ],
        };
        pane.set_rooms(vec![room], cx);
        pane.set_room_detail(detail, cx);
        pane.select_room(Some("room-1".to_string()), cx);
        pane.apply_room_progress_event(
            RoomProgressEvent {
                room_id: "room-1".to_string(),
                chain_id: None,
                bot_id: "bot-qa-auditor".to_string(),
                display_name: Some("모바일 QA".to_string()),
                provider: Some("claude".to_string()),
                model: None,
                hop: Some(2),
                max_hops: Some(6),
                phase: "writing".to_string(),
                label: "응답 작성 중…".to_string(),
                heartbeat: false,
                has_output: true,
            },
            cx,
        );
    });

    let room_outer = prepaint_entity_in_window(bots_pane.clone(), pane_w, pane_h, window, cx);
    let rmap = probe.lock().expect("probe").clone();
    let r_badges = rmap.get("bots-room-badges").copied().unwrap_or_default();
    let r_ctrls = rmap.get("bots-room-controls").copied().unwrap_or_default();
    let r_hint = rmap.get("bots-room-hint").copied().unwrap_or_default();
    let r_sub = rmap.get("bots-room-submit").copied().unwrap_or_default();
    let r_card = rmap.get("bots-room-msg-card").copied().unwrap_or_default();
    let r_meta = rmap.get("bots-room-msg-meta").copied().unwrap_or_default();
    let r_summary = rmap
        .get("bots-room-msg-summary")
        .copied()
        .unwrap_or_default();
    let r_text = rmap.get("bots-room-msg-text").copied().unwrap_or_default();
    let r_wk_stop = rmap.get("wk-room-stop-all").copied().unwrap_or_default();
    let r_card_w = px_f(r_card.size.width);
    let r_card_inner_w = (r_card_w - 34.0).max(1.0);
    let r_text_w = px_f(r_text.size.width);
    let r_text_h = px_f(r_text.size.height);
    let r_meta_w = px_f(r_meta.size.width);
    let r_meta_h = px_f(r_meta.size.height);
    let r_sum_w = px_f(r_summary.size.width);
    let r_sum_h = px_f(r_summary.size.height);
    println!(
        "[bots_pane room] {win_w}x{win_h} ({theme:?}): pane_r={:.1} badges_r={:.1} ctrls_r={:.1} | hint_r={:.1} submit_l={:.1} submit_r={:.1} | msg_card={:.1}x{:.1} meta={:.1}x{:.1} sum={:.1}x{:.1} text={:.1}x{:.1} wk_stop_r={:.1}",
        right_of(room_outer),
        right_of(r_badges),
        right_of(r_ctrls),
        right_of(r_hint),
        px_f(r_sub.origin.x),
        right_of(r_sub),
        r_card_w,
        px_f(r_card.size.height),
        r_meta_w,
        r_meta_h,
        r_sum_w,
        r_sum_h,
        r_text_w,
        r_text_h,
        right_of(r_wk_stop),
    );
    if right_of(r_wk_stop) > right_of(r_card) - 8.0 + EPS {
        failures.push(format!(
            "bots_pane room {win_w}x{win_h} ({theme:?}): wk_room_stop_all right {:.1} > card right - 8 ({:.1})",
            right_of(r_wk_stop),
            right_of(r_card) - 8.0,
        ));
    }
    if r_text_w < r_card_inner_w * 0.7 {
        failures.push(format!(
            "bots_pane room {win_w}x{win_h} ({theme:?}): msg_text_w {r_text_w:.1} < 70% of card_inner_w {r_card_inner_w:.1}",
        ));
    }
    if (r_text_w < 40.0 && r_text_h > 44.0)
        || (r_meta_w < 40.0 && r_meta_h > 44.0)
        || (r_sum_w < 40.0 && r_sum_h > 44.0)
    {
        failures.push(format!(
            "bots_pane room {win_w}x{win_h} ({theme:?}): vertical crush meta={r_meta_w:.1}x{r_meta_h:.1} sum={r_sum_w:.1}x{r_sum_h:.1} text={r_text_w:.1}x{r_text_h:.1}",
        ));
    }
    if right_of(r_text) > right_of(r_card) + EPS {
        failures.push(format!(
            "bots_pane room {win_w}x{win_h} ({theme:?}): msg_text right {:.1} > card right {:.1}",
            right_of(r_text),
            right_of(r_card),
        ));
    }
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
    if right_of(r_badges) > right_of(room_outer) + EPS {
        failures.push(format!(
            "bots_pane room {win_w}x{win_h}: badges right {:.1} > pane right {:.1}",
            right_of(r_badges),
            right_of(room_outer)
        ));
    }
    for (label, b) in [
        ("bots-room-badges", r_badges),
        ("bots-room-controls", r_ctrls),
        ("bots-room-hint", r_hint),
        ("bots-room-submit", r_sub),
    ] {
        if px_f(b.size.width) < 28.0 && px_f(b.size.height) > 44.0 {
            failures.push(format!(
                "bots_pane room {win_w}x{win_h}: vertical crush on {label} ({:.1}x{:.1})",
                px_f(b.size.width),
                px_f(b.size.height)
            ));
        }
    }

    probe.lock().expect("clear").clear();
    bots_pane.update(cx, |pane, cx| {
        let owner_room = RoomSummary {
            room_id: "room-owner-cards".to_string(),
            name: "의사결정 카드 및 핸드오프 실측 룸".to_string(),
            mode: "coordinator".to_string(),
            state: "AWAITING_OWNER".to_string(),
            turn_owner: Some("bot-deep-drill".to_string()),
            turn_seq: 3,
            hop_count: 2,
            max_hops: 6,
            active_chain_tokens_used: Some(14_200),
            active_chain_token_budget: Some(40_000),
            members: vec![
                RoomMemberRef::Id("bot-deep-drill".to_string()),
                RoomMemberRef::Id("bot-qa-auditor".to_string()),
            ],
            owner_cards: vec![
                desk_protocol::RoomOwnerCard {
                    card_id: "card-ask-layout".to_string(),
                    kind: "ask_owner".to_string(),
                    room_id: "room-owner-cards".to_string(),
                    chain_id: "chain-1".to_string(),
                    reason: "owner_clarification".to_string(),
                    bot_id: Some("bot-deep-drill".to_string()),
                    prompt: Some("대상 플랫폼 우선순위를 알려주세요.".to_string()),
                    status: Some("pending".to_string()),
                    seq_order: 1,
                    ..Default::default()
                },
                desk_protocol::RoomOwnerCard {
                    card_id: "card-prop-layout".to_string(),
                    kind: "action_proposal".to_string(),
                    room_id: "room-owner-cards".to_string(),
                    chain_id: "chain-1".to_string(),
                    reason: "next_step".to_string(),
                    bot_id: Some("bot-qa-auditor".to_string()),
                    prompt: Some("검토가 끝났습니다. 다음 단계를 선택해 주세요.".to_string()),
                    status: Some("pending".to_string()),
                    options_json: Some(serde_json::json!([
                        {
                            "optionId": "opt-1",
                            "actionKind": "save_research_artifact",
                            "label": "시장조사 문서 저장"
                        },
                        {
                            "optionId": "opt-2",
                            "actionKind": "start_coding_new_branch",
                            "label": "기존 프로젝트 새 브랜치로 코딩 시작"
                        }
                    ])),
                    seq_order: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let owner_detail = RoomDetail {
            room: owner_room.clone(),
            messages: vec![RoomMessage {
                message_id: "rm-layout-1".to_string(),
                room_id: "room-owner-cards".to_string(),
                sender_bot_id: Some("bot-deep-drill".to_string()),
                sender_role: "assistant".to_string(),
                content: "## 검토 표\n\n| 항목 | 결과 | 근거 |\n| --- | --- | --- |\n| 레이아웃 | 통과 | [명세](/workspace/spec.md:54) |".to_string(),
                hop: Some(1),
                handoff_to: Some("bot-qa-auditor".to_string()),
                handoff_summary: Some("표와 링크 렌더링 점검 요청".to_string()),
                in_room_handoff: true,
                ..Default::default()
            }],
        };
        pane.set_rooms(vec![owner_room], cx);
        pane.set_room_detail(owner_detail, cx);
        pane.select_room(Some("room-owner-cards".to_string()), cx);
    });
    let owner_outer = prepaint_entity_in_window(bots_pane.clone(), pane_w, pane_h, window, cx);
    let omap = probe.lock().expect("probe").clone();
    let o_badges = omap.get("bots-room-badges").copied().unwrap_or_default();
    let o_ctrls = omap.get("bots-room-controls").copied().unwrap_or_default();
    let o_sub = omap.get("bots-room-submit").copied().unwrap_or_default();
    if right_of(o_sub) > right_of(owner_outer) + EPS
        || right_of(o_ctrls) > right_of(owner_outer) + EPS
        || right_of(o_badges) > right_of(owner_outer) + EPS
    {
        failures.push(format!(
            "bots_pane owner_cards room {win_w}x{win_h}: header/composer overflow badges={:.1} ctrls={:.1} sub={:.1} pane={:.1}",
            right_of(o_badges),
            right_of(o_ctrls),
            right_of(o_sub),
            right_of(owner_outer),
        ));
    }
}

fn measure_thread_top_fade(
    window: &mut Window,
    cx: &mut App,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let center_w = 1280.0 - SIDEBAR_W - DIFF_W;
    let pane_h = 820.0 - CHROME_H;
    let top_pad = crate::theme::nara_layout::CENTER_TOP_FADE_HEIGHT_PX;
    let bottom_pad = crate::theme::spacing::CHAT_TAIL_BREATHING_PX;
    let threshold = crate::theme::nara_layout::OVERFLOW_FADE_THRESHOLD_PX;
    let probe = new_probe();
    let pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        pane.theme_mode = theme;
        pane.show_header = false;
        pane.session_status = "idle".into();
        pane.connected = true;
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.begin_session_load("s1-project-pinned");
        pane.set_items(
            "s1-project-pinned".into(),
            vec![
                ThreadItemView {
                    id: "u1".into(),
                    badge: "나".into(),
                    role_kind: ThreadRoleKind::User,
                    body: "짧은 질문 하나 보내요".into(),
                    meta: None,
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                },
                ThreadItemView {
                    id: "a1".into(),
                    badge: "에이전트".into(),
                    role_kind: ThreadRoleKind::Assistant,
                    body: "확인했어요. 승인해 주시면 진행할게요.".into(),
                    meta: None,
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                },
            ],
        );
        pane.pending_approvals = vec![crate::inbox_pane::InboxItemView {
            id: "appr-1".into(),
            kind: "approval".into(),
            status: "open".into(),
            priority: "normal".into(),
            title: "명령 실행 승인".into(),
            body: "테스트 명령을 실행합니다.".into(),
            project_id: Some("p-1".into()),
            session_id: Some("s1-project-pinned".into()),
            request_id: Some("req-1".into()),
            is_factory_paused: false,
        }];
        pane
    });

    for _ in 0..3 {
        prepaint_entity_in_window(pane.clone(), center_w, pane_h, window, cx);
    }
    let short_list = pane.read(cx).transcript_probe().0.clone();
    let short_vp = short_list.viewport_bounds();
    let short_scroll = short_list.scroll_px_offset_for_scrollbar();
    let short_top = short_list.logical_scroll_top();
    let short_b0 = short_list.bounds_for_item(0);
    let short_overflow = thread_list_has_top_overflow(&short_list, top_pad, bottom_pad);
    let short_has_fade = probe.lock().expect("probe").contains_key("thread-top-fade");
    println!(
        "[thread_top_fade] short ({theme:?}): vp_h={:.1} content_h={:.1} top={:?} b0={:?} overflow={short_overflow} fade={short_has_fade}",
        px_f(short_vp.size.height),
        -px_f(short_scroll.y),
        short_top,
        short_b0,
    );
    if short_overflow || short_has_fade {
        failures.push(format!(
            "thread_top_fade ({theme:?}): unscrolled short project session showed top fade (overflow={short_overflow}, fade={short_has_fade}, vp_h={:.1}, content_h={:.1})",
            px_f(short_vp.size.height),
            -px_f(short_scroll.y),
        ));
    }

    short_list.scroll_to(gpui::ListOffset {
        item_ix: 0,
        offset_in_item: px(0.0),
    });
    short_list.splice(0..1, 1);
    if short_list.bounds_for_item(0).is_some() {
        failures.push(format!(
            "thread_top_fade ({theme:?}): expected unmeasured item 0 to return None bounds"
        ));
    }
    if thread_list_has_top_overflow(&short_list, top_pad, bottom_pad) {
        failures.push(format!(
            "thread_top_fade ({theme:?}): unmeasured item_ix=0 offset=0 reported overflow"
        ));
    }
    short_list.scroll_to(gpui::ListOffset {
        item_ix: 0,
        offset_in_item: px(top_pad),
    });
    if thread_list_has_top_overflow(&short_list, top_pad, bottom_pad) {
        failures.push(format!(
            "thread_top_fade ({theme:?}): unmeasured item_ix=0 offset=top_pad reported overflow"
        ));
    }
    short_list.scroll_to(gpui::ListOffset {
        item_ix: 0,
        offset_in_item: px(top_pad + threshold + 2.0),
    });
    if !thread_list_has_top_overflow(&short_list, top_pad, bottom_pad) {
        failures.push(format!(
            "thread_top_fade ({theme:?}): unmeasured item_ix=0 offset>{:.1} missed overflow",
            top_pad + threshold
        ));
    }
    short_list.scroll_to(gpui::ListOffset {
        item_ix: 1,
        offset_in_item: px(0.0),
    });
    if !thread_list_has_top_overflow(&short_list, top_pad, bottom_pad) {
        failures.push(format!(
            "thread_top_fade ({theme:?}): item_ix=1 missed overflow"
        ));
    }

    pane.update(cx, |pane, cx| {
        pane.pending_approvals.clear();
        pane.set_items("s1-overflow".into(), sample_audit_thread_messages(24));
        cx.notify();
    });
    for _ in 0..3 {
        prepaint_entity_in_window(pane.clone(), center_w, pane_h, window, cx);
    }
    let long_list = pane.read(cx).transcript_probe().0.clone();
    let long_vp = long_list.viewport_bounds();
    let long_scroll = long_list.scroll_px_offset_for_scrollbar();
    let long_overflow = thread_list_has_top_overflow(&long_list, top_pad, bottom_pad);
    let long_has_fade = probe.lock().expect("probe").contains_key("thread-top-fade");
    println!(
        "[thread_top_fade] overflow ({theme:?}): vp_h={:.1} content_h={:.1} overflow={long_overflow} fade={long_has_fade}",
        px_f(long_vp.size.height),
        -px_f(long_scroll.y),
    );
    if !long_overflow || !long_has_fade {
        failures.push(format!(
            "thread_top_fade ({theme:?}): overflowing thread missed top fade (overflow={long_overflow}, fade={long_has_fade}, vp_h={:.1}, content_h={:.1})",
            px_f(long_vp.size.height),
            -px_f(long_scroll.y),
        ));
    }

    long_list.scroll_to(gpui::ListOffset {
        item_ix: 0,
        offset_in_item: px(top_pad + threshold + 10.0),
    });
    for _ in 0..2 {
        prepaint_entity_in_window(pane.clone(), center_w, pane_h, window, cx);
    }
    let scrolled_overflow = thread_list_has_top_overflow(&long_list, top_pad, bottom_pad);
    let scrolled_has_fade = probe.lock().expect("probe").contains_key("thread-top-fade");
    if long_list.bounds_for_item(0).is_none() || !scrolled_overflow || !scrolled_has_fade {
        failures.push(format!(
            "thread_top_fade ({theme:?}): scrolled item 0 missed top fade (b0_some={}, overflow={scrolled_overflow}, fade={scrolled_has_fade})",
            long_list.bounds_for_item(0).is_some(),
        ));
    }

    pane.update(cx, |pane, cx| {
        pane.set_items(
            "s1-recovered".into(),
            vec![
                ThreadItemView {
                    id: "u1".into(),
                    badge: "나".into(),
                    role_kind: ThreadRoleKind::User,
                    body: "짧은 질문 하나 보내요".into(),
                    meta: None,
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                },
                ThreadItemView {
                    id: "a1".into(),
                    badge: "에이전트".into(),
                    role_kind: ThreadRoleKind::Assistant,
                    body: "확인했어요.".into(),
                    meta: None,
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                },
            ],
        );
        cx.notify();
    });
    for _ in 0..3 {
        prepaint_entity_in_window(pane.clone(), center_w, pane_h, window, cx);
    }
    let recovered_overflow = thread_list_has_top_overflow(&long_list, top_pad, bottom_pad);
    let recovered_has_fade = probe.lock().expect("probe").contains_key("thread-top-fade");
    if recovered_overflow || recovered_has_fade {
        failures.push(format!(
            "thread_top_fade ({theme:?}): short session after overflow retained top fade (overflow={recovered_overflow}, fade={recovered_has_fade})"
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
        let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        pane.theme_mode = theme;
        pane.show_header = true;
        pane.session_title =
            "매우 긴 한국어 작업 대화 제목이 상태 배지를 화면 밖으로 밀어내지 않아야 합니다"
                .to_string();
        pane.session_status = "running".to_string();
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.set_model_picker_state(
            Default::default(),
            Some(sample_picker_providers()),
            None,
            false,
            cx,
        );
        pane
    });

    let outer = prepaint_entity_in_window(thread_pane.clone(), center_w, pane_h, window, cx);
    let map = probe.lock().expect("probe").clone();
    check_probe_no_vertical_crush(&format!("thread_pane {win_w}x{win_h}"), &map, failures);
    let hdr_title = map.get("thread-header-title").copied().unwrap_or_default();
    let hdr_badge = map.get("thread-header-badge").copied().unwrap_or_default();
    let comp_hints = map
        .get("thread-composer-hints")
        .copied()
        .unwrap_or_default();
    let comp_acts = map
        .get("thread-composer-actions")
        .copied()
        .unwrap_or_default();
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

    measure_thread_work_items_bar(window, cx, win_w, win_h, theme, failures);
    measure_thread_subtasks_sheet(window, cx, win_w, win_h, theme, failures);
    measure_thread_continuity(window, cx, &thread_pane, center_w, pane_h, &probe);
}

fn measure_thread_subtasks_sheet(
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

    let session: desk_protocol::Session = serde_json::from_value(serde_json::json!({
        "id": "audit-subtasks-parent",
        "projectId": "p-1",
        "provider": "claude",
        "role": "agent",
        "status": "running",
        "title": "부모 대화",
        "autonomy": "supervised"
    }))
    .expect("session");
    let mut threads = vec![desk_protocol::Thread {
        id: "root".into(),
        session_id: "audit-subtasks-parent".into(),
        parent_thread_id: None,
        parent_item_id: None,
        title: Some("메인".into()),
        agent_type: None,
        created_at: "2026-12-27T00:00:00Z".into(),
    }];
    let mut items = Vec::new();
    for i in 0..12 {
        let child_id = format!("audit-subtasks-child-{i}");
        let item_id = format!("sub-item-{i}");
        threads.push(desk_protocol::Thread {
            id: child_id.clone(),
            session_id: session.id.clone(),
            parent_thread_id: Some("root".into()),
            parent_item_id: Some(item_id.clone()),
            title: Some(format!("하위 작업 {i}")),
            agent_type: Some("research".into()),
            created_at: "2026-12-27T00:00:00Z".into(),
        });
        items.push(desk_protocol::ItemRecord {
            session_id: session.id.clone(),
            thread_id: "root".into(),
            turn_id: "turn-1".into(),
            position: i + 1,
            item: serde_json::from_value(serde_json::json!({
                "id": item_id,
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": child_id,
                "description": format!("긴 하위 작업 설명 항목 {i}")
            }))
            .expect("subagent item"),
            created_at: "2026-12-27T00:00:00Z".into(),
            updated_at: "2026-12-27T00:00:00Z".into(),
        });
    }
    let snapshot = desk_protocol::SessionSnapshot {
        seq: 1,
        session,
        project_archived: false,
        threads,
        turns: Vec::new(),
        items,
        work_items: Vec::new(),
        earlier_turns: 0,
        has_more_turns: None,
        focused: None,
    };
    let projection = desk_protocol::SubagentParentProjection::from_snapshot(
        &snapshot,
        desk_protocol::LiveStreamSupport::Supported,
        desk_protocol::SubagentAutonomyLevel::Supervised,
    );

    let thread_pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        pane.theme_mode = theme;
        pane.show_header = true;
        pane.session_id = Some("audit-subtasks-parent".into());
        pane.session_status = "running".into();
        pane.subtasks_sheet_open = true;
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.set_subagents(
            "audit-subtasks-parent",
            projection,
            desk_protocol::LiveStreamSupport::Supported,
        );
        pane
    });

    let outer = prepaint_entity_in_window(thread_pane, center_w, pane_h, window, cx);
    let map = probe.lock().expect("probe").clone();
    let send_btn = map.get("thread-send-btn").copied().unwrap_or_default();
    let pane_bottom = px_f(outer.origin.y + outer.size.height);
    let send_bottom = px_f(send_btn.origin.y + send_btn.size.height);
    println!(
        "[subtasks_sheet] {win_w}x{win_h} ({theme:?}): pane_b={pane_bottom:.1} send_b={send_bottom:.1} send_h={:.1}",
        px_f(send_btn.size.height)
    );
    if px_f(send_btn.size.height) <= 0.0 || send_bottom > pane_bottom + EPS {
        failures.push(format!(
            "subtasks_sheet {win_w}x{win_h}: composer send button clipped/pushed out (send_b={send_bottom:.1} > pane_b={pane_bottom:.1}, send_h={:.1})",
            px_f(send_btn.size.height)
        ));
    }
}

fn sample_audit_work_items() -> Vec<SessionWorkItem> {
    let make =
        |id: &str, seq: i64, status: &str, title: &str, constraint: Option<&str>| SessionWorkItem {
            id: id.to_string(),
            session_id: "audit-work-items-sess".to_string(),
            project_id: Some("p1".to_string()),
            origin_turn_seq: seq,
            title: title.to_string(),
            verbatim_constraint: constraint.map(ToString::to_string),
            status: status.to_string(),
            evidence_ref: (status == "verified_done").then(|| "test:passed".to_string()),
            done_report: (status == "in_progress").then(|| {
                desk_protocol::SessionWorkItemDoneReport {
                    evidence: "체크리스트 레이아웃 검증 통과".to_string(),
                    reported_at: "2026-12-27T04:00:00Z".to_string(),
                }
            }),
            revision: 1,
            created_at: "2026-12-04T00:00:00Z".to_string(),
            updated_at: "2026-12-04T00:00:00Z".to_string(),
        };
    vec![
        make(
            "wi-1",
            1,
            "open",
            "결제 웹훅 서명 검증 및 재시도 상한 적용",
            Some("최대 5회 지수 백오프, 멱등성 키 필수"),
        ),
        make(
            "wi-2",
            2,
            "in_progress",
            "세션 작업 목록 접이식 체크리스트 바 실측 검증",
            Some("5개 해상도 x 다크/라이트 0 겹침 · 칩 높이 <= 32px"),
        ),
        make(
            "wi-3",
            3,
            "blocked",
            "모바일 페어링 QR 재발급 오류 경로 확인",
            Some("만료 토큰 거부 시 재시도 안내 노출"),
        ),
        make(
            "wi-4",
            4,
            "verified_done",
            "SQLite session_work_items 스키마 마이그레이션",
            Some("기존 세션 데이터 무손실"),
        ),
    ]
}

fn sample_bulk_audit_work_items(count: usize) -> Vec<SessionWorkItem> {
    let statuses = [
        "open",
        "in_progress",
        "blocked",
        "verified_done",
        "dropped_by_user",
    ];
    (0..count)
        .map(|ix| {
            let status = statuses[ix % statuses.len()];
            SessionWorkItem {
                id: format!("wi-bulk-{}", ix + 1),
                session_id: "audit-work-items-sess".to_string(),
                project_id: Some("p1".to_string()),
                origin_turn_seq: (ix + 1) as i64,
                title: format!(
                    "대량 작업 항목 #{}: 다중 뷰포트 레이아웃·스크롤 상한 검증",
                    ix + 1
                ),
                verbatim_constraint: Some(format!(
                    "조건 #{}: 오버플로 0건 및 하단 대화·컴포저 가시 높이 유지",
                    ix + 1
                )),
                status: status.to_string(),
                evidence_ref: (status == "verified_done").then(|| "audit:verified".to_string()),
                done_report: None,
                revision: 1,
                created_at: "2026-12-04T00:00:00Z".to_string(),
                updated_at: "2026-12-04T00:00:00Z".to_string(),
            }
        })
        .collect()
}

fn sample_audit_thread_messages(count: usize) -> Vec<ThreadItemView> {
    (0..count)
        .map(|ix| ThreadItemView {
            id: format!("audit-msg-{ix}"),
            badge: if ix % 2 == 0 {
                "사용자".into()
            } else {
                "에이전트".into()
            },
            role_kind: if ix % 2 == 0 {
                ThreadRoleKind::User
            } else {
                ThreadRoleKind::Assistant
            },
            body: format!(
                "작업 목록 바가 펼쳐져도 하단 대화 본문과 컴포저가 가시 영역 안에 유지되는지 실측하는 메시지 {ix}"
            ),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        })
        .collect()
}

fn measure_thread_work_items_bar(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let center_w = win_w - SIDEBAR_W - DIFF_W;
    let pane_h = win_h - CHROME_H;
    let sample_items = sample_audit_work_items();
    let bulk_items = sample_bulk_audit_work_items(15);
    let all_closed_items: Vec<SessionWorkItem> = bulk_items
        .iter()
        .filter(|item| !item.is_open())
        .take(3)
        .cloned()
        .collect();
    let sample_messages = sample_audit_thread_messages(6);

    let pane = cx.new(|cx| {
        let mut p = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        p.theme_mode = theme;
        p.show_header = true;
        p.session_title = "작업 목록 바 레이아웃 실측".to_string();
        p.session_status = "running".to_string();
        p.begin_session_load("audit-work-items-sess");
        p.set_items("audit-work-items-sess".to_string(), sample_messages.clone());
        p.set_work_items("audit-work-items-sess".to_string(), sample_items.clone());
        p
    });

    struct WorkItemsAuditCase<'a> {
        state_label: &'a str,
        expanded: bool,
        show_closed: bool,
        archived: bool,
        add_open: bool,
        history_open: bool,
        show_error: bool,
        items: &'a [SessionWorkItem],
    }

    let cases = [
        WorkItemsAuditCase {
            state_label: "collapsed_open",
            expanded: false,
            show_closed: false,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &sample_items,
        },
        WorkItemsAuditCase {
            state_label: "collapsed_all_done",
            expanded: false,
            show_closed: false,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &all_closed_items,
        },
        WorkItemsAuditCase {
            state_label: "expanded_open_only",
            expanded: true,
            show_closed: false,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &sample_items,
        },
        WorkItemsAuditCase {
            state_label: "expanded_with_completed_toggle",
            expanded: true,
            show_closed: true,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &sample_items,
        },
        WorkItemsAuditCase {
            state_label: "expanded_bulk15",
            expanded: true,
            show_closed: true,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &bulk_items,
        },
        WorkItemsAuditCase {
            state_label: "all_done_expanded_default",
            expanded: true,
            show_closed: false,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &all_closed_items,
        },
        WorkItemsAuditCase {
            state_label: "all_done_expanded_history",
            expanded: true,
            show_closed: true,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &all_closed_items,
        },
        WorkItemsAuditCase {
            state_label: "archived_readonly",
            expanded: true,
            show_closed: false,
            archived: true,
            add_open: false,
            history_open: false,
            show_error: false,
            items: &sample_items,
        },
        WorkItemsAuditCase {
            state_label: "add_open",
            expanded: false,
            show_closed: false,
            archived: false,
            add_open: true,
            history_open: false,
            show_error: false,
            items: &sample_items,
        },
        WorkItemsAuditCase {
            state_label: "history_open",
            expanded: false,
            show_closed: false,
            archived: false,
            add_open: false,
            history_open: true,
            show_error: false,
            items: &sample_items,
        },
        WorkItemsAuditCase {
            state_label: "error_banner",
            expanded: true,
            show_closed: false,
            archived: false,
            add_open: false,
            history_open: false,
            show_error: true,
            items: &sample_items,
        },
    ];

    for WorkItemsAuditCase {
        state_label,
        expanded,
        show_closed,
        archived,
        add_open,
        history_open,
        show_error,
        items,
    } in cases
    {
        let child_probe: ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        let pane_probe = new_probe();
        pane.update(cx, |p, cx| {
            p.set_work_items("audit-work-items-sess".to_string(), items.to_vec());
            p.session_archived = archived;
            p.work_items_expanded = expanded;
            p.work_items_show_closed = show_closed;
            p.work_item_add_open = add_open;
            p.work_items_history_open = history_open;
            p.work_items_history = if history_open {
                vec![desk_protocol::SessionWorkItemHistoryEntry {
                    id: 1,
                    session_id: "audit-work-items-sess".to_string(),
                    work_item_id: "wi-1".to_string(),
                    revision: 2,
                    action: "transitioned".to_string(),
                    actor: "user_host".to_string(),
                    from_status: Some("open".to_string()),
                    to_status: "in_progress".to_string(),
                    title: "결제 웹훅 서명 검증 및 재시도 상한 적용".to_string(),
                    assignee: None,
                    depends_on: Vec::new(),
                    verbatim_constraint: None,
                    evidence_ref: None,
                    idempotency_key: None,
                    created_at: "2026-12-27T04:00:00Z".to_string(),
                }]
            } else {
                Vec::new()
            };
            p.work_items_error = show_error.then(|| {
                "다른 기기나 AI가 먼저 이 할 일을 바꿨어요. 최신 목록을 다시 불러왔으니 확인한 뒤 다시 눌러 주세요."
                    .to_string()
            });
            p.layout_probe = Some(Arc::clone(&pane_probe));
            p.work_items_layout_probe = Some(Rc::clone(&child_probe));
            cx.notify();
        });
        let (outer, probed) =
            prepaint_entity_with_probe(pane.clone(), &child_probe, center_w, pane_h, window, cx);
        let map = pane_probe.lock().expect("pane_probe").clone();
        pane.update(cx, |p, _| {
            p.layout_probe = None;
            p.work_items_layout_probe = None;
        });
        let scope = format!("thread_work_items[{state_label}] {win_w}x{win_h} ({theme:?})");
        if px_f(outer.size.width) < center_w - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "{scope}: {state_label} outer ({:.1}x{:.1}) smaller than expected ({center_w:.1}x{pane_h:.1})",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }

        let composer = [
            "thread-composer-hints",
            "thread-composer-actions",
            "thread-send-btn",
        ];
        let notice = ["thread-archive-notice"];
        let (visible, absent) = if archived {
            (notice.as_slice(), composer.as_slice())
        } else {
            (composer.as_slice(), notice.as_slice())
        };
        for &key in absent {
            if map.contains_key(key) {
                failures.push(format!("{scope}: unexpected pane_probe '{key}'"));
            }
        }
        for key in [
            "work-items-header-left",
            "work-items-header-actions",
            "thread-list",
        ]
        .into_iter()
        .chain(visible.iter().copied())
        {
            match map.get(key).copied() {
                Some(b) => {
                    let w = px_f(b.size.width);
                    let h = px_f(b.size.height);
                    if w <= 0.0 || h <= 0.0 {
                        failures.push(format!(
                            "{scope}: pane_probe '{key}' non-positive size ({w:.1}x{h:.1})"
                        ));
                    }
                    if bottom_of(b) > bottom_of(outer) + EPS {
                        failures.push(format!(
                            "{scope}: pane_probe '{key}' clipped past pane bottom ({:.1} > {:.1})",
                            bottom_of(b),
                            bottom_of(outer)
                        ));
                    }
                    if right_of(b) > right_of(outer) + EPS {
                        failures.push(format!(
                            "{scope}: pane_probe '{key}' clipped past pane right ({:.1} > {:.1})",
                            right_of(b),
                            right_of(outer)
                        ));
                    }
                }
                None => failures.push(format!("{scope}: missing pane_probe '{key}'")),
            }
        }

        let open_count = items.iter().filter(|item| item.is_open()).count();
        let done_count = items
            .iter()
            .filter(|item| item.status == "verified_done")
            .count();
        let dropped_count = items.len().saturating_sub(open_count + done_count);
        let closed_count = items.len().saturating_sub(open_count);
        let displayed: Vec<&SessionWorkItem> = if show_closed {
            items.iter().collect()
        } else {
            items.iter().filter(|item| item.is_open()).collect()
        };

        let mut required_tags: Vec<String> = vec![
            "work-items-bar[0]".to_string(),
            "work-items-card-sections[0]".to_string(),
            "work-items-header[0]".to_string(),
            "work-items-header[1]".to_string(),
            "work-items-header-left[0]".to_string(),
            "work-items-header-left[1]".to_string(),
            "work-items-header-actions[0]".to_string(),
        ];
        let mut header_left_next_idx = 2usize;
        if (open_count > 0 && done_count > 0) || (open_count == 0 && dropped_count > 0) {
            required_tags.push(format!("work-items-header-left[{header_left_next_idx}]"));
            header_left_next_idx += 1;
        }
        if archived {
            required_tags.push(format!("work-items-header-left[{header_left_next_idx}]"));
        }
        if open_count > 0 && !archived {
            for action_idx in 1..=4 {
                required_tags.push(format!("work-items-header-actions[{action_idx}]"));
            }
        } else if !archived {
            for action_idx in 1..=3 {
                required_tags.push(format!("work-items-header-actions[{action_idx}]"));
            }
        } else {
            for action_idx in 1..=2 {
                required_tags.push(format!("work-items-header-actions[{action_idx}]"));
            }
            if probed
                .iter()
                .any(|(t, _)| t == "work-items-header-actions[3]")
            {
                failures.push(format!(
                    "{scope}: archived session rendered mutation CTA in work-items-header-actions[3]"
                ));
            }
        }
        let mut chip_exact: Vec<String> = Vec::new();
        if expanded {
            if closed_count > 0 {
                required_tags.push("work-items-filter-bar[0]".to_string());
            }
            if !displayed.is_empty() {
                required_tags.push("work-items-viewport[0]".to_string());
            }
            for (idx, item) in displayed.iter().enumerate() {
                required_tags.push(format!("work-items-rows[{idx}]"));
                required_tags.push(format!("work-items-row-{idx}[0]"));
                required_tags.push(format!("work-items-row-left-{idx}[0]"));
                required_tags.push(format!("work-items-row-left-{idx}[1]"));
                chip_exact.push(format!("work-items-row-left-{idx}[0]"));
                if !archived {
                    required_tags.push(format!("work-items-row-{idx}[1]"));
                    required_tags.push(format!("work-items-row-actions-{idx}[0]"));
                    if item.is_open() {
                        required_tags.push(format!("work-items-row-actions-{idx}[1]"));
                        required_tags.push(format!("work-items-row-actions-{idx}[2]"));
                    }
                } else if probed
                    .iter()
                    .any(|(t, _)| t == &format!("work-items-row-actions-{idx}[0]"))
                {
                    failures.push(format!(
                        "{scope}: archived session rendered row mutation buttons for row {idx}"
                    ));
                }
            }
            if !show_closed && closed_count > 0 {
                let forbidden_tag = format!("work-items-rows[{}]", displayed.len());
                if probed.iter().any(|(t, _)| t == &forbidden_tag) {
                    failures.push(format!(
                        "{scope}: closed items leaked into default expanded list ({forbidden_tag})"
                    ));
                }
            }
        }
        let required_refs: Vec<&str> = required_tags.iter().map(String::as_str).collect();
        let chip_exact_refs: Vec<&str> = chip_exact.iter().map(String::as_str).collect();
        audit_probed_children(
            &scope,
            outer,
            &probed,
            &required_refs,
            &[
                "work-items-header-left[",
                "work-items-header-actions[",
                "work-items-filter-bar[",
                "work-items-row-actions-",
            ],
            &chip_exact_refs,
            failures,
        );

        let mut measured_vh = 0.0_f32;
        if expanded
            && !displayed.is_empty()
            && let Some(viewport) =
                require_probed_tag(&scope, &probed, "work-items-viewport[0]", failures)
        {
            let vh = px_f(viewport.size.height);
            measured_vh = vh;
            if vh <= 0.0 || vh > WORK_ITEMS_LIST_MAX_H_PX + EPS {
                failures.push(format!(
                    "{scope}: work-items scroll viewport height {vh:.1} outside (0, {:.1}]",
                    WORK_ITEMS_LIST_MAX_H_PX
                ));
            }
        }
        if let Some(bar) = require_probed_tag(&scope, &probed, "work-items-bar[0]", failures) {
            let bh = px_f(bar.size.height);
            let bw = px_f(bar.size.width);
            if expanded {
                let max_bar_h = WORK_ITEMS_LIST_MAX_H_PX + 220.0;
                if bh > max_bar_h + EPS {
                    failures.push(format!(
                        "{scope}: work-items bar height {bh:.1} exceeds cap {max_bar_h:.1}"
                    ));
                }
            }
            if let Some(thread_list) = map.get("thread-list").copied() {
                let list_h = px_f(thread_list.size.height);
                let send_b = map
                    .get("thread-send-btn")
                    .copied()
                    .map(bottom_of)
                    .unwrap_or(0.0);
                println!(
                    "[{scope}] bar={bw:.1}x{bh:.1} viewport_h={measured_vh:.1} thread_list_h={list_h:.1} send_b={send_b:.1}/{:.1}",
                    bottom_of(outer)
                );
                if list_h < 32.0 {
                    failures.push(format!(
                        "{scope}: thread-list height {list_h:.1} crushed below 32.0px"
                    ));
                }
                if px_f(thread_list.origin.y) + EPS < bottom_of(bar) {
                    failures.push(format!(
                        "{scope}: thread-list y {:.1} overlaps work-items-bar bottom {:.1}",
                        px_f(thread_list.origin.y),
                        bottom_of(bar)
                    ));
                }
            }
        }
    }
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
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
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
    list.scroll_to(gpui::ListOffset {
        item_ix: 8,
        offset_in_item: px(11.),
    });
    draw(window, cx);
    let before = list
        .bounds_for_item(8)
        .expect("visible anchor before update");
    rows.splice(0..0, [message(-2), message(-1)]);
    refresh(cx, &rows);
    draw(window, cx);
    assert!(
        pane.read(cx).transcript_probe().1.is_none(),
        "history is not unread"
    );
    rows[2]
        .body
        .push_str("\n\n긴 문단이 추가되어 이전 메시지 높이가 바뀝니다.");
    rows[31].body.push_str(" 이어지는 답변");
    refresh(cx, &rows);
    draw(window, cx);
    assert!(
        pane.read(cx).transcript_probe().1.is_none(),
        "tokens are not messages"
    );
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
    let after = list
        .bounds_for_item(10)
        .expect("same visible anchor after insert");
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
        pane.read(cx).theme_mode,
        px_f(before.top()),
        px_f(after.top()),
        bottom_of(viewport),
        px_f(jump.top()),
    );
    assert!(viewport.size.height > px(0.) && jump.size.height > px(0.));
    assert!(
        bottom_of(viewport) <= px_f(jump.top()) + EPS,
        "jump covers transcript"
    );
    rows.remove(10);
    rows.extend((31..51).map(message));
    refresh(cx, &rows);
    draw(window, cx);
    let top = list.logical_scroll_top();
    assert_eq!(
        rows[top.item_ix].id, "message-9",
        "fold should retain next visible row"
    );
    assert_eq!(top.offset_in_item, px(0.));
    assert_eq!(pane.read(cx).transcript_probe().1, Some("message-30"));
    let unread_ix = rows.iter().position(|row| row.id == "message-30").unwrap();
    let unread_top = gpui::ListOffset {
        item_ix: unread_ix,
        offset_in_item: px(0.),
    };
    list.scroll_to(unread_top);
    draw(window, cx);
    let marked_height = list
        .bounds_for_item(unread_ix)
        .expect("visible unread row")
        .size
        .height;
    list.scroll_to(gpui::ListOffset {
        item_ix: list.item_count(),
        offset_in_item: px(0.),
    });
    draw(window, cx);
    assert!(pane.read(cx).transcript_probe().1.is_none());
    assert!(!probe.lock().unwrap().contains_key("thread-jump"));
    list.scroll_to(unread_top);
    draw(window, cx);
    let read_height = list
        .bounds_for_item(unread_ix)
        .expect("visible read row")
        .size
        .height;
    assert!(
        marked_height > read_height,
        "unread divider must add visible height"
    );
    list.scroll_to(gpui::ListOffset {
        item_ix: list.item_count(),
        offset_in_item: px(0.),
    });
    rows.push(message(51));
    refresh(cx, &rows);
    draw(window, cx);
    assert_eq!(list.logical_scroll_top().item_ix, list.item_count());
    list.scroll_to(gpui::ListOffset {
        item_ix: 4,
        offset_in_item: px(5.),
    });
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
        for (count, evidence) in [
            (0, false),
            (0, true),
            (1, true),
            (6, true),
            (24, true),
            (64, true),
        ] {
            let mut raw = json!({"id":"history","kind":"assistant_message","status":"completed","text":"확인한 파일 기록입니다."});
            if evidence {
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
                let mut pane =
                    ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
                pane.layout_probe = Some(probe.clone());
                pane.session_id = Some("session".into());
                pane.set_items(
                    "session".into(),
                    vec![ThreadItemView {
                        id: message.id,
                        badge: "에이전트".into(),
                        role_kind: ThreadRoleKind::Assistant,
                        body: message.text,
                        meta: None,
                        error_summary: None,
                        file_evidence: message.file_evidence,
                        genui_blocks: None,
                    }],
                );
                pane
            });
            for phase in if !evidence {
                &["absent"][..]
            } else if count == 0 {
                &["missing"][..]
            } else {
                &["compact", "expanded", "collapsed"][..]
            } {
                if *phase == "expanded" || *phase == "collapsed" {
                    pane.update(cx, |p, cx| p.toggle_file_record(0, "history", cx));
                }
                probe.lock().unwrap().clear();
                let outer = prepaint_entity_in_window(pane.clone(), width, 720.0, window, cx);
                let map = probe.lock().unwrap();
                let case = format!("turn_diff/{phase} width={width} records={count}");
                if *phase == "absent" {
                    if map.contains_key("file-summary") || !map.contains_key("thread-list") {
                        failures.push(format!(
                            "{case}: response without file evidence shows a file summary"
                        ));
                    }
                    continue;
                }
                let Some(summary) = map.get("file-summary").copied() else {
                    failures.push(format!("{case}: missing response summary"));
                    continue;
                };
                let details = map.get("file-details").copied();
                println!(
                    "{case} summary={summary:?} details={details:?} title={:?} state={:?} patch={:?}",
                    map.get("file-summary-text"),
                    map.get("file-state-text"),
                    map.get("file-patch-text")
                );
                if right_of(summary) > right_of(outer) + EPS
                    || summary.origin.x < outer.origin.x
                    || px_f(summary.size.width) < 64.0
                    || px_f(summary.size.height) > 40.0
                    || px_f(summary.size.height) < 12.0
                    || details.is_some() != (*phase == "expanded")
                {
                    failures.push(format!(
                        "{case}: unexpected compact size or disclosure state"
                    ));
                }
                check_probe_no_vertical_crush(&case, &map, failures);
                if count == 0 {
                    continue;
                }
                let title = map
                    .get("file-summary-text")
                    .expect("missing disclosure text");
                if px_f(title.size.width) < 64.0
                    || px_f(title.size.height) > 28.0
                    || right_of(*title) > right_of(summary) + EPS
                {
                    failures.push(format!("{case}: clipped disclosure text"));
                }
                if let Some(details) = details {
                    let state = map.get("file-state-text").expect("missing state text");
                    let patch = map.get("file-patch-text").expect("missing patch text");
                    if px_f(details.size.height) < count as f32 * 54.0
                        || px_f(details.origin.y) < bottom_of(summary) - EPS
                        || right_of(details) > right_of(outer) + EPS
                        || px_f(state.size.width) < 64.0
                        || px_f(state.size.height) > 28.0
                        || px_f(patch.size.width) < 100.0
                        || px_f(patch.size.height) > 144.0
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
            title: "아주 긴 작업 제목이 사이드바 상태 배지를 오른쪽 밖으로 밀어내는지 실측"
                .to_string(),
            status: "running".to_string(),
            project_id: Some("p-1".to_string()),
            updated_at: String::new(),
            pinned_at: None,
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

    let sample_bots: Vec<BotSidebarItem> = [
        ("b1", "시장조사 봇", Some("초안까지")),
        ("b2", "레드팀 검증 봇", Some("초안까지")),
        ("b3", "에이전트플로우 개선 설계", Some("물어봄")),
        ("b4", "신기능 리서처", Some("물어봄")),
        ("b5", "경쟁 레포 일일 감시", Some("물어봄")),
        ("b6", "버그 조사", Some("물어봄")),
        ("b7", "UI 디자인", Some("물어봄")),
        ("b8", "딥 드릴", Some("물어봄")),
    ]
    .into_iter()
    .map(|(id, title, perm)| BotSidebarItem {
        bot_id: id.to_string(),
        title: title.to_string(),
        working: false,
        needs_confirm: false,
        paused: false,
        estopped: false,
        is_primary: false,
        permission_hint: perm.map(str::to_string),
        avatar_seed: Some(id.to_string()),
        approval_mode: None,
        autonomy_level: 0,
        archived: false,
    })
    .collect();
    let sample_rooms: Vec<RoomSidebarItem> = vec![
        RoomSidebarItem {
            room_id: "r1".into(),
            name: "에이전트플로우 기능개선 · 신기능 회의실".into(),
            mode: "standup".into(),
            state: "COMPLETED".into(),
            hop_count: 0,
            max_hops: 6,
            member_count: 3,
            standup_next_index: 3,
            member_avatars: vec![
                ("b3".into(), None),
                ("b4".into(), None),
                ("b5".into(), None),
            ],
        },
        RoomSidebarItem {
            room_id: "r2".into(),
            name: "버그 조사 · UI 디자인".into(),
            mode: "standup".into(),
            state: "IDLE".into(),
            hop_count: 0,
            max_hops: 6,
            member_count: 2,
            standup_next_index: 0,
            member_avatars: vec![("b6".into(), None), ("b7".into(), None)],
        },
        RoomSidebarItem {
            room_id: "r3".into(),
            name: "신사업·기능 검증 파이프라인 (딥 드릴)".into(),
            mode: "pipeline".into(),
            state: "COMPLETED".into(),
            hop_count: 2,
            max_hops: 6,
            member_count: 3,
            standup_next_index: 0,
            member_avatars: vec![
                ("b1".into(), None),
                ("b2".into(), None),
                ("b8".into(), None),
            ],
        },
    ];

    for (w, h, collapsed, empty_rooms) in [
        (200.0f32, 560.0f32, false, false),
        (240.0f32, 720.0f32, false, false),
        (260.0f32, 900.0f32, false, false),
        (260.0f32, 720.0f32, true, false),
        (340.0f32, 900.0f32, false, true),
    ] {
        let sep_probe = new_probe();
        task_pane.update(cx, |pane, _| {
            pane.filter_composer.clear();
            pane.sessions.clear();
            pane.layout_probe = Some(Arc::clone(&sep_probe));
            pane.bots = sample_bots.clone();
            pane.rooms = if empty_rooms {
                Vec::new()
            } else {
                sample_rooms.clone()
            };
            pane.bots_section_collapsed = collapsed;
            pane.rooms_section_collapsed = collapsed;
            pane.bots_overflow_expanded = false;
            pane.rooms_overflow_expanded = false;
        });
        let box_outer = prepaint_entity_in_window(task_pane.clone(), w, h, window, cx);
        let smap = sep_probe.lock().expect("sep_probe").clone();
        let bots_hdr = smap.get("sidebar-bots-header").copied().unwrap_or_default();
        let bots_title = smap.get("sidebar-bots-title").copied().unwrap_or_default();
        let add_bot = smap.get("sidebar-add-bot-btn").copied().unwrap_or_default();
        let rooms_hdr = smap
            .get("sidebar-rooms-header")
            .copied()
            .unwrap_or_default();
        let rooms_title = smap.get("sidebar-rooms-title").copied().unwrap_or_default();
        let create_room = smap
            .get("sidebar-create-room-btn")
            .copied()
            .unwrap_or_default();
        let footer = smap.get("sidebar-footer").copied().unwrap_or_default();
        let scroll_vp = smap
            .get("sidebar-scroll-viewport")
            .copied()
            .unwrap_or_default();

        println!(
            "[task_pane_sections] {w:.0}x{h:.0} collapsed={collapsed} empty_rooms={empty_rooms} ({theme:?}): bots_hdr=({:.1}..{:.1}) rooms_hdr=({:.1}..{:.1}) add_bot_r={:.1} create_room_r={:.1} scroll_b={:.1} footer_t={:.1}",
            px_f(bots_hdr.origin.y),
            bottom_of(bots_hdr),
            px_f(rooms_hdr.origin.y),
            bottom_of(rooms_hdr),
            right_of(add_bot),
            right_of(create_room),
            bottom_of(scroll_vp),
            px_f(footer.origin.y),
        );

        if !empty_rooms && px_f(rooms_hdr.origin.y) + EPS < bottom_of(bots_hdr) {
            failures.push(format!(
                "task_pane_sections {w:.0}x{h:.0} ({theme:?}): rooms header top {:.1} < bots header bottom {:.1}",
                px_f(rooms_hdr.origin.y),
                bottom_of(bots_hdr)
            ));
        }
        if right_of(add_bot) > right_of(box_outer) + EPS
            || right_of(create_room) > right_of(box_outer) + EPS
        {
            failures.push(format!(
                "task_pane_sections {w:.0}x{h:.0} ({theme:?}): + button overflows sidebar outer {:.1}",
                right_of(box_outer)
            ));
        }
        for (k, b) in [
            ("sidebar-bots-title", bots_title),
            ("sidebar-rooms-title", rooms_title),
        ] {
            if px_f(b.size.width) < 28.0 && px_f(b.size.height) > 44.0 {
                failures.push(format!(
                    "task_pane_sections {w:.0}x{h:.0} ({theme:?}): vertical crush on {k} ({:.1}x{:.1})",
                    px_f(b.size.width),
                    px_f(b.size.height)
                ));
            }
        }
        if bottom_of(scroll_vp) > px_f(footer.origin.y) + EPS {
            failures.push(format!(
                "task_pane_sections {w:.0}x{h:.0} ({theme:?}): scroll viewport bottom {:.1} > footer top {:.1}",
                bottom_of(scroll_vp),
                px_f(footer.origin.y)
            ));
        }
        if collapsed {
            let rooms_cnt = smap.get("sidebar-rooms-count").copied().unwrap_or_default();
            if px_f(rooms_cnt.size.width) <= 0.0 {
                failures.push(format!(
                    "task_pane_sections {w:.0}x{h:.0} ({theme:?}): collapsed count badge missing"
                ));
            }
        } else {
            let b0 = smap.get("sidebar-bot-0").copied().unwrap_or_default();
            if px_f(b0.size.width) <= 0.0 || px_f(b0.size.height) <= 0.0 {
                failures.push(format!(
                    "task_pane_sections {w:.0}x{h:.0} ({theme:?}): bot-0 cell missing or empty"
                ));
            }
            if !empty_rooms {
                let r0_title = smap
                    .get("sidebar-room-0-title")
                    .copied()
                    .unwrap_or_default();
                let r0_trail = smap
                    .get("sidebar-room-0-trailing")
                    .copied()
                    .unwrap_or_default();
                if right_of(r0_title) > px_f(r0_trail.origin.x) + EPS {
                    failures.push(format!(
                        "task_pane_sections {w:.0}x{h:.0} ({theme:?}): room-0 title {:.1} overlaps trailing {:.1}",
                        right_of(r0_title),
                        px_f(r0_trail.origin.x)
                    ));
                }
            }
        }
    }
}

fn sidebar_scroll_callbacks() -> SidebarCallbacks {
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
    }
}

const SIDEBAR_NAV_KEYS: [&str; 3] = [
    "sidebar-nav-new",
    "sidebar-nav-search",
    "sidebar-nav-confirm",
];

const SIDEBAR_FOOTER_REQUIRED_KEYS: [&str; 2] = ["sidebar-footer-tools", "sidebar-footer-settings"];

const SIDEBAR_FOOTER_OPTIONAL_KEY: &str = "sidebar-footer-usage";

const SIDEBAR_SCROLL_ROOM_COUNT: usize = 14;

fn sidebar_scroll_fixture(pane: &mut TaskListPane) {
    pane.projects = (0..8)
        .map(|p| ProjectSidebarItem {
            id: format!("p{p}"),
            name: format!("프로젝트 {p} · 사이드바 스크롤 실측"),
            branch: None,
            working_count: 0,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            held: false,
            tasks: (0..5)
                .map(|t| ProjectTaskSidebarItem {
                    id: format!("p{p}-t{t}"),
                    project_id: format!("p{p}"),
                    session_id: Some(format!("s-{p}-{t}")),
                    title: format!("대화 {t} — 목록이 늘어날 때 스크롤"),
                    status_key: "idle".to_string(),
                    is_card_state: false,
                    is_draft: false,
                    pinned_at: None,
                })
                .collect(),
        })
        .collect();
    pane.bots = (0..10)
        .map(|b| BotSidebarItem {
            bot_id: format!("b{b}"),
            title: format!("봇 {b}"),
            working: false,
            needs_confirm: false,
            paused: false,
            estopped: false,
            is_primary: false,
            permission_hint: None,
            avatar_seed: Some(format!("b{b}")),
            approval_mode: None,
            autonomy_level: 0,
            archived: false,
        })
        .collect();
    pane.rooms = (0..SIDEBAR_SCROLL_ROOM_COUNT)
        .map(|r| RoomSidebarItem {
            room_id: format!("r{r}"),
            name: format!("그룹 대화 {r}"),
            mode: "standup".into(),
            state: "IDLE".into(),
            hop_count: 0,
            max_hops: 6,
            member_count: 2,
            standup_next_index: 0,
            member_avatars: vec![("b0".into(), None), ("b1".into(), None)],
        })
        .collect();
    pane.bots_overflow_expanded = true;
    pane.rooms_overflow_expanded = true;
    pane.sessions.clear();
    pane.filter_composer.clear();
}

struct SidebarFrame {
    outer: Bounds<Pixels>,
    map: BTreeMap<&'static str, Bounds<Pixels>>,
    max_offset: f32,
    offset_y: f32,
}

impl SidebarFrame {
    fn get(&self, key: &str) -> Bounds<Pixels> {
        self.map.get(key).copied().unwrap_or_default()
    }

    fn is_split(&self) -> bool {
        px_f(self.get("sidebar-scroll-region").origin.y)
            > px_f(self.get("sidebar-scroll-viewport").origin.y) + EPS
    }
}

fn sidebar_draw(
    task_pane: &Entity<TaskListPane>,
    probe: &ProbeMap,
    height: f32,
    draws: usize,
    window: &mut Window,
    cx: &mut App,
) -> SidebarFrame {
    probe.lock().expect("probe").clear();
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    window.resize(size(px(SIDEBAR_W), px(height)));
    for _ in 0..draws {
        let capture = Rc::clone(&slot);
        let wrapper = div()
            .w(px(SIDEBAR_W))
            .h(px(height))
            .on_children_prepainted(move |children, _, _| {
                if let Some(b) = children.first().copied() {
                    *capture.borrow_mut() = Some(b);
                }
            })
            .child(task_pane.clone());
        prepaint_sized(wrapper.into_any_element(), SIDEBAR_W, height, window, cx);
    }
    let map = probe.lock().expect("probe").clone();
    let scroll = task_pane.read(cx).sidebar_scroll.clone();
    SidebarFrame {
        outer: slot.borrow().unwrap_or_default(),
        map,
        max_offset: px_f(scroll.max_offset().height),
        offset_y: px_f(scroll.offset().y),
    }
}

fn within_vertically(item: Bounds<Pixels>, region: Bounds<Pixels>) -> bool {
    px_f(item.origin.y) + EPS >= px_f(region.origin.y) && bottom_of(item) <= bottom_of(region) + EPS
}

fn new_sidebar_scroll_pane(
    cx: &mut App,
    theme: ThemeMode,
    probe: &ProbeMap,
    fixture: fn(&mut TaskListPane),
) -> Entity<TaskListPane> {
    cx.new(|cx| {
        let mut pane = TaskListPane::new(cx, sidebar_scroll_callbacks());
        pane.theme_mode = theme;
        pane.layout_probe = Some(Arc::clone(probe));
        pane.set_on_select_health_studio(Arc::new(|| {}));
        fixture(&mut pane);
        pane
    })
}

fn sidebar_small_fixture(pane: &mut TaskListPane) {
    sidebar_scroll_fixture(pane);
    pane.projects.truncate(1);
    pane.projects[0].tasks.truncate(1);
    pane.bots.truncate(1);
    pane.rooms.truncate(1);
}

fn sidebar_reset(task_pane: &Entity<TaskListPane>, cx: &mut App) {
    task_pane.update(cx, |pane, _| {
        pane.active_selection = SidebarSelection::Home;
        pane.active_session_id = None;
        pane.sidebar_scroll.set_offset(point(px(0.0), px(0.0)));
    });
}

fn sidebar_set_offset(task_pane: &Entity<TaskListPane>, cx: &mut App, offset_y: f32) {
    task_pane.update(cx, |pane, _| {
        pane.sidebar_scroll.set_offset(point(px(0.0), px(offset_y)));
    });
}

fn sidebar_select(task_pane: &Entity<TaskListPane>, cx: &mut App, selection: SidebarSelection) {
    task_pane.update(cx, |pane, _| pane.active_selection = selection);
}

fn sidebar_split_threshold(
    task_pane: &Entity<TaskListPane>,
    probe: &ProbeMap,
    window: &mut Window,
    cx: &mut App,
) -> (f32, f32, f32) {
    sidebar_reset(task_pane, cx);
    let tall = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    let nav = tall.get("sidebar-primary-nav");
    let body_h = px_f(tall.get("sidebar-footer").origin.y) - px_f(nav.origin.y);
    let chrome_h = px_f(tall.outer.size.height) - body_h;
    let nav_h = px_f(nav.size.height);
    let threshold = chrome_h + nav_h + sidebar_scroll::LIST_MIN_HEIGHT_PX;
    (chrome_h, nav_h, threshold)
}

fn check_sidebar_region_matrix(
    task_pane: &Entity<TaskListPane>,
    probe: &ProbeMap,
    short_h: f32,
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    for (height, expect_split) in [
        (900.0f32, true),
        (600.0f32, true),
        (360.0f32, true),
        (short_h, false),
    ] {
        let case = format!("sidebar_scroll {SIDEBAR_W:.0}x{height:.0} ({theme:?})");
        sidebar_reset(task_pane, cx);
        let top = sidebar_draw(task_pane, probe, height, 3, window, cx);
        task_pane.update(cx, |pane, _| pane.sidebar_scroll.scroll_to_bottom());
        let end = sidebar_draw(task_pane, probe, height, 3, window, cx);

        let outer = top.outer;
        let max_offset = top.max_offset;
        let region = top.get("sidebar-scroll-region");
        let region_end = end.get("sidebar-scroll-region");
        let footer = top.get("sidebar-footer");
        let footer_end = end.get("sidebar-footer");
        let nav = top.get("sidebar-primary-nav");
        let last_row_top = top.get("sidebar-list-last");
        let last_row_end = end.get("sidebar-list-last");
        let thumb_top = top.map.get("sidebar-scrollbar-thumb").copied();
        let thumb_end = end.map.get("sidebar-scrollbar-thumb").copied();

        println!(
            "[sidebar_scroll] {case}: nav=({:.1}..{:.1}) region=({:.1}..{:.1} h={:.1}) max_offset={max_offset:.1} footer=({:.1}..{:.1}) outer_b={:.1} last_row top=({:.1}..{:.1}) end=({:.1}..{:.1}) thumb top={:?} end={:?}",
            px_f(nav.origin.y),
            bottom_of(nav),
            px_f(region.origin.y),
            bottom_of(region),
            px_f(region.size.height),
            px_f(footer.origin.y),
            bottom_of(footer),
            bottom_of(outer),
            px_f(last_row_top.origin.y),
            bottom_of(last_row_top),
            px_f(last_row_end.origin.y),
            bottom_of(last_row_end),
            thumb_top.map(|b| (px_f(b.origin.y), bottom_of(b))),
            thumb_end.map(|b| (px_f(b.origin.y), bottom_of(b))),
        );

        if px_f(region.size.height) <= 0.0 || px_f(footer.size.height) <= 0.0 {
            failures.push(format!("{case}: scroll region or footer not measured"));
            continue;
        }
        if top.is_split() != expect_split {
            failures.push(format!(
                "{case}: expected split={expect_split}, got split={}",
                top.is_split()
            ));
        }
        if max_offset <= EPS {
            failures.push(format!(
                "{case}: fixture does not overflow the scroll region (max_offset={max_offset:.1})"
            ));
        }
        if bottom_of(last_row_top) <= bottom_of(region) + EPS {
            failures.push(format!(
                "{case}: last row already visible before scrolling; fixture too small"
            ));
        }
        if bottom_of(last_row_end) <= px_f(region_end.origin.y)
            || bottom_of(last_row_end) > bottom_of(region_end) + EPS
        {
            failures.push(format!(
                "{case}: last row ({:.1}..{:.1}) not inside scroll region ({:.1}..{:.1}) after scrolling to end",
                px_f(last_row_end.origin.y),
                bottom_of(last_row_end),
                px_f(region_end.origin.y),
                bottom_of(region_end)
            ));
        }
        for (label, f, r) in [("top", footer, region), ("end", footer_end, region_end)] {
            if bottom_of(r) > px_f(f.origin.y) + EPS {
                failures.push(format!(
                    "{case}: scroll region bottom {:.1} overlaps footer top {:.1} ({label})",
                    bottom_of(r),
                    px_f(f.origin.y)
                ));
            }
            if (bottom_of(f) - bottom_of(outer)).abs() > EPS {
                failures.push(format!(
                    "{case}: footer bottom {:.1} is not at sidebar bottom {:.1} ({label})",
                    bottom_of(f),
                    bottom_of(outer)
                ));
            }
        }
        if footer != footer_end {
            failures.push(format!(
                "{case}: footer moved while scrolling the list region"
            ));
        }
        match (thumb_top, thumb_end) {
            (Some(t0), Some(t1)) => {
                if !within_vertically(t0, region) || !within_vertically(t1, region_end) {
                    failures.push(format!("{case}: scrollbar thumb outside scroll region"));
                }
                if px_f(t1.origin.y) <= px_f(t0.origin.y) + EPS {
                    failures.push(format!(
                        "{case}: scrollbar thumb did not move with scroll ({:.1} -> {:.1})",
                        px_f(t0.origin.y),
                        px_f(t1.origin.y)
                    ));
                }
            }
            _ => failures.push(format!("{case}: scrollbar thumb missing on overflow")),
        }

        let confirm = top.get("sidebar-nav-confirm");
        let is_split_scroll =
            px_f(confirm.origin.y) + EPS < px_f(region.origin.y) || px_f(region.origin.y) > 60.0;
        if is_split_scroll
            && (px_f(confirm.size.height) <= 0.0
                || bottom_of(confirm) > px_f(region.origin.y) + EPS)
        {
            failures.push(format!(
                "{case}: confirm ({:.1}..{:.1}) is not above the scrolling region (top {:.1})",
                px_f(confirm.origin.y),
                bottom_of(confirm),
                px_f(region.origin.y)
            ));
        }

        let mut cells: Vec<(&str, Bounds<Pixels>)> = SIDEBAR_FOOTER_REQUIRED_KEYS
            .into_iter()
            .map(|key| (key, top.get(key)))
            .collect();
        if let Some(usage) = top.map.get(SIDEBAR_FOOTER_OPTIONAL_KEY).copied() {
            cells.push((SIDEBAR_FOOTER_OPTIONAL_KEY, usage));
        }
        for (ix, (key, cell)) in cells.iter().enumerate() {
            if px_f(cell.size.height) <= 0.0
                || !within_vertically(*cell, footer)
                || right_of(*cell) > right_of(footer) + EPS
                || cells[ix + 1..]
                    .iter()
                    .any(|(_, other)| cell.intersects(other))
            {
                failures.push(format!(
                    "{case}: footer row {key} is clipped or overlaps another row"
                ));
            }
        }

        for key in [
            "sidebar-project-0",
            "sidebar-bots-header",
            "sidebar-bot-0",
            "sidebar-rooms-header",
        ] {
            let item = top.get(key);
            let item_end = end.get(key);
            let inside = px_f(item.size.height) > 0.0
                && px_f(item.origin.y) + EPS >= px_f(region.origin.y)
                && px_f(item.origin.x) + EPS >= px_f(region.origin.x)
                && right_of(item) <= right_of(region) + EPS;
            if !inside || px_f(item_end.origin.y) >= px_f(item.origin.y) - EPS {
                failures.push(format!(
                    "{case}: {key} ({:.1} -> {:.1}) is not a scrolling child of the list region (top {:.1})",
                    px_f(item.origin.y),
                    px_f(item_end.origin.y),
                    px_f(region.origin.y)
                ));
            }
        }

        for key in SIDEBAR_NAV_KEYS {
            let item = top.get(key);
            let item_end = end.get(key);
            if px_f(item.size.height) <= 0.0 {
                failures.push(format!("{case}: nav item {key} not measured"));
                continue;
            }
            if expect_split {
                if item != item_end {
                    failures.push(format!(
                        "{case}: nav item {key} moved while scrolling the list region ({:.1} -> {:.1})",
                        px_f(item.origin.y),
                        px_f(item_end.origin.y)
                    ));
                }
                if bottom_of(item) > px_f(region.origin.y) + EPS {
                    failures.push(format!(
                        "{case}: nav item {key} bottom {:.1} is inside the list scroll region top {:.1}",
                        bottom_of(item),
                        px_f(region.origin.y)
                    ));
                }
            } else {
                let reachable = px_f(item.size.height) <= px_f(region.size.height) + EPS
                    && px_f(item.origin.y) + EPS >= px_f(region.origin.y)
                    && bottom_of(item) <= bottom_of(region) + max_offset + EPS;
                if !reachable {
                    failures.push(format!(
                        "{case}: nav item {key} ({:.1}..{:.1}) unreachable in scroll region ({:.1}..{:.1}, max_offset={max_offset:.1})",
                        px_f(item.origin.y),
                        bottom_of(item),
                        px_f(region.origin.y),
                        bottom_of(region)
                    ));
                }
                if px_f(item_end.origin.y) >= px_f(item.origin.y) - EPS {
                    failures.push(format!(
                        "{case}: nav item {key} did not move when the single scroll region scrolled ({:.1} -> {:.1})",
                        px_f(item.origin.y),
                        px_f(item_end.origin.y)
                    ));
                }
            }
        }
        if expect_split && px_f(region.size.height) + EPS < sidebar_scroll::LIST_MIN_HEIGHT_PX {
            failures.push(format!(
                "{case}: list scroll region height {:.1} below minimum {:.1}",
                px_f(region.size.height),
                sidebar_scroll::LIST_MIN_HEIGHT_PX
            ));
        }
    }
}

fn check_sidebar_threshold(
    task_pane: &Entity<TaskListPane>,
    probe: &ProbeMap,
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let (chrome_h, nav_h, threshold) = sidebar_split_threshold(task_pane, probe, window, cx);
    for (height, expect_split) in [(threshold + 2.0, true), (threshold - 2.0, false)] {
        sidebar_reset(task_pane, cx);
        let frame = sidebar_draw(task_pane, probe, height, 3, window, cx);
        println!(
            "[sidebar_scroll] threshold {height:.1} ({theme:?}): nav_h={nav_h:.1} chrome_h={chrome_h:.1} split={}",
            frame.is_split()
        );
        if frame.is_split() != expect_split {
            failures.push(format!(
                "sidebar_scroll threshold {height:.1} ({theme:?}): expected split={expect_split} around nav_h + LIST_MIN = {threshold:.1}"
            ));
        }
    }
}

fn check_sidebar_no_overflow(
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let task_pane = new_sidebar_scroll_pane(cx, theme, &probe, sidebar_small_fixture);
    let frame = sidebar_draw(&task_pane, &probe, 900.0, 3, window, cx);
    println!(
        "[sidebar_scroll] no-overflow 900 ({theme:?}): max_offset={:.1} thumb={:?}",
        frame.max_offset,
        frame.map.get("sidebar-scrollbar-thumb")
    );
    if frame.max_offset > EPS || frame.map.contains_key("sidebar-scrollbar-thumb") {
        failures.push(format!(
            "sidebar_scroll no-overflow ({theme:?}): scrollbar thumb shown without overflow (max_offset={:.1})",
            frame.max_offset
        ));
    }
}

fn check_sidebar_stale_frame_clip(
    short_h: f32,
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let visible_bottom = |frame: &SidebarFrame| {
        bottom_of(frame.get("sidebar-scroll-region"))
            .min(bottom_of(frame.get("sidebar-scroll-region-clip")))
    };
    let probe = new_probe();
    let task_pane = new_sidebar_scroll_pane(cx, theme, &probe, sidebar_scroll_fixture);
    let cold = sidebar_draw(&task_pane, &probe, short_h, 1, window, cx);
    sidebar_draw(&task_pane, &probe, 900.0, 3, window, cx);
    task_pane.update(cx, |pane, _| {
        pane.filter_composer.replace_text_in_range(None, "대화");
    });
    sidebar_draw(&task_pane, &probe, short_h, 3, window, cx);
    task_pane.update(cx, |pane, _| pane.filter_composer.clear());
    let after_search = sidebar_draw(&task_pane, &probe, short_h, 1, window, cx);
    let settled = sidebar_draw(&task_pane, &probe, short_h, 3, window, cx);
    for (label, frame) in [("cold start", &cold), ("after search", &after_search)] {
        let footer_top = px_f(frame.get("sidebar-footer").origin.y);
        if px_f(frame.get("sidebar-scroll-region-clip").size.height) <= 0.0 {
            failures.push(format!(
                "sidebar_scroll stale frame {label} ({theme:?}): scroll region clip was not recorded"
            ));
            continue;
        }
        println!(
            "[sidebar_scroll] stale frame {label} {short_h:.1} ({theme:?}): split={} region_b={:.1} visible_b={:.1} footer_t={footer_top:.1}",
            frame.is_split(),
            bottom_of(frame.get("sidebar-scroll-region")),
            visible_bottom(frame)
        );
        if bottom_of(frame.get("sidebar-scroll-region")) <= footer_top + EPS {
            failures.push(format!(
                "sidebar_scroll stale frame {label} ({theme:?}): fixture does not exercise footer clipping"
            ));
        }
        if visible_bottom(frame) > footer_top + EPS {
            failures.push(format!(
                "sidebar_scroll stale frame {label} ({theme:?}): list paints to {:.1}, below footer top {footer_top:.1}",
                visible_bottom(frame)
            ));
        }
    }
    if settled.is_split() {
        failures.push(format!(
            "sidebar_scroll after search ({theme:?}): short window did not switch to a single scroll region"
        ));
    }
}

fn check_sidebar_mode_switch(
    task_pane: &Entity<TaskListPane>,
    probe: &ProbeMap,
    short_h: f32,
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    sidebar_reset(task_pane, cx);
    sidebar_draw(task_pane, probe, short_h, 3, window, cx);
    task_pane.update(cx, |pane, _| pane.sidebar_scroll.scroll_to_bottom());
    let short_end = sidebar_draw(task_pane, probe, short_h, 3, window, cx);
    let grown = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    println!(
        "[sidebar_scroll] mode switch {short_h:.1}->900 ({theme:?}): offset {:.1} -> {:.1}",
        short_end.offset_y, grown.offset_y
    );
    if short_end.offset_y > -EPS || grown.offset_y.abs() > EPS || !grown.is_split() {
        failures.push(format!(
            "sidebar_scroll mode switch ({theme:?}): offset {:.1} carried into the split layout (expected reset to 0)",
            grown.offset_y
        ));
    }

    sidebar_reset(task_pane, cx);
    sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    sidebar_select(
        task_pane,
        cx,
        SidebarSelection::Room(format!("r{}", SIDEBAR_SCROLL_ROOM_COUNT - 1)),
    );
    sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    let shrunk = sidebar_draw(task_pane, probe, short_h, 4, window, cx);
    let room = shrunk.get("sidebar-room-last");
    let region = shrunk.get("sidebar-scroll-region");
    println!(
        "[sidebar_scroll] mode switch reveal 900->{short_h:.1} ({theme:?}): split={} last_room=({:.1}..{:.1}) region=({:.1}..{:.1})",
        shrunk.is_split(),
        px_f(room.origin.y),
        bottom_of(room),
        px_f(region.origin.y),
        bottom_of(region)
    );
    if shrunk.is_split() || !within_vertically(room, region) {
        failures.push(format!(
            "sidebar_scroll mode switch reveal ({theme:?}): selected room not revealed again after switching to a single scroll region"
        ));
    }

    sidebar_reset(task_pane, cx);
    sidebar_draw(task_pane, probe, 600.0, 3, window, cx);
    task_pane.update(cx, |pane, _| pane.sidebar_scroll.scroll_to_bottom());
    let mid_end = sidebar_draw(task_pane, probe, 600.0, 3, window, cx);
    let tall = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    println!(
        "[sidebar_scroll] grow 600->900 ({theme:?}): offset {:.1} -> {:.1}, max_offset {:.1} -> {:.1}",
        mid_end.offset_y, tall.offset_y, mid_end.max_offset, tall.max_offset
    );
    if (tall.offset_y + tall.max_offset).abs() > EPS {
        failures.push(format!(
            "sidebar_scroll grow ({theme:?}): offset {:.1} not clamped to new max {:.1}",
            tall.offset_y, tall.max_offset
        ));
    }
}

fn check_sidebar_shows_a_restored_session(
    probe: &ProbeMap,
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let case = format!("sidebar_scroll restored {SIDEBAR_W:.0}x900 ({theme:?})");
    let task_pane = new_sidebar_scroll_pane(cx, theme, probe, sidebar_scroll_fixture);
    task_pane.update(cx, |pane, _| {
        let project = &mut pane.projects[7];
        for t in 5..8 {
            let mut task = project.tasks[0].clone();
            task.id = format!("p7-t{t}");
            task.session_id = Some(format!("s-7-{t}"));
            project.tasks.push(task);
        }
        pane.collapsed_projects.insert("p7".to_string());
        pane.active_selection = SidebarSelection::Project("p0".to_string());
        pane.active_session_id = Some("s-0-0".to_string());
    });
    let before = sidebar_draw(&task_pane, probe, 900.0, 3, window, cx);
    let missing = task_pane.update(cx, |pane, cx| pane.show_session("s-none", cx));
    let listed = task_pane.update(cx, |pane, cx| pane.show_session("s-7-7", cx));
    let after = sidebar_draw(&task_pane, probe, 900.0, 3, window, cx);
    let (row, region) = (
        after.get("sidebar-shown-task"),
        after.get("sidebar-scroll-region"),
    );
    println!(
        "[sidebar_scroll] {case}: offset {:.1} -> {:.1}, row=({:.1}..{:.1}) region=({:.1}..{:.1})",
        before.offset_y,
        after.offset_y,
        px_f(row.origin.y),
        bottom_of(row),
        px_f(region.origin.y),
        bottom_of(region)
    );
    if missing || !listed {
        failures.push(format!("{case}: listed={listed}, unknown listed={missing}"));
    }
    if row.size.height == Pixels::ZERO || !within_vertically(row, region) {
        failures.push(format!("{case}: the restored row is not on screen"));
    }
    let pane = task_pane.read(cx);
    if pane.active_session_id.as_deref() != Some("s-0-0")
        || pane.active_selection != SidebarSelection::Project("p0".to_string())
    {
        failures.push(format!("{case}: the open conversation changed"));
    }
    sidebar_set_offset(&task_pane, cx, 0.0);
    let manual = sidebar_draw(&task_pane, probe, 900.0, 3, window, cx);
    if manual.offset_y.abs() > EPS {
        failures.push(format!(
            "{case}: scrolled again after a manual scroll (offset {:.1})",
            manual.offset_y
        ));
    }
}

fn check_sidebar_reveal(
    task_pane: &Entity<TaskListPane>,
    probe: &ProbeMap,
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let case = format!("sidebar_scroll reveal {SIDEBAR_W:.0}x900 ({theme:?})");
    sidebar_reset(task_pane, cx);
    let before = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    sidebar_select(
        task_pane,
        cx,
        SidebarSelection::Room(format!("r{}", SIDEBAR_SCROLL_ROOM_COUNT - 1)),
    );
    let reveal_frame = sidebar_draw(task_pane, probe, 900.0, 1, window, cx);
    let after = sidebar_draw(task_pane, probe, 900.0, 2, window, cx);
    let room_before = before.get("sidebar-room-last");
    let room_after = after.get("sidebar-room-last");
    let region_after = after.get("sidebar-scroll-region");
    let thumb_before = before.get("sidebar-scrollbar-thumb");
    let thumb_reveal = reveal_frame.get("sidebar-scrollbar-thumb");
    let room_reveal = reveal_frame.get("sidebar-room-last");
    println!(
        "[sidebar_scroll] {case}: last_room before=({:.1}..{:.1}) after=({:.1}..{:.1}) region=({:.1}..{:.1}) thumb before={:.1} reveal_frame={:.1} after={:.1}",
        px_f(room_before.origin.y),
        bottom_of(room_before),
        px_f(room_after.origin.y),
        bottom_of(room_after),
        px_f(region_after.origin.y),
        bottom_of(region_after),
        px_f(thumb_before.origin.y),
        px_f(thumb_reveal.origin.y),
        px_f(after.get("sidebar-scrollbar-thumb").origin.y)
    );
    if within_vertically(room_before, before.get("sidebar-scroll-region")) {
        failures.push(format!(
            "{case}: last room visible before selection; fixture too small"
        ));
    }
    if !within_vertically(room_after, region_after) {
        failures.push(format!(
            "{case}: selected last room ({:.1}..{:.1}) not scrolled into region ({:.1}..{:.1})",
            px_f(room_after.origin.y),
            bottom_of(room_after),
            px_f(region_after.origin.y),
            bottom_of(region_after)
        ));
    }
    if room_reveal.origin.y != room_before.origin.y
        || (px_f(thumb_reveal.origin.y) - px_f(thumb_before.origin.y)).abs() > EPS
    {
        failures.push(format!(
            "{case}: thumb {:.1} ran ahead of content (painted at {:.1}, thumb before {:.1}) in the reveal frame",
            px_f(thumb_reveal.origin.y),
            px_f(room_reveal.origin.y),
            px_f(thumb_before.origin.y)
        ));
    }

    sidebar_set_offset(task_pane, cx, 0.0);
    let manual = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    task_pane.update(cx, |pane, _| {
        pane.active_session_id = Some("s-other".to_string())
    });
    let session_change = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    println!(
        "[sidebar_scroll] {case}: manual scroll offset={:.1}, after room session change offset={:.1}",
        manual.offset_y, session_change.offset_y
    );
    if manual.offset_y.abs() > EPS {
        failures.push(format!(
            "{case}: reveal fired again after a manual scroll (offset {:.1})",
            manual.offset_y
        ));
    }
    if session_change.offset_y.abs() > EPS {
        failures.push(format!(
            "{case}: session id change re-revealed the selected room (offset {:.1})",
            session_change.offset_y
        ));
    }

    sidebar_reset(task_pane, cx);
    sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    task_pane.update(cx, |pane, _| pane.sidebar_scroll.scroll_to_bottom());
    let bottom = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    sidebar_select(task_pane, cx, SidebarSelection::Bot("b0".to_string()));
    let above = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    let bot_before = bottom.get("sidebar-bot-0");
    let bot_after = above.get("sidebar-bot-0");
    let region = above.get("sidebar-scroll-region");
    println!(
        "[sidebar_scroll] {case}: bot-0 above viewport before=({:.1}..{:.1}) after=({:.1}..{:.1}) region=({:.1}..{:.1})",
        px_f(bot_before.origin.y),
        bottom_of(bot_before),
        px_f(bot_after.origin.y),
        bottom_of(bot_after),
        px_f(region.origin.y),
        bottom_of(region)
    );
    if px_f(bot_before.origin.y) >= px_f(region.origin.y) {
        failures.push(format!(
            "{case}: bot-0 not above the viewport before selection"
        ));
    }
    if !within_vertically(bot_after, region) {
        failures.push(format!(
            "{case}: selected bot above the viewport ({:.1}..{:.1}) not revealed into region ({:.1}..{:.1})",
            px_f(bot_after.origin.y),
            bottom_of(bot_after),
            px_f(region.origin.y),
            bottom_of(region)
        ));
    }

    sidebar_reset(task_pane, cx);
    sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    let late_room_id = format!("r{SIDEBAR_SCROLL_ROOM_COUNT}");
    sidebar_select(task_pane, cx, SidebarSelection::Room(late_room_id.clone()));
    sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    task_pane.update(cx, |pane, _| {
        let mut room = pane.rooms[0].clone();
        room.room_id = late_room_id.clone();
        room.name = "새 그룹 대화".to_string();
        pane.rooms.push(room);
    });
    let late = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    let late_room = late.get("sidebar-room-last");
    let late_region = late.get("sidebar-scroll-region");
    println!(
        "[sidebar_scroll] {case}: row added after selection last_room=({:.1}..{:.1}) region=({:.1}..{:.1})",
        px_f(late_room.origin.y),
        bottom_of(late_room),
        px_f(late_region.origin.y),
        bottom_of(late_region)
    );
    if !within_vertically(late_room, late_region) {
        failures.push(format!(
            "{case}: room added after it was selected was not revealed ({:.1}..{:.1})",
            px_f(late_room.origin.y),
            bottom_of(late_room)
        ));
    }
    task_pane.update(cx, |pane, _| {
        pane.rooms.retain(|room| room.room_id != late_room_id);
    });

    sidebar_reset(task_pane, cx);
    sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    task_pane.update(cx, |pane, _| {
        pane.active_selection = SidebarSelection::Project("p7".to_string());
        pane.active_session_id = Some("s-7-new".to_string());
    });
    let fallback = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    task_pane.update(cx, |pane, _| {
        let mut task = pane.projects[7].tasks[0].clone();
        task.id = "p7-new".to_string();
        task.session_id = Some("s-7-new".to_string());
        task.title = "새 대화".to_string();
        pane.projects[7].tasks.insert(0, task);
    });
    let session_row = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    sidebar_set_offset(task_pane, cx, 0.0);
    sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    task_pane.update(cx, |pane, _| {
        pane.active_session_id = Some("s-7-0".to_string())
    });
    let session_change = sidebar_draw(task_pane, probe, 900.0, 3, window, cx);
    println!(
        "[sidebar_scroll] {case}: project fallback offset={:.1}, after session row loads offset={:.1}, after session change offset={:.1}",
        fallback.offset_y, session_row.offset_y, session_change.offset_y
    );
    if fallback.offset_y > -EPS {
        failures.push(format!(
            "{case}: selected project row was not revealed while its session row was loading"
        ));
    }
    if session_row.offset_y > fallback.offset_y - EPS {
        failures.push(format!(
            "{case}: session row loaded after selection was not revealed (offset {:.1} -> {:.1})",
            fallback.offset_y, session_row.offset_y
        ));
    }
    if session_change.offset_y > -EPS {
        failures.push(format!(
            "{case}: changing the project session did not reveal the new session row (offset {:.1})",
            session_change.offset_y
        ));
    }
    task_pane.update(cx, |pane, _| {
        pane.projects[7].tasks.retain(|task| task.id != "p7-new");
    });
    sidebar_reset(task_pane, cx);
}

fn sidebar_pinned_and_bot_fixture(pane: &mut TaskListPane) {
    pane.projects = vec![ProjectSidebarItem {
        id: "p-workout".to_string(),
        name: "운동 기록 앱".to_string(),
        branch: None,
        working_count: 0,
        merge_ready_count: 0,
        pending_confirm_count: 0,
        held: false,
        tasks: Vec::new(),
    }];
    pane.sessions = vec![
        TaskSessionItem {
            id: "s-pin-proj".to_string(),
            title: "운동 저장할 때 앱이 죽음".to_string(),
            status: "idle".to_string(),
            project_id: Some("p-workout".to_string()),
            updated_at: "2026-12-28T12:00:00Z".to_string(),
            pinned_at: Some("2026-12-28T12:00:00Z".to_string()),
        },
        TaskSessionItem {
            id: "s-pin-gen".to_string(),
            title: "주말 산책\n코스 추천\r\n요약".to_string(),
            status: "idle".to_string(),
            project_id: None,
            updated_at: "2026-12-28T11:00:00Z".to_string(),
            pinned_at: Some("2026-12-28T11:00:00Z".to_string()),
        },
    ];
    pane.bots = vec![
        BotSidebarItem {
            bot_id: "b-consent".to_string(),
            title: "동의 확인 봇".to_string(),
            working: false,
            needs_confirm: false,
            paused: false,
            estopped: false,
            is_primary: false,
            permission_hint: None,
            avatar_seed: Some("b-consent".to_string()),
            approval_mode: None,
            autonomy_level: 0,
            archived: false,
        },
        BotSidebarItem {
            bot_id: "b-deposit".to_string(),
            title: "입금 봇".to_string(),
            working: false,
            needs_confirm: false,
            paused: false,
            estopped: false,
            is_primary: false,
            permission_hint: None,
            avatar_seed: Some("b-deposit".to_string()),
            approval_mode: None,
            autonomy_level: 0,
            archived: false,
        },
    ];
}

fn check_sidebar_pinned_and_bot_label_widths(
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let task_pane = new_sidebar_scroll_pane(cx, theme, &probe, sidebar_pinned_and_bot_fixture);
    let frame = sidebar_draw(&task_pane, &probe, 800.0, 3, window, cx);
    for (key, min_w) in [
        ("sidebar-pinned-0-title", 40.0),
        ("sidebar-pinned-0-subtitle", 40.0),
        ("sidebar-bot-0-label", 40.0),
        ("sidebar-bot-1-label", 32.0),
    ] {
        let Some(bounds) = frame.map.get(key).copied() else {
            failures.push(format!(
                "sidebar_label_width ({theme:?}): missing probe {key}"
            ));
            continue;
        };
        let w = px_f(bounds.size.width);
        let h = px_f(bounds.size.height);
        println!("[sidebar_label_width] {key} ({theme:?}): {w:.1}x{h:.1}");
        if w <= min_w || h <= 0.0 {
            failures.push(format!(
                "sidebar_label_width ({theme:?}): {key} collapsed ({w:.1}x{h:.1}, expected w > {min_w:.1})"
            ));
        }
    }
}

fn measure_sidebar_scroll_regions(
    window: &mut Window,
    cx: &mut App,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let task_pane = new_sidebar_scroll_pane(cx, theme, &probe, sidebar_scroll_fixture);
    let (_, _, threshold) = sidebar_split_threshold(&task_pane, &probe, window, cx);
    let short_h = threshold - 2.0;
    check_sidebar_region_matrix(&task_pane, &probe, short_h, theme, window, cx, failures);
    check_sidebar_threshold(&task_pane, &probe, theme, window, cx, failures);
    check_sidebar_mode_switch(&task_pane, &probe, short_h, theme, window, cx, failures);
    check_sidebar_reveal(&task_pane, &probe, theme, window, cx, failures);
    check_sidebar_shows_a_restored_session(&probe, theme, window, cx, failures);
    check_sidebar_no_overflow(theme, window, cx, failures);
    check_sidebar_stale_frame_clip(threshold - 32.0, theme, window, cx, failures);
    check_sidebar_pinned_and_bot_label_widths(theme, window, cx, failures);
    for (width, height) in [(SIDEBAR_W, 900.0), (400.0, 380.0)] {
        check_sidebar_offscreen_projects(theme, width, height, cx, failures);
    }
    check_sidebar_offscreen_growth(theme, window, cx, failures);
}

const OFFSCREEN_PROJECT_COUNT: usize = 50;

fn sidebar_offscreen_fixture(pane: &mut TaskListPane) {
    sidebar_scroll_fixture(pane);
    let template = pane.projects[0].clone();
    pane.projects = (0..OFFSCREEN_PROJECT_COUNT)
        .map(|p| {
            let mut project = template.clone();
            project.id = format!("p{p}");
            project.name = format!("프로젝트 {p}");
            project.tasks.truncate(p % 6);
            for (t, task) in project.tasks.iter_mut().enumerate() {
                task.id = format!("p{p}-t{t}");
                task.project_id = project.id.clone();
                task.session_id = Some(format!("s-{p}-{t}"));
            }
            project
        })
        .collect();
    let session = |id: String, project_id: Option<String>, pinned: bool| TaskSessionItem {
        id,
        title: "대화".to_string(),
        status: "idle".to_string(),
        project_id,
        updated_at: "2026-12-28T12:00:00Z".to_string(),
        pinned_at: pinned.then(|| "2026-12-28T12:00:00Z".to_string()),
    };
    pane.sessions = (0..20)
        .map(|n| session(format!("pin-{n}"), None, true))
        .chain((0..40).map(|n| session(format!("chat-{n}"), None, false)))
        .chain((0..OFFSCREEN_PROJECT_COUNT).flat_map(|p| {
            (0..p % 6).map(move |t| session(format!("s-{p}-{t}"), Some(format!("p{p}")), false))
        }))
        .collect();
    pane.pinned_section_collapsed = true;
    pane.general_sessions_section_collapsed = true;
}

#[cfg(not(feature = "gallery-observe"))]
fn press_and_release(_: &mut Window, _: &mut App, _: gpui::Point<Pixels>) {
    panic!("pane_layout_audit requires gallery-observe for pointer input")
}

#[cfg(feature = "gallery-observe")]
fn press_and_release(win: &mut Window, cx: &mut App, position: gpui::Point<Pixels>) {
    use gpui::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };
    let modifiers = Modifiers::default();
    win.observe_dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    win.observe_dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    win.observe_dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
}

struct SidebarHost {
    pane: Entity<TaskListPane>,
    outside: gpui::FocusHandle,
}

impl Render for SidebarHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = self.pane.update(cx, |pane, cx| {
            let palette = ThemePalette::for_mode(pane.theme_mode);
            pane.render_sidebar_context_menu(palette, window, cx)
        });
        div()
            .size_full()
            .child(self.pane.clone())
            .child(div().track_focus(&self.outside))
            .children(menu)
    }
}

struct SidebarBuilt {
    blocks: Vec<(usize, Bounds<Pixels>)>,
    offset: Pixels,
    max_offset: Pixels,
    view: Bounds<Pixels>,
}

impl SidebarBuilt {
    fn header(&self, pane: &Entity<TaskListPane>, project_id: &str, cx: &App) -> Bounds<Pixels> {
        let projects = &pane.read(cx).projects;
        let ix = projects.iter().position(|p| p.id == project_id).unwrap();
        let empty = projects.iter().position(|p| p.tasks.is_empty()).unwrap();
        Bounds::new(
            self.blocks[ix].1.origin,
            size(self.view.size.width, self.blocks[empty].1.size.height),
        )
    }

    fn task_row(
        &self,
        pane: &Entity<TaskListPane>,
        project_id: &str,
        row: usize,
        cx: &App,
    ) -> Bounds<Pixels> {
        let project = &pane.read(cx).projects;
        let ix = project.iter().position(|p| p.id == project_id).unwrap();
        let header = self.header(pane, project_id, cx);
        let rows = project[ix].tasks.len() as f32;
        let gap = px(space::S0_5U);
        let top = header.bottom() + gap * 2.0;
        let bottom = self.blocks[ix].1.bottom() - px(space::S1U);
        let height = (bottom + gap - top) / rows - gap;
        Bounds::new(
            point(
                header.left() + px(space::S6U),
                top + (height + gap) * row as f32,
            ),
            size(header.size.width / 2.0, height),
        )
    }
}

fn sidebar_built(pane: &Entity<TaskListPane>, cx: &App) -> SidebarBuilt {
    let pane = pane.read(cx);
    let scroll = &pane.sidebar_scroll;
    SidebarBuilt {
        blocks: pane.project_window.built_probe.borrow().clone(),
        offset: scroll.offset().y,
        max_offset: scroll.max_offset().height,
        view: scroll.bounds(),
    }
}

fn compare_sidebar_with_full_build(
    case: &str,
    expect_partial: bool,
    shown: &SidebarBuilt,
    full: &SidebarBuilt,
    failures: &mut Vec<String>,
) {
    let (built, all) = (shown.blocks.len(), full.blocks.len());
    println!(
        "[sidebar_offscreen] {case}: built {built} of {all}, offset {} of {}",
        shown.offset, shown.max_offset
    );
    if all != OFFSCREEN_PROJECT_COUNT || (built < all) != expect_partial {
        failures.push(format!(
            "sidebar_offscreen {case}: built {built} of {all}, expected partial={expect_partial}"
        ));
    }
    if (shown.offset - full.offset).abs() >= px(1.0)
        || (shown.max_offset - full.max_offset).abs() >= px(1.0)
    {
        failures.push(format!(
            "sidebar_offscreen {case}: scroll {} of {}, full build {} of {}",
            shown.offset, shown.max_offset, full.offset, full.max_offset
        ));
    }
    let in_view = full
        .blocks
        .iter()
        .filter(|(_, block)| block.bottom() > full.view.top() && block.top() < full.view.bottom());
    for (ix, want) in in_view {
        let got = shown.blocks.iter().find(|(built_ix, _)| built_ix == ix);
        if got.is_none_or(|(_, block)| {
            (block.top() - want.top()).abs() >= px(1.0)
                || (block.size.height - want.size.height).abs() >= px(1.0)
        }) {
            failures.push(format!(
                "sidebar_offscreen {case}: project {ix} should be at {want:?}, got {got:?}"
            ));
        }
    }
}

fn check_sidebar_offscreen_projects(
    theme: ThemeMode,
    width: f32,
    height: f32,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let clicked = Arc::new(Mutex::new(String::new()));
    let record = || -> Arc<dyn Fn(String) + Send + Sync> {
        let clicked = Arc::clone(&clicked);
        Arc::new(move |id| *clicked.lock().expect("clicked") = id)
    };
    let mut callbacks = sidebar_scroll_callbacks();
    callbacks.on_select_project = record();
    callbacks.on_select_room = record();
    callbacks.on_select_bot = record();
    let on_task = record();
    callbacks.on_select_project_task = Arc::new(move |_, id| on_task(id.unwrap_or_default()));
    let pane = cx.new(|cx| {
        let mut pane = TaskListPane::new(cx, callbacks);
        pane.theme_mode = theme;
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.external_context_menu = true;
        sidebar_offscreen_fixture(&mut pane);
        pane
    });
    let outside = cx.focus_handle();
    let root = cx.new(|_| SidebarHost {
        pane: pane.clone(),
        outside: outside.clone(),
    });
    let host: gpui::AnyWindowHandle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(width), px(height)),
                ))),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, _| root,
        )
        .expect("sidebar window")
        .into();
    host.update(cx, |_, window, cx| {
        let size = format!("{width:.0}x{height:.0} {theme:?}");
        let mut draws = |count: usize, cx: &mut App| {
            for _ in 0..count {
                window.draw(cx).clear();
            }
        };
        draws(4, cx);
        let max_offset = px_f(pane.read(cx).sidebar_scroll.max_offset().height);
        let mut target_failures = Vec::new();
        let mut check = |case: &str,
                         offset: f32,
                         expect_partial: bool,
                         change: &dyn Fn(&mut TaskListPane, &mut Context<TaskListPane>),
                         cx: &mut App| {
            sidebar_set_offset(&pane, cx, offset);
            draws(2, cx);
            pane.update(cx, |pane, cx| change(pane, cx));
            let frames = match case.split(' ').next() {
                Some("settled") => 3,
                Some("after") => 2,
                _ => 1,
            };
            draws(frames, cx);
            let shown = sidebar_built(&pane, cx);
            pane.read(cx).project_window.forget();
            draws(1, cx);
            let full = sidebar_built(&pane, cx);
            let case = format!("{size} {case}");
            compare_sidebar_with_full_build(&case, expect_partial, &shown, &full, failures);
            full
        };
        let mut in_view = |case: &str, row: Bounds<Pixels>, view: Bounds<Pixels>| {
            println!("[sidebar_offscreen] {size} {case}: row {row:?} in {view:?}");
            if row.size.height < px(10.0)
                || row.top() < view.top() - px(1.0)
                || row.bottom() > view.bottom() + px(1.0)
            {
                target_failures.push(format!(
                    "sidebar_offscreen {size} {case}: row {row:?} is outside {view:?}"
                ));
            }
        };
        let scroll_to = |offset: f32| {
            move |pane: &mut TaskListPane, _: &mut Context<TaskListPane>| {
                pane.sidebar_scroll.set_offset(point(px(0.0), px(offset)));
            }
        };
        for part in [0.0, 0.1, 0.35, 0.5, 0.8, 1.0] {
            let offset = -max_offset * part;
            check(&format!("at {part}"), offset, true, &scroll_to(offset), cx);
        }
        check("jump to end", 0.0, true, &scroll_to(-max_offset), cx);
        check(
            "past the end",
            -max_offset,
            true,
            &scroll_to(-max_offset - 1600.0),
            cx,
        );
        check(
            "same height content",
            -900.0,
            true,
            &|pane, _| {
                pane.projects[12].working_count = 1;
                pane.unread_session_ids.insert("s-11-0".to_string());
            },
            cx,
        );
        check(
            "pinned opened",
            -900.0,
            false,
            &|pane, _| pane.pinned_section_collapsed = false,
            cx,
        );
        check(
            "pinned closed",
            -2400.0,
            false,
            &|pane, _| pane.pinned_section_collapsed = true,
            cx,
        );
        check(
            "fewer bots",
            -2400.0,
            false,
            &|pane, _| pane.bots.truncate(1),
            cx,
        );
        check(
            "reordered",
            -2400.0,
            false,
            &|pane, _| pane.projects.rotate_left(13),
            cx,
        );
        check(
            "projects collapsed",
            -2400.0,
            false,
            &|pane, _| {
                pane.collapsed_projects = (0..40).map(|p| format!("p{p}")).collect();
            },
            cx,
        );
        check(
            "projects expanded",
            -900.0,
            false,
            &|pane, _| pane.collapsed_projects.clear(),
            cx,
        );
        check(
            "pin buttons gone",
            -2400.0,
            false,
            &|pane, _| {
                pane.pending_archiving_session_ids = pane
                    .sessions
                    .iter()
                    .filter(|session| session.id.starts_with("s-"))
                    .map(|session| session.id.clone())
                    .collect();
            },
            cx,
        );
        check(
            "title with a line break",
            -2400.0,
            false,
            &|pane, _| {
                pane.projects[2].tasks[0].title = "첫 줄\n둘째 줄".to_string();
            },
            cx,
        );
        check(
            "rooms closed",
            -2400.0,
            false,
            &|pane, _| {
                pane.rooms_section_collapsed = true;
            },
            cx,
        );
        pane.update(cx, |pane, _| {
            pane.general_sessions_section_collapsed = false
        });
        check(
            "chats closed",
            -100_000.0,
            false,
            &|pane, _| {
                pane.general_sessions_section_collapsed = true;
            },
            cx,
        );
        check("past the start", 0.0, true, &scroll_to(1600.0), cx);
        let full = check(
            "after a reveal",
            -6000.0,
            true,
            &|pane, _| {
                pane.active_selection = SidebarSelection::Project("p17".to_string());
                pane.active_session_id = Some("s-17-0".to_string());
            },
            cx,
        );
        in_view(
            "revealed task",
            full.task_row(&pane, "p17", 0, cx),
            full.view,
        );
        let full = check(
            "after a restored session",
            -6000.0,
            true,
            &|pane, cx| assert!(pane.show_session("s-17-1", cx)),
            cx,
        );
        in_view(
            "restored task",
            full.task_row(&pane, "p17", 1, cx),
            full.view,
        );
        let full = check(
            "settled after choosing a session that never arrives",
            -6000.0,
            true,
            &|pane, _| {
                pane.active_selection = SidebarSelection::Project("p22".to_string());
                pane.active_session_id = Some("never".to_string());
            },
            cx,
        );
        in_view(
            "project of a missing task",
            full.header(&pane, "p22", cx),
            full.view,
        );
        let full = check(
            "settled after scrolling away from it",
            -1200.0,
            true,
            &scroll_to(-4800.0),
            cx,
        );
        assert_eq!(full.offset, px(-4800.0), "the view moved back");
        let full = check(
            "settled after choosing a session not listed yet",
            -6000.0,
            true,
            &|pane, _| {
                pane.active_selection = SidebarSelection::Project("p17".to_string());
                pane.active_session_id = Some("late".to_string());
            },
            cx,
        );
        in_view(
            "project of a late task",
            full.header(&pane, "p17", cx),
            full.view,
        );
        let full = check(
            "after the session arrived",
            -6000.0,
            false,
            &|pane, _| {
                let project = pane.projects.iter_mut().find(|p| p.id == "p17").unwrap();
                project.tasks[2].session_id = Some("late".to_string());
            },
            cx,
        );
        in_view("late task", full.task_row(&pane, "p17", 2, cx), full.view);
        let full = check(
            "after choosing another project",
            -100.0,
            true,
            &|pane, _| {
                pane.active_selection = SidebarSelection::Project("p0".to_string());
                pane.active_session_id = None;
            },
            cx,
        );
        in_view("other project", full.header(&pane, "p0", cx), full.view);
        let full = check(
            "after choosing the late session again",
            -6000.0,
            true,
            &|pane, _| {
                pane.active_selection = SidebarSelection::Project("p17".to_string());
                pane.active_session_id = Some("late".to_string());
            },
            cx,
        );
        in_view(
            "late task again",
            full.task_row(&pane, "p17", 2, cx),
            full.view,
        );
        let pin = |pane: &mut TaskListPane, pinned: bool| {
            let session = pane.sessions.iter_mut().find(|s| s.id == "s-17-3").unwrap();
            session.pinned_at = pinned.then(|| "2026-12-28T12:00:00Z".to_string());
        };
        pane.update(cx, |pane, _| {
            pane.pending_archiving_session_ids.clear();
            pin(pane, true);
        });
        check(
            "after showing a pinned session",
            -6000.0,
            true,
            &|pane, cx| assert!(pane.show_session("s-17-3", cx)),
            cx,
        );
        let full = check(
            "after the shown session was unpinned",
            -6000.0,
            false,
            &|pane, _| pin(pane, false),
            cx,
        );
        in_view(
            "unpinned task",
            full.task_row(&pane, "p17", 3, cx),
            full.view,
        );
        check(
            "after choosing a bot that is not listed",
            -6000.0,
            true,
            &|pane, _| pane.active_selection = SidebarSelection::Bot("gone".to_string()),
            cx,
        );
        check(
            "after choosing a room in a closed section",
            -6000.0,
            true,
            &|pane, _| pane.active_selection = SidebarSelection::Room("r0".to_string()),
            cx,
        );
        let full = check(
            "after the room section opened",
            -6000.0,
            false,
            &|pane, _| pane.rooms_section_collapsed = false,
            cx,
        );
        let room = probe.lock().expect("probe")["sidebar-room-0"];
        in_view("revealed room", room, full.view);
        pane.update(cx, |pane, _| pane.rooms_overflow_expanded = false);
        check(
            "active room past the limit",
            -2400.0,
            height > 820.0,
            &|pane, _| pane.rooms.rotate_left(1),
            cx,
        );
        check(
            "projects under pinned names",
            -2400.0,
            false,
            &|pane, _| {
                for session in &mut pane.sessions {
                    if session.pinned_at.is_some() {
                        session.project_id = Some("p1".to_string());
                    }
                }
            },
            cx,
        );

        pane.update(cx, |pane, _| pane.pinned_section_collapsed = false);
        let mut recovers = |case: &str, change: &dyn Fn(&mut TaskListPane)| {
            sidebar_set_offset(&pane, cx, -2400.0);
            draws(2, cx);
            pane.update(cx, |pane, _| change(pane));
            let counts = [(); 4].map(|_| {
                draws(1, cx);
                pane.read(cx).project_window.built_probe.borrow().len()
            });
            println!("[sidebar_offscreen] {size} {case}: built {counts:?}");
            let full = counts.map(|built| built == OFFSCREEN_PROJECT_COUNT);
            if full != [false, true, false, false] {
                failures.push(format!(
                    "sidebar_offscreen {size} {case}: want one full build, got {counts:?}"
                ));
            }
        };
        recovers("wrong saved height", &|pane| {
            let shown = pane.project_window.built_probe.borrow()[1].0;
            pane.project_window.stretch_saved(shown, px(80.0));
        });
        recovers("taller room rows", &|pane| {
            pane.rooms[0].name = "첫 줄\n둘째 줄\n셋째 줄".to_string();
        });
        recovers("jump during layout", &|pane| {
            pane.sidebar_scroll.scroll_to_bottom();
        });
        recovers("jump up during layout", &|pane| {
            pane.sidebar_scroll.scroll_to_item(0);
        });
        failures.append(&mut target_failures);
    })
    .expect("sidebar checks");
    host.update(cx, |_, window, cx| {
        let built = |cx: &App| pane.read(cx).project_window.built_probe.borrow().len();
        let draw = |count: usize, window: &mut Window, cx: &mut App| {
            for _ in 0..count {
                window.draw(cx).clear();
            }
            built(cx)
        };
        let in_sidebar = |window: &Window, cx: &App| {
            let pane = &pane.read(cx).focus_handle;
            !pane.is_focused(window) && pane.contains_focused(window, cx)
        };
        let size = format!("{width:.0}x{height:.0} {theme:?}");
        for (target, id) in [("task", "s-17-0"), ("project", "p17"), ("room", "r1"), ("bot", "b0")] {
            window.blur();
            pane.update(cx, |pane, _| {
                pane.sidebar_scroll.set_offset(point(px(0.0), px(0.0)));
                pane.pinned_section_collapsed = true;
            });
            draw(3, window, cx);
            pane.read(cx).project_window.forget();
            draw(1, window, cx);
            let full = sidebar_built(&pane, cx);
            let row = match target {
                "task" => full.task_row(&pane, "p17", 0, cx),
                "project" => full.header(&pane, "p17", cx),
                "room" => probe.lock().expect("probe")["sidebar-room-0"],
                _ => probe.lock().expect("probe")["sidebar-bot-0"],
            };
            let scroll = (full.view.center().y - row.center().y).min(px(0.0));
            pane.read(cx).sidebar_scroll.set_offset(point(px(0.0), scroll));
            draw(2, window, cx);
            let before = built(cx);
            let scrolled = pane.read(cx).sidebar_scroll.offset().y;
            press_and_release(window, cx, row.center() + point(px(0.0), scrolled));
            let chosen = std::mem::take(&mut *clicked.lock().expect("clicked"));
            let after = draw(3, window, cx);
            let kept = in_sidebar(window, cx);
            let on_pane = pane.read(cx).focus_handle.is_focused(window);
            println!(
                "[sidebar_offscreen] {size} click {target}: built {before} -> {after}, row keeps focus {kept}, pane has focus {on_pane}, chose {chosen}"
            );
            if chosen != id
                || kept
                || before >= OFFSCREEN_PROJECT_COUNT || after >= OFFSCREEN_PROJECT_COUNT {
                failures.push(format!(
                    "sidebar_offscreen {size} click {target}: built {before} -> {after}, row keeps focus {kept}, chose {chosen}"
                ));
            }
        }

        window.blur();
        pane.read(cx)
            .sidebar_scroll
            .set_offset(point(px(0.0), px(0.0)));
        let before = draw(3, window, cx);
        window.focus_next();
        let inside = draw(1, window, cx);
        let stops = |window: &mut Window, cx: &mut App| {
            let first = window.focused(cx);
            let mut stops = Vec::new();
            while stops.len() < 1000 {
                stops.push(window.focused(cx));
                window.focus_next();
                if window.focused(cx) == first {
                    break;
                }
            }
            stops
        };
        let order = stops(window, cx);
        pane.read(cx).project_window.forget();
        draw(1, window, cx);
        let full_order = stops(window, cx);
        let rows: usize = pane.read(cx).projects.iter().map(|p| p.tasks.len()).sum();
        println!(
            "[sidebar_offscreen] {size} focus: built {before} -> {inside}, stops {}, rows {rows}",
            order.len()
        );
        if before >= OFFSCREEN_PROJECT_COUNT
            || inside != OFFSCREEN_PROJECT_COUNT
            || order.len() < rows
            || order != full_order
        {
            failures.push(format!(
                "sidebar_offscreen {size} focus: built {before} -> {inside}, stops {} and {} in a full build, rows {rows}",
                order.len(),
                full_order.len()
            ));
        }

        for case in ["bot menu", "settings stand-in"] {
            window.blur();
            draw(2, window, cx);
            window.focus_next();
            draw(1, window, cx);
            let order = stops(window, cx);
            let far = order.len() * 3 / 4;
            let row = order[far].clone().expect("far row");
            row.focus(window);
            draw(2, window, cx);
            let held = if case == "bot menu" {
                pane.update(cx, |pane, cx| {
                    pane.open_bot_context_menu(
                        "b0".to_string(),
                        point(px(40.0), px(40.0)),
                        window,
                        cx,
                    );
                });
                let held = draw(3, window, cx);
                window.dispatch_keystroke(gpui::Keystroke::parse("escape").expect("escape"), cx);
                held
            } else {
                pane.update(cx, |pane, _| pane.return_focus_held = true);
                outside.focus(window);
                let held = draw(3, window, cx);
                pane.update(cx, |pane, _| pane.return_focus_held = false);
                row.focus(window);
                held
            };
            draw(2, window, cx);
            let back = window.focused(cx).as_ref() == Some(&row) && in_sidebar(window, cx);
            window.focus_next();
            let next = window.focused(cx) == order[(far + 1) % order.len()];
            outside.focus(window);
            let left = draw(2, window, cx);
            println!(
                "[sidebar_offscreen] {size} {case}: built {held} while open, {left} after leaving, focus back {back}, next stop {next}"
            );
            if !back || !next || left >= OFFSCREEN_PROJECT_COUNT {
                failures.push(format!(
                    "sidebar_offscreen {size} {case}: built {held} while open, {left} after leaving, focus back {back}, next stop {next}"
                ));
            }
        }
        window.remove_window();
    })
    .expect("sidebar focus");
}

fn check_sidebar_offscreen_growth(
    theme: ThemeMode,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let pane = new_sidebar_scroll_pane(cx, theme, &probe, |pane| {
        sidebar_offscreen_fixture(pane);
        pane.sessions.clear();
    });
    let grown = px_f(window.viewport_size().height);
    for (place, offset) in [("middle", -2400.0), ("end", -100_000.0)] {
        let [shown, full] = [false, true].map(|build_all| {
            sidebar_draw(&pane, &probe, 260.0, 3, window, cx);
            sidebar_set_offset(&pane, cx, offset);
            sidebar_draw(&pane, &probe, 260.0, 3, window, cx);
            if build_all {
                pane.read(cx).project_window.forget();
            }
            sidebar_draw(&pane, &probe, grown, 1, window, cx);
            sidebar_built(&pane, cx)
        });
        let case = format!("260 -> {grown:.0} high, {place} {theme:?}");
        compare_sidebar_with_full_build(&case, true, &shown, &full, failures);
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
                streaming_prose: Some(
                    "버그 조사 스트리밍 본문이 좌측 한 글자 폭으로 세로로 찌그러지지 않고 카드 내부 전체 폭으로 자연스럽게 줄바꿈되는지 확인합니다.".to_string(),
                ),
                note: Some(WorkingNote {
                    kind: WorkingNoteKind::Warn,
                    lead: Some("긴 주의 제목".to_string()),
                    body: "https://example.com/very/long/unspaced/url/inside/working/note/bar".to_string(),
                }),
                details: WorkingDetails::default(),
                details_expanded: false,
                waiting_in_room: false,
                subtask_count: 0,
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
    let card_w = px_f(card_b.size.width);
    let card_h = px_f(card_b.size.height);
    if card_w < width * 0.7 || (card_w < 40.0 && card_h > 44.0) {
        failures.push(format!(
            "working_card w={width:.0}: streaming card crushed {card_w:.1}x{card_h:.1}"
        ));
    }
}

fn measure_working_room_late(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
    failures: &mut Vec<String>,
) {
    for &pane_w in &[600.0f32, 720.0, 900.0, 1024.0, 1280.0] {
        let late_probe = new_probe();
        let late_avatar = resolve_bot_avatar(None, "bot-bug-hunter", palette.agents.len());
        let late_room = WorkingRoomData {
            id: "wk-room-late".to_string(),
            room_name: "그룹 대화 · 버그 조사 및 긴 협업 작업방".to_string(),
            entries: vec![WorkingRoomEntry {
                card: WorkingCardData {
                    id: "wk-late-1".to_string(),
                    header: WorkingHeaderKind::Bot(WorkingBotIdentity {
                        name: "버그 조사 · Claude".to_string(),
                        avatar: late_avatar,
                    }),
                    stage: WorkingStage::Writing,
                    visual_state: WorkingVisualState::Late,
                    elapsed_ms: 78_000,
                    phase_label: Some("응답 작성 중…".to_string()),
                    done_summary: None,
                    steps: Vec::new(),
                    streaming_prose: None,
                    note: Some(WorkingNote {
                        kind: WorkingNoteKind::Warn,
                        lead: Some("78초째 아무 소식이 없습니다.".to_string()),
                        body: "명령이 뭔가를 기다리고 있을 수 있습니다. 멈추면 여기까지 한 것은 그대로 남습니다.".to_string(),
                    }),
                    details: WorkingDetails::default(),
                    details_expanded: false,
                    waiting_in_room: false,
                    subtask_count: 0,
                },
                callbacks: Default::default(),
            }],
            on_stop_all: Some(Arc::new(|_| {})),
        };

        let late_el =
            render_working_room_observed(&late_room, palette, Some(Arc::clone(&late_probe)));
        let late_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let late_cap = Rc::clone(&late_slot);
        let container_w = (pane_w - SIDEBAR_W).max(320.0);
        let feed_w = (container_w - 48.0).min(780.0);
        let late_root = div()
            .w(px(container_w))
            .h(px(640.0))
            .px(px(24.0))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(780.0))
                    .min_w_0()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .on_children_prepainted(move |children, _, _| {
                        if let Some(b) = children.first().copied() {
                            *late_cap.borrow_mut() = Some(b);
                        }
                    })
                    .child(late_el),
            );
        prepaint_sized(late_root.into_any_element(), container_w, 640.0, window, cx);
        let late_card = late_slot.borrow().unwrap_or_default();
        let lmap = late_probe.lock().expect("late_probe").clone();
        let l_lead = lmap.get("wk-note-lead").copied().unwrap_or_default();
        let l_body = lmap.get("wk-note-body").copied().unwrap_or_default();
        let l_stop = lmap.get("wk-room-stop-all").copied().unwrap_or_default();
        let lead_w = px_f(l_lead.size.width);
        let lead_h = px_f(l_lead.size.height);
        let body_w = px_f(l_body.size.width);
        let body_h = px_f(l_body.size.height);
        println!(
            "[working_room_late] win_w={pane_w:.0} feed_w={feed_w:.0} ({:?}): card={:.1}x{:.1} (r={:.1}) lead={:.1}x{:.1}@({:.1},{:.1}..{:.1}) body={:.1}x{:.1}@({:.1},{:.1}) stop_r={:.1}",
            palette.mode,
            px_f(late_card.size.width),
            px_f(late_card.size.height),
            right_of(late_card),
            lead_w,
            lead_h,
            px_f(l_lead.origin.x),
            px_f(l_lead.origin.y),
            bottom_of(l_lead),
            body_w,
            body_h,
            px_f(l_body.origin.x),
            px_f(l_body.origin.y),
            right_of(l_stop),
        );
        if lead_w < 140.0 || (lead_w < 40.0 && lead_h > 44.0) {
            failures.push(format!(
                "working_room_late win_w={pane_w:.0} ({:?}): note lead crushed {lead_w:.1}x{lead_h:.1}",
                palette.mode,
            ));
        }
        if bottom_of(l_lead) > px_f(l_body.origin.y) + 0.5 {
            failures.push(format!(
                "working_room_late win_w={pane_w:.0} ({:?}): note lead overlaps body lead_bottom={:.1} > body_top={:.1}",
                palette.mode,
                bottom_of(l_lead),
                px_f(l_body.origin.y),
            ));
        }
        if body_w < 140.0 || (body_w < 40.0 && body_h > 44.0) {
            failures.push(format!(
                "working_room_late win_w={pane_w:.0} ({:?}): note body crushed {body_w:.1}x{body_h:.1}",
                palette.mode,
            ));
        }
        if right_of(l_stop) > right_of(late_card) - 8.0 + EPS {
            failures.push(format!(
                "working_room_late win_w={pane_w:.0} ({:?}): stop button right {:.1} > card right - 8 ({:.1})",
                palette.mode,
                right_of(l_stop),
                right_of(late_card) - 8.0,
            ));
        }
        if px_f(late_card.size.width) > feed_w + EPS {
            failures.push(format!(
                "working_room_late win_w={pane_w:.0} ({:?}): card width {:.1} > feed width {feed_w:.1}",
                palette.mode,
                px_f(late_card.size.width),
            ));
        }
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
                on_delete_routine: Arc::new(|_, _| {}),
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

    for mode in [
        ScheduleViewMode::Day,
        ScheduleViewMode::Week,
        ScheduleViewMode::Month,
    ] {
        schedule_pane.update(cx, |p, cx| {
            p.set_view_mode(mode, cx);
        });
        let outer = prepaint_entity_in_window(schedule_pane.clone(), pane_w, pane_h, window, cx);
        let map = probe.lock().expect("probe").clone();
        let cal_col = map
            .get("schedule-calendar-col")
            .copied()
            .unwrap_or_default();
        let up_col = map
            .get("schedule-upcoming-sidebar")
            .copied()
            .unwrap_or_default();
        if px_f(outer.size.width) < pane_w - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "schedule_pane[{mode:?}] {win_w}x{win_h}: outer collapsed to {:.1}x{:.1}",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }
        if px_f(cal_col.size.width) <= 0.0 || px_f(cal_col.size.height) <= 0.0 {
            failures.push(format!(
                "schedule_pane[{mode:?}] {win_w}x{win_h}: calendar col zero-sized ({:.1}x{:.1})",
                px_f(cal_col.size.width),
                px_f(cal_col.size.height)
            ));
        }
        if px_f(up_col.size.width) <= 0.0 || px_f(up_col.size.height) <= 0.0 {
            failures.push(format!(
                "schedule_pane[{mode:?}] {win_w}x{win_h}: upcoming sidebar zero-sized ({:.1}x{:.1})",
                px_f(up_col.size.width),
                px_f(up_col.size.height)
            ));
        }
        if mode == ScheduleViewMode::Week {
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
    }
}

fn check_schedule_load_states(cx: &mut App, failures: &mut Vec<String>) {
    let issued = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let issued_by_pane = Arc::clone(&issued);
    let pane = cx.new(|cx| {
        SchedulePane::new(
            cx,
            SchedulePaneCallbacks {
                on_reload_range: Arc::new(move |request_gen, _, _, _| {
                    issued_by_pane.store(request_gen, std::sync::atomic::Ordering::SeqCst);
                }),
                on_new_schedule: Arc::new(|| {}),
                on_edit_routine: Arc::new(|_, _| {}),
                on_run_routine: Arc::new(|_, _| {}),
                on_delete_routine: Arc::new(|_, _| {}),
                on_open_bot: Arc::new(|_| {}),
                on_open_automations: Arc::new(|| {}),
            },
        )
    });
    let last_gen = || issued.load(std::sync::atomic::Ordering::SeqCst);
    let response = || ScheduleCalendarResponse {
        upcoming: vec![ScheduleUpcomingItem {
            routine_id: "rt-a".to_string(),
            bot_id: "bot-a".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut expect = |step: &str, cx: &App, state: CalendarAvailability, has_schedules: bool| {
        let pane = pane.read(cx);
        let actual = (pane.availability(), pane.has_schedules());
        if actual != (state, has_schedules) {
            failures.push(format!(
                "schedule_states {step}: {actual:?} != {:?}",
                (state, has_schedules)
            ));
        }
    };

    pane.update(cx, |pane, cx| pane.reload_current_range(cx));
    expect("first load", cx, CalendarAvailability::Loading, false);

    pane.update(cx, |pane, cx| {
        pane.apply_calendar_result(last_gen(), Err("503".to_string()), cx);
    });
    expect("failed list", cx, CalendarAvailability::Failed, false);

    pane.update(cx, |pane, cx| {
        pane.reload_current_range(cx);
        pane.apply_calendar_result(last_gen(), Ok(response()), cx);
        pane.set_error(Some("403".to_string()), cx);
    });
    expect("rejected change", cx, CalendarAvailability::Ready, true);

    pane.update(cx, |pane, cx| {
        pane.reload_current_range(cx);
        pane.apply_calendar_result(last_gen(), Err("503".to_string()), cx);
    });
    expect("failed refresh", cx, CalendarAvailability::Failed, true);

    pane.update(cx, |pane, cx| pane.reload_current_range(cx));
    let previous_connection_gen = last_gen();
    pane.update(cx, |pane, cx| pane.reset_connection(cx));
    expect("connection reset", cx, CalendarAvailability::Loading, false);
    pane.update(cx, |pane, cx| {
        pane.apply_calendar_result(previous_connection_gen, Ok(response()), cx);
    });
    expect("late response", cx, CalendarAvailability::Loading, false);

    pane.update(cx, |pane, cx| {
        pane.reload_current_range(cx);
        pane.apply_calendar_result(last_gen(), Ok(response()), cx);
    });
    expect("new connection", cx, CalendarAvailability::Ready, true);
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
            is_factory_paused: false,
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
                    artifacts: vec![
                        QaArtifact {
                            artifact_id: "summary.json".to_string(),
                            kind: "summary_json".to_string(),
                            rel_path: "requests/qa-req-1/android/1/summary.json".to_string(),
                            sha256: "abcdef012345".to_string(),
                            bytes: 512,
                            request_id: Some("qa-req-1".to_string()),
                            platform: Some(QaPlatform::Android),
                            attempt: Some(1),
                        },
                        QaArtifact {
                            artifact_id: "launch-screen.png".to_string(),
                            kind: "screenshot".to_string(),
                            rel_path: "requests/qa-req-1/android/1/launch-screen.png".to_string(),
                            sha256: "fedcba543210".to_string(),
                            bytes: 4096,
                            request_id: Some("qa-req-1".to_string()),
                            platform: Some(QaPlatform::Android),
                            attempt: Some(1),
                        },
                    ],
                }],
                is_af_run_done: false,
            }],
            cx,
        );
        pane
    });
    let qa_outer = prepaint_entity_in_window(qa_pane.clone(), narrow_w, pane_h, window, cx);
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

    qa_pane.update(cx, |pane, cx| {
        pane.selected_artifact = Some(QaArtifactTarget {
            request_id: "qa-req-1".to_string(),
            platform: QaPlatform::Android,
            attempt: 1,
            artifact: QaArtifact {
                artifact_id: "summary.json".to_string(),
                kind: "summary_json".to_string(),
                rel_path: "requests/qa-req-1/android/1/summary.json".to_string(),
                sha256: "abcdef012345".to_string(),
                bytes: 512,
                request_id: Some("qa-req-1".to_string()),
                platform: Some(QaPlatform::Android),
                attempt: Some(1),
            },
        });
        pane.artifact_preview = Some(QaArtifactPreviewState::Text {
            content_type: "application/octet-stream".to_string(),
            text: "{\n  \"status\": \"PASS\"\n}".to_string(),
            bytes: 24,
            truncated: false,
        });
        cx.notify();
    });
    let qa_preview_outer = prepaint_entity_in_window(qa_pane, narrow_w, pane_h, window, cx);
    if right_of(qa_preview_outer) > narrow_w + EPS {
        failures.push(format!(
            "qa_pane {win_w}x{win_h}: artifact preview right {:.1} > outer {:.1}",
            right_of(qa_preview_outer),
            narrow_w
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
        auth_expired_providers: Default::default(),
        accounts: vec![
            ProviderAccountWithStatus {
                account: ProviderAccount {
                    id: "acct-custom-1".to_string(),
                    provider_kind: "anthropic".to_string(),
                    label: "프로덕션 메인 구독 계정 긴 라벨".to_string(),
                    default_display_number: None,
                    display_alias: None,
                    auth_generation: None,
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
                    verification_state: None,
                    isolation_status: None,
                    identity_source: None,
                    identity_subject: None,
                    identity_org: None,
                    auth_generation: None,
                    failure_class: None,
                    usage: None,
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
                    default_display_number: None,
                    display_alias: None,
                    auth_generation: None,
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
                    verification_state: None,
                    isolation_status: None,
                    identity_source: None,
                    identity_subject: None,
                    identity_org: None,
                    auth_generation: None,
                    failure_class: None,
                    usage: None,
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
        busy: false,
        error_message: None,
        probing_account_id: None,
        login_command: None,
        login_command_notice: None,
        ..Default::default()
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
    check_probe_no_vertical_crush(
        &format!("provider_accounts {win_w}x{win_h}"),
        &amap,
        failures,
    );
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
                on_open_custom_install: Arc::new(|| {}),
                on_open_install: Arc::new(|_, _| {}),
                on_open_oauth: Arc::new(|_| {}),
                on_refresh_oauth: Arc::new(|_| {}),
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
            title_ko: "아주 긴 MCP 서버 제목이 테스트·켜기·설정·제거 버튼을 밀어내지 않는지 확인"
                .to_string(),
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
                    "@very-long-scope/mcp-server-with-extremely-long-package-name@1.2.3"
                        .to_string(),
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
            owner_confirmed: true,
            oauth: None,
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

fn all_available_caps() -> desk_protocol::Capabilities {
    desk_protocol::Capabilities {
        schema: desk_protocol::CAPABILITIES_SCHEMA,
        items: desk_protocol::CapabilityId::ALL
            .iter()
            .map(|id| {
                (
                    id.id().to_string(),
                    desk_protocol::CapabilityState::Available,
                )
            })
            .collect(),
        ..Default::default()
    }
}

fn measure_settings_computer_control(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let container_w = (win_w - SIDEBAR_W).max(360.0);
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(cx, factory_stop.clone(), SettingsPaneCallbacks::default());
        p.set_capabilities(Some(all_available_caps()), cx);
        p.theme_mode = theme;
        p.active_tab = SettingsTab::General;
        p
    });

    for (variant, status, feedback, expect_notice) in [
        (
            "locked-missing-sr",
            ComputerStatusDto {
                platform: "macos".to_string(),
                helper_available: true,
                helper_path: Some(
                    "/Applications/AgentFlow.app/Contents/Helpers/AgentFlowComputerUse.app"
                        .to_string(),
                ),
                accessibility_granted: true,
                screen_recording_granted: false,
                permissions_verified: Some(true),
                accessibility_state: PermissionProbeState::Granted,
                screen_recording_state: PermissionProbeState::Denied,
                session_locked: true,
                signing: None,
                active_sessions: Vec::new(),
                estop_active: false,
            },
            Some(("손쉬운 사용 설정 화면을 열었습니다.".to_string(), false)),
            false,
        ),
        (
            "helper-missing-err",
            ComputerStatusDto {
                platform: "macos".to_string(),
                helper_available: false,
                helper_path: None,
                accessibility_granted: false,
                screen_recording_granted: false,
                permissions_verified: Some(false),
                accessibility_state: PermissionProbeState::Unverifiable,
                screen_recording_state: PermissionProbeState::Unverifiable,
                session_locked: false,
                signing: None,
                active_sessions: Vec::new(),
                estop_active: false,
            },
            Some((
                "컴퓨터 제어 상태를 불러오지 못했습니다. 잠시 후 다시 시도해 주세요.".to_string(),
                true,
            )),
            false,
        ),
        (
            "adhoc-missing-ax",
            ComputerStatusDto {
                platform: "macos".to_string(),
                helper_available: true,
                helper_path: Some(
                    "/Applications/AgentFlow.app/Contents/Helpers/AgentFlowComputerUse.app"
                        .to_string(),
                ),
                accessibility_granted: false,
                screen_recording_granted: true,
                permissions_verified: Some(true),
                accessibility_state: PermissionProbeState::Denied,
                screen_recording_state: PermissionProbeState::Granted,
                session_locked: false,
                signing: Some(ComputerHelperSigning::Adhoc),
                active_sessions: Vec::new(),
                estop_active: false,
            },
            Some((
                "컴퓨터 제어 상태를 다시 확인하고 있습니다...".to_string(),
                false,
            )),
            true,
        ),
        (
            "adhoc-all-granted",
            ComputerStatusDto {
                platform: "macos".to_string(),
                helper_available: true,
                helper_path: Some(
                    "/Applications/AgentFlow.app/Contents/Helpers/AgentFlowComputerUse.app"
                        .to_string(),
                ),
                accessibility_granted: true,
                screen_recording_granted: true,
                permissions_verified: Some(true),
                accessibility_state: PermissionProbeState::Granted,
                screen_recording_state: PermissionProbeState::Granted,
                session_locked: false,
                signing: Some(ComputerHelperSigning::Adhoc),
                active_sessions: Vec::new(),
                estop_active: false,
            },
            Some((
                "컴퓨터 제어 상태를 다시 확인하고 있습니다...".to_string(),
                false,
            )),
            true,
        ),
        (
            "developer-id-missing-ax",
            ComputerStatusDto {
                platform: "macos".to_string(),
                helper_available: true,
                helper_path: Some(
                    "/Applications/AgentFlow.app/Contents/Helpers/AgentFlowComputerUse.app"
                        .to_string(),
                ),
                accessibility_granted: false,
                screen_recording_granted: true,
                permissions_verified: Some(true),
                accessibility_state: PermissionProbeState::Denied,
                screen_recording_state: PermissionProbeState::Granted,
                session_locked: false,
                signing: Some(ComputerHelperSigning::DeveloperId),
                active_sessions: Vec::new(),
                estop_active: false,
            },
            Some((
                "컴퓨터 제어 상태를 다시 확인하고 있습니다...".to_string(),
                false,
            )),
            false,
        ),
    ] {
        let probe_slot: SettingsLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        let root_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let root_cap = Rc::clone(&root_slot);

        pane.update(cx, |p, cx| {
            p.theme_mode = theme;
            p.active_tab = SettingsTab::General;
            p.computer_status = Some(status);
            p.computer_feedback = feedback;
            p.layout_probe = Some(Rc::clone(&probe_slot));
            cx.notify();
        });

        let content = pane.update(cx, |p, cx| {
            p.render_pane_content(ThemePalette::for_mode(theme), true, true, cx)
        });
        let measured = div().w_full().max_w(px(760.0)).child(content);
        let wrapper = div()
            .w(px(container_w))
            .px(px(24.0))
            .py(px(24.0))
            .flex()
            .justify_center()
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    *root_cap.borrow_mut() = Some(first);
                }
            })
            .child(measured);

        prepaint_sized(wrapper.into_any_element(), container_w, win_h, window, cx);
        pane.update(cx, |p, _| {
            p.layout_probe = None;
        });

        let root_bounds = root_slot.borrow().unwrap_or_default();
        let root_left = px_f(root_bounds.origin.x);
        let root_right = right_of(root_bounds);
        let probed = probe_slot.borrow();

        let card_bounds = probed
            .iter()
            .find(|(tag, _)| tag == "computer-control-card[0]")
            .map(|(_, b)| *b);
        let card_children: Vec<Bounds<Pixels>> = probed
            .iter()
            .filter(|(tag, _)| tag.starts_with("computer-control-card-children["))
            .map(|(_, b)| *b)
            .collect();
        let row_bounds: Vec<Bounds<Pixels>> = probed
            .iter()
            .filter(|(tag, _)| tag.starts_with("computer-control-rows["))
            .map(|(_, b)| *b)
            .collect();
        let action_bounds: Vec<Bounds<Pixels>> = probed
            .iter()
            .filter(|(tag, _)| tag.starts_with("computer-control-actions["))
            .map(|(_, b)| *b)
            .collect();
        let feedback_bounds = probed
            .iter()
            .find(|(tag, _)| tag == "computer-control-feedback[0]")
            .map(|(_, b)| *b);
        let notice_bounds = probed
            .iter()
            .find(|(tag, _)| tag == "computer-control-signing-notice[0]")
            .map(|(_, b)| *b);

        if let Some(card) = card_bounds {
            let (top_pad, bottom_pad) = match (card_children.first(), card_children.last()) {
                (Some(first), Some(last)) => (
                    px_f(first.origin.y) - px_f(card.origin.y),
                    bottom_of(card) - bottom_of(*last),
                ),
                _ => (0.0, 0.0),
            };
            println!(
                "[settings_computer_control:{variant}] {win_w}x{win_h} ({theme:?}): card={:.1}x{:.1} rows={} actions={} pad=({:.1},{:.1})",
                px_f(card.size.width),
                px_f(card.size.height),
                row_bounds.len(),
                action_bounds.len(),
                top_pad,
                bottom_pad,
            );
            if (top_pad - bottom_pad).abs() > EPS {
                failures.push(format!(
                    "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): asymmetric card vertical padding top={top_pad:.1} bottom={bottom_pad:.1}"
                ));
            }
            if px_f(card.origin.x) < root_left - EPS || right_of(card) > root_right + EPS {
                failures.push(format!(
                    "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): card overflow [{:.1}..{:.1}] outside [{root_left:.1}..{root_right:.1}]",
                    px_f(card.origin.x),
                    right_of(card)
                ));
            }
        } else {
            failures.push(format!(
                "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): missing computer-control-card[0]"
            ));
        }

        if row_bounds.len() != 3 {
            failures.push(format!(
                "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): expected 3 status rows, got {}",
                row_bounds.len()
            ));
        }
        if action_bounds.len() != 4 {
            failures.push(format!(
                "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): expected 4 action buttons, got {}",
                action_bounds.len()
            ));
        }
        if feedback_bounds.is_none() {
            failures.push(format!(
                "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): missing feedback banner probe"
            ));
        }
        match (expect_notice, notice_bounds) {
            (true, Some(notice)) => {
                let notice_h = px_f(notice.size.height);
                let chrome_h = 2.0 * crate::theme::space::S2U + 2.0;
                let lines = (notice_h - chrome_h) / crate::theme::type_scale::LH_XS2;
                println!(
                    "[settings_computer_control:{variant}] {win_w}x{win_h} ({theme:?}): signing-notice={:.1}x{:.1} x=[{:.1}..{:.1}] lines={lines:.2}",
                    px_f(notice.size.width),
                    notice_h,
                    px_f(notice.origin.x),
                    right_of(notice),
                );
                if lines < 1.0 - 0.05 || (lines - lines.round()).abs() > 0.05 {
                    failures.push(format!(
                        "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): signing notice height {notice_h:.1} is not padding+border+N*line ({lines:.2} lines)"
                    ));
                }
                if let Some(row) = row_bounds.first()
                    && ((px_f(notice.origin.x) - px_f(row.origin.x)).abs() > EPS
                        || (right_of(notice) - right_of(*row)).abs() > EPS)
                {
                    failures.push(format!(
                        "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): signing notice x=[{:.1}..{:.1}] not aligned with status rows x=[{:.1}..{:.1}]",
                        px_f(notice.origin.x),
                        right_of(notice),
                        px_f(row.origin.x),
                        right_of(*row),
                    ));
                }
            }
            (true, None) => failures.push(format!(
                "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): missing ad-hoc signing notice"
            )),
            (false, Some(_)) => failures.push(format!(
                "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): unexpected ad-hoc signing notice"
            )),
            (false, None) => {}
        }

        for (tag, b) in probed.iter() {
            if !tag.starts_with("computer-control-") {
                continue;
            }
            let w = px_f(b.size.width);
            let h = px_f(b.size.height);
            if w <= 0.0 || h <= 0.0 {
                failures.push(format!(
                    "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): zero-size {tag} ({w:.1}x{h:.1})"
                ));
            }
            check_no_vertical_crush(
                &format!("settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}):{tag}"),
                *b,
                failures,
            );
            if px_f(b.origin.x) < root_left - EPS || right_of(*b) > root_right + EPS {
                failures.push(format!(
                    "settings_computer_control:{variant} {win_w}x{win_h} ({theme:?}): {tag} overflow [{:.1}..{:.1}] outside [{root_left:.1}..{root_right:.1}]",
                    px_f(b.origin.x),
                    right_of(*b)
                ));
            }
        }
    }
}

fn measure_agent_config_pane(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    use desk_protocol::{
        AgentConfigFileContent, AgentConfigFileDescriptor, AgentHookItem, AgentMcpServerItem,
        AgentSkillItem, LoadedSessionAgentConfig,
    };
    let pane_w = win_w - SIDEBAR_W;
    let pane_h = win_h - CHROME_H;

    let pane = cx.new(|cx| {
        let mut p = AgentConfigPane::new(cx);
        p.theme_mode = theme;
        p.set_on_back_to_settings(Arc::new(|_, _| {}));
        p.sync_workspace_context(
            vec![
                AgentConfigProjectRef {
                    id: "proj-1".to_string(),
                    name: "agentflow-desk".to_string(),
                },
                AgentConfigProjectRef {
                    id: "proj-2".to_string(),
                    name: "agentflow-core".to_string(),
                },
            ],
            vec![
                AgentConfigSessionRef {
                    id: "sess-aabb0cd4cc".to_string(),
                    title: "하잉".to_string(),
                    provider: "claude".to_string(),
                },
                AgentConfigSessionRef {
                    id: "sess-ddeeff1122".to_string(),
                    title: "하잉".to_string(),
                    provider: "claude".to_string(),
                },
                AgentConfigSessionRef {
                    id: "sess-3344556677".to_string(),
                    title: "레이아웃 실측 점검 세션".to_string(),
                    provider: "codex".to_string(),
                },
            ],
            None,
            cx,
        );
        p.set_snapshot_data(
            AgentConfigSnapshotData {
                files: vec![
                    AgentConfigFileDescriptor {
                        root: "agentflow".to_string(),
                        path: "INSTRUCTIONS.md".to_string(),
                        exists: true,
                        role: Some("primary".to_string()),
                        provider: Some("all".to_string()),
                        scope: Some("user".to_string()),
                        kind: Some("instructions".to_string()),
                        name: Some("INSTRUCTIONS.md".to_string()),
                        ..Default::default()
                    },
                    AgentConfigFileDescriptor {
                        root: "claude".to_string(),
                        path: "CLAUDE.md".to_string(),
                        exists: true,
                        role: Some("legacy".to_string()),
                        provider: Some("claude".to_string()),
                        scope: Some("user".to_string()),
                        kind: Some("memory".to_string()),
                        name: Some("CLAUDE.md".to_string()),
                        ..Default::default()
                    },
                    AgentConfigFileDescriptor {
                        root: "codex".to_string(),
                        path: "AGENTS.md".to_string(),
                        exists: true,
                        role: Some("legacy".to_string()),
                        provider: Some("codex".to_string()),
                        scope: Some("user".to_string()),
                        kind: Some("memory".to_string()),
                        name: Some("AGENTS.md".to_string()),
                        ..Default::default()
                    },
                ],
                loaded_file: Some(AgentConfigFileContent {
                    root: "agentflow".to_string(),
                    path: "INSTRUCTIONS.md".to_string(),
                    exists: true,
                    content: "# 공통 지침\n\n- 긴 규칙 설명 텍스트가 에디터 우측에서 잘리거나 가로 스크롤이 망가지지 않는지 확인합니다: agent_config_layout_audit_long_line_verification_0123456789\n- 두 번째 규칙\n- 세 번째 규칙".to_string(),
                    sha256: "abc12345".to_string(),
                    ..Default::default()
                }),
                mcp_servers: vec![
                    AgentMcpServerItem {
                        name: "filesystem-local".to_string(),
                        provider: "claude".to_string(),
                        scope: "user".to_string(),
                        transport: "stdio".to_string(),
                        command: "npx".to_string(),
                        args: vec![
                            "-y".to_string(),
                            "@modelcontextprotocol/server-filesystem".to_string(),
                            "/tmp".to_string(),
                        ],
                        url: String::new(),
                        enabled: true,
                        file: ".mcp.json".to_string(),
                        raw: serde_json::json!({}),
                    },
                    AgentMcpServerItem {
                        name: "docs-remote".to_string(),
                        provider: "codex".to_string(),
                        scope: "project".to_string(),
                        transport: "http".to_string(),
                        command: String::new(),
                        args: Vec::new(),
                        url: "https://mcp.localhost/docs/sse".to_string(),
                        enabled: false,
                        file: "agent-config-mcp.json".to_string(),
                        raw: serde_json::json!({}),
                    },
                ],
                hooks: vec![AgentHookItem {
                    provider: "claude".to_string(),
                    scope: "project".to_string(),
                    event: "PreToolUse".to_string(),
                    matcher: Some("Bash|Edit|Write".to_string()),
                    command: Some("sh tools/lint-diff.sh --staged".to_string()),
                    handler: None,
                    file: Some(".claude/settings.json".to_string()),
                    enabled: Some(true),
                }],
                skills: vec![AgentSkillItem {
                    name: "write-for-work".to_string(),
                    provider: "claude".to_string(),
                    enabled: Some(true),
                    visibility: Some("켜짐".to_string()),
                    path: Some("skills/write-for-work/SKILL.md".to_string()),
                }],
                loaded_session: Some(LoadedSessionAgentConfig {
                    session_id: "sess-aabb0cd4cc".to_string(),
                    provider: "claude".to_string(),
                    mcp_servers: serde_json::json!([
                        {
                            "name": "filesystem-local",
                            "transport": "stdio",
                            "command": "npx",
                            "args": ["-y", "@modelcontextprotocol/server-filesystem"],
                            "enabled": true
                        }
                    ]),
                    files: vec![
                        serde_json::json!({
                            "root": "agentflow",
                            "path": "INSTRUCTIONS.md",
                            "role": "primary",
                            "scope": "user",
                            "provider": "all",
                            "exists": true
                        }),
                        serde_json::json!({
                            "root": "claude",
                            "path": "CLAUDE.md",
                            "role": "legacy",
                            "scope": "user",
                            "provider": "claude",
                            "exists": true
                        }),
                    ],
                    hooks: vec![serde_json::json!({
                        "event": "PreToolUse",
                        "matcher": "Bash|Edit",
                        "provider": "claude",
                        "scope": "project",
                        "command": "sh tools/lint-diff.sh --staged",
                        "enabled": true
                    })],
                    skills: vec![serde_json::json!({
                        "name": "write-for-work",
                        "provider": "claude",
                        "visibility": "켜짐",
                        "scope": "project",
                        "path": "skills/write-for-work/SKILL.md",
                        "enabled": true
                    })],
                }),
            },
            cx,
        );
        p
    });

    for tab in AgentConfigTab::ALL {
        let probe: AgentConfigLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        pane.update(cx, |p, cx| {
            p.theme_mode = theme;
            p.active_tab = tab;
            p.layout_probe = Some(Rc::clone(&probe));
            cx.notify();
        });

        let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let outer_cap = Rc::clone(&outer_slot);
        window.resize(size(px(win_w), px(win_h)));
        for _ in 0..2 {
            probe.borrow_mut().clear();
            let cap = Rc::clone(&outer_cap);
            let main_mount = div()
                .w(px(pane_w))
                .h(px(pane_h))
                .flex()
                .flex_row()
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .overflow_hidden()
                        .on_children_prepainted(move |children, _, _| {
                            if let Some(first) = children.first().copied() {
                                *cap.borrow_mut() = Some(first);
                            }
                        })
                        .child(pane.clone()),
                );
            prepaint_sized(main_mount.into_any_element(), pane_w, pane_h, window, cx);
        }

        let outer = outer_slot.borrow().unwrap_or_default();
        let probed = probe.borrow().clone();
        pane.update(cx, |p, _| {
            p.layout_probe = None;
        });

        let scope = format!("agent_config[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if probed.is_empty() {
            failures.push(format!("{scope}: layout probe recorded zero children"));
            continue;
        }
        let hdr_root = require_probed_tag(&scope, &probed, "body-root[0]", failures);
        let tab_root = require_probed_tag(&scope, &probed, "body-root[1]", failures);
        let body_tab = require_probed_tag(&scope, &probed, "body-root[2]", failures);
        let hdr_title = require_probed_tag(&scope, &probed, "body-header[0]", failures);
        let hdr_actions = require_probed_tag(&scope, &probed, "body-header[1]", failures);
        let _ = require_probed_tag(&scope, &probed, "body-header-actions[0]", failures);
        let scope_chip = require_probed_tag(&scope, &probed, "body-header-actions[1]", failures);
        let _ = require_probed_tag(&scope, &probed, "tab-strip[0]", failures);
        if let (
            Some(hdr_root),
            Some(tab_root),
            Some(body_tab),
            Some(hdr_title),
            Some(hdr_actions),
        ) = (hdr_root, tab_root, body_tab, hdr_title, hdr_actions)
        {
            let scope_w = scope_chip.map(|b| px_f(b.size.width)).unwrap_or(0.0);
            let scope_h = scope_chip.map(|b| px_f(b.size.height)).unwrap_or(0.0);
            println!(
                "[{scope}] outer=({:.1}x{:.1}) hdr_box=({:.1}x{:.1} b={:.1}) hdr_title_b={:.1} hdr_acts_b={:.1} scope=({:.1}x{:.1}) tabs_y={:.1} tab_body_y={:.1}",
                px_f(outer.size.width),
                px_f(outer.size.height),
                px_f(hdr_root.size.width),
                px_f(hdr_root.size.height),
                bottom_of(hdr_root),
                bottom_of(hdr_title),
                bottom_of(hdr_actions),
                scope_w,
                scope_h,
                px_f(tab_root.origin.y),
                px_f(body_tab.origin.y),
            );
            if bottom_of(hdr_title) > px_f(tab_root.origin.y) + EPS
                || bottom_of(hdr_actions) > px_f(tab_root.origin.y) + EPS
            {
                failures.push(format!(
                    "{scope}: header content overflows into tab_strip (title_b={:.1}, acts_b={:.1} > tabs_top={:.1})",
                    bottom_of(hdr_title),
                    bottom_of(hdr_actions),
                    px_f(tab_root.origin.y)
                ));
            }
            if bottom_of(tab_root) > px_f(body_tab.origin.y) + EPS {
                failures.push(format!(
                    "{scope}: tab_strip bottom {:.1} overlaps tab_body top {:.1}",
                    bottom_of(tab_root),
                    px_f(body_tab.origin.y)
                ));
            }
        }
        if tab == AgentConfigTab::Loaded {
            let p0 = require_probed_tag(&scope, &probed, "loaded-pills[0]", failures);
            let s1 = require_probed_tag(&scope, &probed, "loaded-summary-hdr[1]", failures);
            let s2 = require_probed_tag(&scope, &probed, "loaded-summary-hdr[2]", failures);
            let m0 = require_probed_tag(&scope, &probed, "loaded-mcp-hdr[0]", failures);
            if let (Some(p0), Some(s1), Some(s2), Some(m0)) = (p0, s1, s2, m0) {
                println!(
                    "  [{scope} chips] pill0=({:.1}x{:.1}) provider=({:.1}x{:.1}) counts=({:.1}x{:.1}) mcp0=({:.1}x{:.1})",
                    px_f(p0.size.width),
                    px_f(p0.size.height),
                    px_f(s1.size.width),
                    px_f(s1.size.height),
                    px_f(s2.size.width),
                    px_f(s2.size.height),
                    px_f(m0.size.width),
                    px_f(m0.size.height),
                );
            }
        } else if tab == AgentConfigTab::Files {
            let notice_box = require_probed_tag(&scope, &probed, "files-tab[0]", failures);
            let split_box = require_probed_tag(&scope, &probed, "files-tab[1]", failures);
            let notice_icon =
                require_probed_tag(&scope, &probed, "files-cli-sync-notice[0]", failures);
            let notice_text =
                require_probed_tag(&scope, &probed, "files-cli-sync-notice[1]", failures);
            let _ = require_probed_tag(&scope, &probed, "files-list-col[0]", failures);
            let _ = require_probed_tag(&scope, &probed, "files-toolbar[0]", failures);
            let _ = require_probed_tag(&scope, &probed, "files-toolbar-left[0]", failures);
            let _ = require_probed_tag(&scope, &probed, "files-toolbar-actions[0]", failures);
            if let (Some(banner), Some(split), Some(icon), Some(text)) =
                (notice_box, split_box, notice_icon, notice_text)
            {
                let top_pad = px_f(text.origin.y) - px_f(banner.origin.y);
                let bottom_pad = bottom_of(banner) - bottom_of(text);
                println!(
                    "  [{scope} notice] banner=({:.1},{:.1} {:.1}x{:.1}) icon=({:.1}x{:.1}) text=({:.1},{:.1} {:.1}x{:.1}) pad=({:.1}/{:.1}) split_y={:.1}",
                    px_f(banner.origin.x),
                    px_f(banner.origin.y),
                    px_f(banner.size.width),
                    px_f(banner.size.height),
                    px_f(icon.size.width),
                    px_f(icon.size.height),
                    px_f(text.origin.x),
                    px_f(text.origin.y),
                    px_f(text.size.width),
                    px_f(text.size.height),
                    top_pad,
                    bottom_pad,
                    px_f(split.origin.y),
                );
                if px_f(banner.size.width) < 300.0 || px_f(banner.size.height) < 24.0 {
                    failures.push(format!(
                        "{scope}: files-cli-sync-notice banner collapsed ({:.1}x{:.1})",
                        px_f(banner.size.width),
                        px_f(banner.size.height),
                    ));
                }
                if px_f(text.size.width) < 200.0 {
                    failures.push(format!(
                        "{scope}: files-cli-sync-notice text squeezed to w={:.1} (<200.0)",
                        px_f(text.size.width),
                    ));
                }
                if (top_pad - bottom_pad).abs() > EPS {
                    failures.push(format!(
                        "{scope}: files-cli-sync-notice asymmetric vertical padding top={top_pad:.1} bottom={bottom_pad:.1}"
                    ));
                }
                if bottom_of(banner) > px_f(split.origin.y) + EPS {
                    failures.push(format!(
                        "{scope}: files-cli-sync-notice bottom {:.1} overlaps files-split top {:.1}",
                        bottom_of(banner),
                        px_f(split.origin.y),
                    ));
                }
            }
        } else if tab == AgentConfigTab::Mcp {
            let hdr_box = require_probed_tag(&scope, &probed, "mcp-tab[0]", failures);
            let banner_box = require_probed_tag(&scope, &probed, "mcp-tab[1]", failures);
            let first_card = require_probed_tag(&scope, &probed, "mcp-tab[2]", failures);
            let banner_icon =
                require_probed_tag(&scope, &probed, "mcp-isolation-banner[0]", failures);
            let banner_text =
                require_probed_tag(&scope, &probed, "mcp-isolation-banner[1]", failures);
            if let (Some(hdr), Some(banner), Some(card), Some(icon), Some(text)) =
                (hdr_box, banner_box, first_card, banner_icon, banner_text)
            {
                let top_pad = px_f(text.origin.y) - px_f(banner.origin.y);
                let bottom_pad = bottom_of(banner) - bottom_of(text);
                println!(
                    "  [{scope} notice] banner=({:.1},{:.1} {:.1}x{:.1}) icon=({:.1}x{:.1}) text=({:.1},{:.1} {:.1}x{:.1}) pad=({:.1}/{:.1}) hdr_b={:.1} card0_y={:.1}",
                    px_f(banner.origin.x),
                    px_f(banner.origin.y),
                    px_f(banner.size.width),
                    px_f(banner.size.height),
                    px_f(icon.size.width),
                    px_f(icon.size.height),
                    px_f(text.origin.x),
                    px_f(text.origin.y),
                    px_f(text.size.width),
                    px_f(text.size.height),
                    top_pad,
                    bottom_pad,
                    bottom_of(hdr),
                    px_f(card.origin.y),
                );
                if px_f(banner.size.width) < 300.0 || px_f(banner.size.height) < 24.0 {
                    failures.push(format!(
                        "{scope}: mcp-isolation-banner collapsed ({:.1}x{:.1})",
                        px_f(banner.size.width),
                        px_f(banner.size.height),
                    ));
                }
                if px_f(text.size.width) < 200.0 {
                    failures.push(format!(
                        "{scope}: mcp-isolation-banner text squeezed to w={:.1} (<200.0)",
                        px_f(text.size.width),
                    ));
                }
                if (top_pad - bottom_pad).abs() > EPS {
                    failures.push(format!(
                        "{scope}: mcp-isolation-banner asymmetric vertical padding top={top_pad:.1} bottom={bottom_pad:.1}"
                    ));
                }
                if bottom_of(hdr) > px_f(banner.origin.y) + EPS {
                    failures.push(format!(
                        "{scope}: mcp-hdr bottom {:.1} overlaps mcp-isolation-banner top {:.1}",
                        bottom_of(hdr),
                        px_f(banner.origin.y),
                    ));
                }
                if bottom_of(banner) > px_f(card.origin.y) + EPS {
                    failures.push(format!(
                        "{scope}: mcp-isolation-banner bottom {:.1} overlaps first mcp-card top {:.1}",
                        bottom_of(banner),
                        px_f(card.origin.y),
                    ));
                }
            }
        }

        if px_f(outer.size.width) < pane_w - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "{scope}: outer pane collapsed to {:.1}x{:.1} (expected {pane_w:.1}x{pane_h:.1})",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }

        let mut grouped: BTreeMap<String, Vec<(String, Bounds<Pixels>)>> = BTreeMap::new();
        for (tag, b) in &probed {
            let w = px_f(b.size.width);
            let h = px_f(b.size.height);
            if w <= 0.0 || h <= 0.0 {
                failures.push(format!("{scope}: zero-size {tag} ({w:.1}x{h:.1})"));
            }
            check_no_vertical_crush(&format!("{scope}:{tag}"), *b, failures);
            if tag.starts_with("tab-strip[") {
                check_single_line_control_not_wrapped(
                    &format!("{scope}:{tag}"),
                    *b,
                    UNDERLINE_TAB_SINGLE_LINE_MAX_H_PX,
                    failures,
                );
            } else if tag.starts_with("loaded-pills[")
                || tag.starts_with("loaded-extra-chips[")
                || tag.starts_with("body-header-actions[")
                || tag.starts_with("skills-legend[")
                || tag.starts_with("files-toolbar-actions[")
                || (tag.starts_with("loaded-summary-hdr[") && !tag.ends_with("[0]"))
                || (tag.starts_with("mcp-card-hdr[") && !tag.ends_with("[0]"))
                || (tag.starts_with("hooks-card-hdr[") && !tag.ends_with("[0]"))
                || (tag.starts_with("skills-card-hdr[") && !tag.ends_with("[0]"))
            {
                check_chip_or_pill_not_crushed(&format!("{scope}:{tag}"), *b, failures);
            }
            if right_of(*b) > right_of(outer) + EPS || px_f(b.origin.x) < px_f(outer.origin.x) - EPS
            {
                failures.push(format!(
                    "{scope}: {tag} horizontal overflow [{:.1}..{:.1}] outside [{:.1}..{:.1}]",
                    px_f(b.origin.x),
                    right_of(*b),
                    px_f(outer.origin.x),
                    right_of(outer)
                ));
            }
            if let Some(prefix) = tag.split('[').next() {
                grouped
                    .entry(prefix.to_string())
                    .or_default()
                    .push((tag.clone(), *b));
            }
        }

        for (group, items) in &grouped {
            if matches!(
                group.as_str(),
                "body-root"
                    | "body-header"
                    | "body-header-actions"
                    | "tab-strip"
                    | "files-tab"
                    | "files-cli-sync-notice"
                    | "files-list-col"
                    | "files-list-hdr"
                    | "files-split"
                    | "files-toolbar"
                    | "files-toolbar-left"
                    | "files-toolbar-actions"
                    | "mcp-tab"
                    | "mcp-isolation-banner"
                    | "loaded-pills"
                    | "loaded-summary-hdr"
            ) {
                check_siblings_no_overlap(&format!("{scope}:{group}"), items, failures);
            }
        }
    }

    let legacy_probe: AgentConfigLayoutProbe = Rc::new(RefCell::new(Vec::new()));
    pane.update(cx, |p, cx| {
        p.theme_mode = theme;
        p.active_tab = AgentConfigTab::Files;
        p.selected_file = Some(("claude".to_string(), "CLAUDE.md".to_string()));
        p.layout_probe = Some(Rc::clone(&legacy_probe));
        cx.notify();
    });
    let (legacy_outer, legacy_probed) =
        prepaint_entity_with_probe(pane.clone(), &legacy_probe, pane_w, pane_h, window, cx);
    pane.update(cx, |p, _| {
        p.layout_probe = None;
    });
    let legacy_scope = format!("agent_config[Files:legacy_preview] {win_w}x{win_h} ({theme:?})");
    audit_probed_children(
        &legacy_scope,
        legacy_outer,
        &legacy_probed,
        &[
            "body-root[0]",
            "body-root[1]",
            "body-root[2]",
            "files-tab[0]",
            "files-tab[1]",
            "files-cli-sync-notice[0]",
            "files-cli-sync-notice[1]",
            "files-toolbar[0]",
            "files-toolbar-left[0]",
            "files-toolbar-actions[0]",
        ],
        &["body-header-actions[", "files-toolbar-actions["],
        &[],
        failures,
    );
    if legacy_probed
        .iter()
        .any(|(t, _)| t == "files-toolbar-actions[1]")
    {
        failures.push(format!(
            "{legacy_scope}: legacy CLI file preview exposed extra write/delete toolbar buttons"
        ));
    }

    let confirm_probe: AgentConfigLayoutProbe = Rc::new(RefCell::new(Vec::new()));
    pane.update(cx, |p, cx| {
        p.theme_mode = theme;
        p.active_tab = AgentConfigTab::Files;
        p.pending_cli_sync_confirm = true;
        p.layout_probe = Some(Rc::clone(&confirm_probe));
        cx.notify();
    });
    let (confirm_outer, confirm_probed) =
        prepaint_entity_with_probe(pane.clone(), &confirm_probe, pane_w, pane_h, window, cx);
    pane.update(cx, |p, _| {
        p.pending_cli_sync_confirm = false;
        p.layout_probe = None;
    });
    let confirm_scope = format!("agent_config[Files:cli_sync_confirm] {win_w}x{win_h} ({theme:?})");
    audit_probed_children(
        &confirm_scope,
        confirm_outer,
        &confirm_probed,
        &[
            "body-root[0]",
            "body-root[1]",
            "body-root[2]",
            "body-root[3]",
            "cli-sync-confirm-banner[0]",
            "cli-sync-confirm-banner[1]",
            "cli-sync-confirm-copy[0]",
            "cli-sync-confirm-copy[1]",
            "cli-sync-confirm-actions[0]",
            "cli-sync-confirm-actions[1]",
        ],
        &["body-header-actions[", "cli-sync-confirm-actions["],
        &[],
        failures,
    );
    let tab_strip_box =
        require_probed_tag(&confirm_scope, &confirm_probed, "body-root[1]", failures);
    let confirm_banner =
        require_probed_tag(&confirm_scope, &confirm_probed, "body-root[2]", failures);
    let confirm_body =
        require_probed_tag(&confirm_scope, &confirm_probed, "body-root[3]", failures);
    let copy_col = require_probed_tag(
        &confirm_scope,
        &confirm_probed,
        "cli-sync-confirm-banner[0]",
        failures,
    );
    let actions_row = require_probed_tag(
        &confirm_scope,
        &confirm_probed,
        "cli-sync-confirm-banner[1]",
        failures,
    );
    let line1 = require_probed_tag(
        &confirm_scope,
        &confirm_probed,
        "cli-sync-confirm-copy[0]",
        failures,
    );
    let line2 = require_probed_tag(
        &confirm_scope,
        &confirm_probed,
        "cli-sync-confirm-copy[1]",
        failures,
    );
    if let (
        Some(tab_strip_box),
        Some(banner),
        Some(body_box),
        Some(copy_col),
        Some(actions_row),
        Some(line1),
        Some(line2),
    ) = (
        tab_strip_box,
        confirm_banner,
        confirm_body,
        copy_col,
        actions_row,
        line1,
        line2,
    ) {
        let content_top = px_f(copy_col.origin.y).min(px_f(actions_row.origin.y));
        let content_bottom = bottom_of(copy_col).max(bottom_of(actions_row));
        let top_pad = content_top - px_f(banner.origin.y);
        let bottom_pad = bottom_of(banner) - content_bottom;
        println!(
            "  [{confirm_scope} confirm-banner] banner=({:.1},{:.1} {:.1}x{:.1}) copy=({:.1}x{:.1}) line1=({:.1}x{:.1}) line2=({:.1}x{:.1}) actions=({:.1}x{:.1}) pad=({:.1}/{:.1}) tabs_b={:.1} body_y={:.1}",
            px_f(banner.origin.x),
            px_f(banner.origin.y),
            px_f(banner.size.width),
            px_f(banner.size.height),
            px_f(copy_col.size.width),
            px_f(copy_col.size.height),
            px_f(line1.size.width),
            px_f(line1.size.height),
            px_f(line2.size.width),
            px_f(line2.size.height),
            px_f(actions_row.size.width),
            px_f(actions_row.size.height),
            top_pad,
            bottom_pad,
            bottom_of(tab_strip_box),
            px_f(body_box.origin.y),
        );
        if px_f(banner.size.width) < 300.0 || px_f(banner.size.height) < 40.0 {
            failures.push(format!(
                "{confirm_scope}: cli-sync-confirm-banner collapsed ({:.1}x{:.1})",
                px_f(banner.size.width),
                px_f(banner.size.height),
            ));
        }
        if px_f(line1.size.width) < 200.0 || px_f(line2.size.width) < 200.0 {
            failures.push(format!(
                "{confirm_scope}: cli-sync-confirm-banner copy squeezed (line1={:.1}, line2={:.1})",
                px_f(line1.size.width),
                px_f(line2.size.width),
            ));
        }
        if bottom_of(line1) > px_f(line2.origin.y) + EPS {
            failures.push(format!(
                "{confirm_scope}: cli-sync-confirm-banner line1 bottom {:.1} overlaps line2 top {:.1}",
                bottom_of(line1),
                px_f(line2.origin.y),
            ));
        }
        if (top_pad - bottom_pad).abs() > EPS {
            failures.push(format!(
                "{confirm_scope}: cli-sync-confirm-banner asymmetric vertical padding top={top_pad:.1} bottom={bottom_pad:.1}"
            ));
        }
        if bottom_of(tab_strip_box) > px_f(banner.origin.y) + EPS {
            failures.push(format!(
                "{confirm_scope}: tab-strip bottom {:.1} overlaps cli-sync-confirm-banner top {:.1}",
                bottom_of(tab_strip_box),
                px_f(banner.origin.y),
            ));
        }
        if bottom_of(banner) > px_f(body_box.origin.y) + EPS {
            failures.push(format!(
                "{confirm_scope}: cli-sync-confirm-banner bottom {:.1} overlaps tab body top {:.1}",
                bottom_of(banner),
                px_f(body_box.origin.y),
            ));
        }
    }
}

fn measure_connections_pane(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    use desk_protocol::{
        ConnectorGateState, ConnectorTransportMode, ExternalConnectorKind, ExternalConnectorState,
        ExternalConnectorStatus, McpConnectorSummary, UnifiedConnectorsResponse,
    };

    let pane_w = win_w - SIDEBAR_W;
    let pane_h = win_h - CHROME_H;

    let pane = cx.new(|cx| {
        let mut p = ConnectionsPane::new(
            cx,
            ConnectionsPaneCallbacks {
                on_refresh: Arc::new(|| {}),
                on_open_wizard: Arc::new(|_| {}),
                on_open_mobile_pairing: Arc::new(|| {}),
                on_test_connector: Arc::new(|_| {}),
                on_sync_connector: Arc::new(|_| {}),
                on_delete_connector: Arc::new(|_| {}),
            },
        );
        p.theme_mode = theme;
        p.apply_response(
            UnifiedConnectorsResponse {
                connectors: vec![
                    ExternalConnectorStatus {
                        id: "conn-slack-1".to_string(),
                        kind: ExternalConnectorKind::Slack,
                        label: "엔지니어링 알림 워크스페이스 슬랙 채널".to_string(),
                        transport_mode: ConnectorTransportMode::Socket,
                        state: ExternalConnectorState::Connected,
                        has_credentials: true,
                        credential_fingerprint: Some("abcd1234".to_string()),
                        account_label: Some("workspace-ops".to_string()),
                        scopes: vec!["chat:write".to_string()],
                        allowlist: Default::default(),
                        auto_receive: None,
                        polling_active: None,
                        bound_bot_count: 1,
                        last_inbound_at: None,
                        last_outbound_at: None,
                        last_error: None,
                        updated_at: String::new(),
                    },
                    ExternalConnectorStatus {
                        id: "conn-gmail-1".to_string(),
                        kind: ExternalConnectorKind::Gmail,
                        label: "팀 리포트 발송용 Gmail 계정".to_string(),
                        transport_mode: ConnectorTransportMode::Socket,
                        state: ExternalConnectorState::Error,
                        has_credentials: false,
                        credential_fingerprint: None,
                        account_label: Some("ops@example.com".to_string()),
                        scopes: Vec::new(),
                        allowlist: Default::default(),
                        auto_receive: None,
                        polling_active: None,
                        bound_bot_count: 0,
                        last_inbound_at: None,
                        last_outbound_at: None,
                        last_error: Some("토큰 만료로 재연결이 필요합니다.".to_string()),
                        updated_at: String::new(),
                    },
                ],
                mcp_connectors: vec![McpConnectorSummary {
                    bot_id: "bot-deep-drill".to_string(),
                    connector_id: "github-readonly".to_string(),
                    has_vault_ref: true,
                    verified_read_only: true,
                }],
                gate: ConnectorGateState::default(),
                oauth_configured_providers: vec!["gmail".to_string()],
            },
            cx,
        );
        p
    });

    for tab in ConnectionsTab::ALL {
        let probe: AgentConfigLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        pane.update(cx, |p, cx| {
            p.theme_mode = theme;
            p.active_tab = tab;
            p.layout_probe = Some(Rc::clone(&probe));
            cx.notify();
        });

        let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        window.resize(size(px(win_w), px(win_h)));
        for _ in 0..2 {
            probe.borrow_mut().clear();
            let cap = Rc::clone(&outer_slot);
            let wrapper = div()
                .w(px(pane_w))
                .h(px(pane_h))
                .on_children_prepainted(move |children, _, _| {
                    if let Some(first) = children.first().copied() {
                        *cap.borrow_mut() = Some(first);
                    }
                })
                .child(pane.clone());
            prepaint_sized(wrapper.into_any_element(), pane_w, pane_h, window, cx);
        }
        let outer = outer_slot.borrow().unwrap_or_default();
        let probed = probe.borrow().clone();
        pane.update(cx, |p, _| {
            p.layout_probe = None;
        });

        let scope = format!("connections[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if probed.is_empty() {
            failures.push(format!("{scope}: layout probe recorded zero children"));
            continue;
        }
        let conn_hdr_box =
            require_probed_tag(&scope, &probed, "connections-body-root[0]", failures);
        let conn_tabs_box =
            require_probed_tag(&scope, &probed, "connections-body-root[1]", failures);
        let conn_hdr0 = require_probed_tag(&scope, &probed, "connections-header[0]", failures);
        let conn_hdr1 = require_probed_tag(&scope, &probed, "connections-header[1]", failures);
        let _ = require_probed_tag(&scope, &probed, "connections-header-actions[0]", failures);
        let _ = require_probed_tag(&scope, &probed, "connections-tabs[0]", failures);
        if let (Some(conn_hdr_box), Some(conn_tabs_box), Some(conn_hdr0), Some(conn_hdr1)) =
            (conn_hdr_box, conn_tabs_box, conn_hdr0, conn_hdr1)
        {
            if bottom_of(conn_hdr0) > px_f(conn_tabs_box.origin.y) + EPS
                || bottom_of(conn_hdr1) > px_f(conn_tabs_box.origin.y) + EPS
            {
                failures.push(format!(
                    "{scope}: header content overflows into tabs (hdr0_b={:.1}, hdr1_b={:.1} > tabs_y={:.1}, hdr_box_b={:.1})",
                    bottom_of(conn_hdr0),
                    bottom_of(conn_hdr1),
                    px_f(conn_tabs_box.origin.y),
                    bottom_of(conn_hdr_box),
                ));
            }
            println!(
                "[{scope}] outer=({:.1}x{:.1}) hdr_box=({:.1}x{:.1} b={:.1}) hdr0_b={:.1} tabs_y={:.1}",
                px_f(outer.size.width),
                px_f(outer.size.height),
                px_f(conn_hdr_box.size.width),
                px_f(conn_hdr_box.size.height),
                bottom_of(conn_hdr_box),
                bottom_of(conn_hdr0),
                px_f(conn_tabs_box.origin.y),
            );
        }
        if px_f(outer.size.width) < pane_w - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "{scope}: outer collapsed to {:.1}x{:.1}",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }
        let mut grouped: BTreeMap<String, Vec<(String, Bounds<Pixels>)>> = BTreeMap::new();
        for (tag, b) in &probed {
            let w = px_f(b.size.width);
            let h = px_f(b.size.height);
            if w <= 0.0 || h <= 0.0 {
                failures.push(format!("{scope}: zero-size {tag} ({w:.1}x{h:.1})"));
            }
            check_no_vertical_crush(&format!("{scope}:{tag}"), *b, failures);
            if tag == "connections-header-actions[2]" {
                check_single_line_control_not_wrapped(
                    &format!("{scope}:{tag}"),
                    *b,
                    CTA_SINGLE_LINE_MAX_H_PX,
                    failures,
                );
            } else if tag.starts_with("connections-tabs[") {
                check_single_line_control_not_wrapped(
                    &format!("{scope}:{tag}"),
                    *b,
                    UNDERLINE_TAB_SINGLE_LINE_MAX_H_PX,
                    failures,
                );
            } else if tag.starts_with("connections-header-actions[") {
                check_chip_or_pill_not_crushed(&format!("{scope}:{tag}"), *b, failures);
            }
            if right_of(*b) > right_of(outer) + EPS || px_f(b.origin.x) < px_f(outer.origin.x) - EPS
            {
                failures.push(format!(
                    "{scope}: {tag} overflow [{:.1}..{:.1}] outside [{:.1}..{:.1}]",
                    px_f(b.origin.x),
                    right_of(*b),
                    px_f(outer.origin.x),
                    right_of(outer)
                ));
            }
            if let Some(prefix) = tag.split('[').next() {
                grouped
                    .entry(prefix.to_string())
                    .or_default()
                    .push((tag.clone(), *b));
            }
        }
        for (group, items) in &grouped {
            check_siblings_no_overlap(&format!("{scope}:{group}"), items, failures);
        }
    }
}

fn measure_settings_all_tabs(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let container_w = (win_w - SIDEBAR_W).max(360.0);
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(cx, factory_stop.clone(), SettingsPaneCallbacks::default());
        p.theme_mode = theme;
        p
    });

    for tab in SettingsTab::ALL {
        let probe_slot: SettingsLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        let root_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let root_cap = Rc::clone(&root_slot);

        pane.update(cx, |p, cx| {
            p.theme_mode = theme;
            p.active_tab = tab;
            p.layout_probe = Some(Rc::clone(&probe_slot));
            cx.notify();
        });

        let content = pane.update(cx, |p, cx| {
            p.render_pane_content(ThemePalette::for_mode(theme), true, true, cx)
        });
        let measured = div().w_full().max_w(px(760.0)).child(content);
        let wrapper = div()
            .w(px(container_w))
            .px(px(24.0))
            .py(px(24.0))
            .flex()
            .justify_center()
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    *root_cap.borrow_mut() = Some(first);
                }
            })
            .child(measured);

        prepaint_sized(wrapper.into_any_element(), container_w, win_h, window, cx);
        pane.update(cx, |p, _| {
            p.layout_probe = None;
        });

        let root_bounds = root_slot.borrow().unwrap_or_default();
        let probed = probe_slot.borrow().clone();
        let scope = format!("settings[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if px_f(root_bounds.size.width) <= 0.0 || px_f(root_bounds.size.height) <= 0.0 {
            failures.push(format!(
                "{scope}: zero-sized root ({:.1}x{:.1})",
                px_f(root_bounds.size.width),
                px_f(root_bounds.size.height)
            ));
        }
        audit_probed_children(
            &scope,
            root_bounds,
            &probed,
            &[
                "settings-tabs[0]",
                "settings-tabs[1]",
                "settings-tabs[2]",
                "settings-tabs[3]",
                "settings-tabs[4]",
                "settings-tabs[5]",
                "settings-body[0]",
            ],
            &["settings-tabs[", "proj-autonomy-pills["],
            &[],
            failures,
        );
    }
}

fn measure_all_secondary_screens(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    use desk_protocol::types::{SessionGitStatusFile, SessionGitStatusResponse};
    use desk_protocol::{
        AutomationRecord, AutomationRunRecord, BotHealthEntryDto, BotHealthStatusDto,
        BotSkillHealthSummaryDto, BotSkillHealthTotalsDto, FactoryItemRecord, FactoryLessonRecord,
        FactoryLoopRecord, FactoryProjectState, FactoryScorecard, GithubIssueRecord,
        GithubPrRecord, HillClimbRoundSummaryDto, HillClimbRunSummaryDto, HillClimbRunsResponseDto,
        IncidentRecordEntry, IncidentSeverityDto, IncidentsStoreResponse, NetworkListeningMode,
        NetworkStatus, OncallReproPlanDto, OncallReproRunsResponseDto, ParsedIncidentSignalsDto,
        ProjectAutomationSettings, ProviderRegistry, ReproApprovalStatusDto,
        ReproEvidenceReceiptDto, ReproSurfaceDto, ScorecardParticipantRow, SetupCheck,
        SetupCheckState, SetupStatusResponse, SkillHealthEntryDto, StudioDeliverableRecord,
        StudioRecipeRecord, StudioRecord, TailscaleStatus, TokenCountsSummary, UsageBucket,
        UsageReportResponse,
    };
    use serde_json::json;

    let pane_w = win_w - SIDEBAR_W;
    let pane_h = win_h - CHROME_H;
    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("rt"),
    );

    let auto_pane = cx.new(|cx| {
        let mut p = AutomationsPane::new(
            cx,
            Arc::clone(&rt),
            AutomationsPaneCallbacks {
                on_open_schedule: Arc::new(|| {}),
                on_open_session: Arc::new(|_| {}),
            },
        );
        p.set_theme(theme, cx);
        p.seed_fixtures(
            vec![AutomationRecord {
                id: "auto-1".to_string(),
                name: "야간 회귀 점검 및 자동화 파이프라인".to_string(),
                description: Some("매일 밤 저장소와 테스트를 확인합니다.".to_string()),
                enabled: true,
                source: "user".to_string(),
                template_id: None,
                trigger: json!({ "type": "cron", "cron": "0 2 * * *" }),
                action: json!({ "type": "prompt", "prompt": "check" }),
                target: json!({ "projectId": "p1" }),
                guards: json!({}),
                work_key: None,
                created_by: None,
                approved_autonomy: None,
                created_at: "2026-12-01T00:00:00Z".to_string(),
                updated_at: "2026-12-01T00:00:00Z".to_string(),
            }],
            vec![AutomationRunRecord {
                id: "run-1".to_string(),
                automation_id: "auto-1".to_string(),
                project_id: Some("p1".to_string()),
                status: "queued".to_string(),
                triggered_by: "manual".to_string(),
                started_by: json!({}),
                purpose: "야간 회귀 테스트".to_string(),
                work_key: "auto-1".to_string(),
                scope: json!({}),
                progress: None,
                skip_reason: None,
                session_id: Some("sess-1".to_string()),
                issue_number: None,
                started_at: "2026-12-01T00:00:00Z".to_string(),
                finished_at: None,
                error: None,
            }],
            Some(ProjectAutomationSettings {
                project_id: "p1".to_string(),
                enabled: true,
            }),
        );
        p
    });
    for tab in AutomationsTab::ALL {
        let probe: ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        auto_pane.update(cx, |p, cx| {
            p.active_tab = tab;
            p.layout_probe = Some(Rc::clone(&probe));
            cx.notify();
        });
        let (outer, probed) =
            prepaint_entity_with_probe(auto_pane.clone(), &probe, pane_w, pane_h, window, cx);
        auto_pane.update(cx, |p, _| {
            p.layout_probe = None;
        });
        let scope = format!("automations[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if px_f(outer.size.width) < pane_w - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "{scope}: collapsed ({:.1}x{:.1})",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }
        let mut req_tags = vec![
            "auto-top-bar[0]",
            "auto-top-bar[1]",
            "auto-top-left[0]",
            "auto-top-left[1]",
            "auto-tabs[0]",
            "auto-top-actions[0]",
        ];
        if tab == AutomationsTab::List {
            req_tags.push("auto-trig-filters[0]");
        } else if tab == AutomationsTab::Runs {
            req_tags.push("auto-run-filters[0]");
        }
        audit_probed_children(
            &scope,
            outer,
            &probed,
            &req_tags,
            &[
                "auto-tabs[",
                "auto-top-actions[",
                "auto-trig-filters[",
                "auto-run-filters[",
            ],
            &[],
            failures,
        );
    }

    let health_pane = cx.new(|cx| {
        let mut p = HealthStudioPane::new(
            theme,
            HealthStudioCallbacks {
                on_refresh: Arc::new(|_, _| {}),
                on_create_repro_plan: Arc::new(|_| {}),
                on_decide_repro_plan: Arc::new(|_, _| {}),
                on_start_hill_climb: Arc::new(|_| {}),
            },
            cx,
        );
        p.set_capabilities(Some(all_available_caps()), cx);
        let req_gen = p.begin_loading(cx);
        p.apply_snapshot(
            req_gen,
            desk_protocol::HealthStudioSnapshot {
                health_summary: Some(BotSkillHealthSummaryDto {
                    schema_version: "bot-skill-health/1".to_string(),
                    generated_at: "2026-12-04T00:00:00Z".to_string(),
                    window_days: 7,
                    bundled_skill_count: 76,
                    summary: BotSkillHealthTotalsDto {
                        window_days: 7,
                        total_bots: 1,
                        healthy_bots: 1,
                        degraded_bots: 0,
                        failing_bots: 0,
                        idle_bots: 0,
                        total_pinned_skills: 2,
                        open_orphaned_messages: 0,
                        overall_cache_hit_ratio: Some(0.62),
                    },
                    bots: vec![BotHealthEntryDto {
                        bot_id: "bot-1".to_string(),
                        slug: "deep-drill".to_string(),
                        display_name: "딥 드릴 전략 리서치 봇".to_string(),
                        state: "active".to_string(),
                        pinned_skill_count: 2,
                        total_assistant_messages: 12,
                        done_count: 11,
                        failed_count: 1,
                        open_count: 0,
                        success_rate: Some(0.916),
                        usage_turns: 12,
                        input_tokens: 15_000,
                        cache_read_tokens: 30_000,
                        cache_write_tokens: 0,
                        cache_hit_ratio: Some(0.62),
                        estimated_cost_usd: 0.42,
                        health_status: BotHealthStatusDto::Healthy,
                    }],
                    skills: vec![
                        SkillHealthEntryDto {
                            skill_id: "tdd".to_string(),
                            pinned_bot_count: 1,
                            bundled_present: true,
                            active_bots: vec!["bot-1".to_string()],
                            healthy_bots: 1,
                            failing_bots: 0,
                            sample_count: None,
                        },
                        SkillHealthEntryDto {
                            skill_id: "measured-skill".to_string(),
                            pinned_bot_count: 1,
                            bundled_present: true,
                            active_bots: vec!["bot-1".to_string()],
                            healthy_bots: 1,
                            failing_bots: 0,
                            sample_count: Some(4),
                        },
                    ],
                }),
                repro_runs: Some(OncallReproRunsResponseDto {
                    schema_version: "oncall-repro/1".to_string(),
                    generated_at: "2026-12-04T00:00:00Z".to_string(),
                    total: 1,
                    awaiting_approval: 1,
                    approved: 0,
                    rejected: 0,
                    runs: vec![OncallReproPlanDto {
                        schema_version: "oncall-repro/1".to_string(),
                        plan_id: "plan-audit-1".to_string(),
                        created_at: "2026-12-04T00:00:00Z".to_string(),
                        updated_at: "2026-12-04T00:00:00Z".to_string(),
                        title: "데스크톱 회귀 점검 재현 계획".to_string(),
                        incident_summary: "칩 줄바꿈 회귀 여부 확인".to_string(),
                        surface: ReproSurfaceDto::Gpui,
                        severity: IncidentSeverityDto::High,
                        baseline_ref: "HEAD~1".to_string(),
                        target_ref: "main".to_string(),
                        affected_route: Some("/bots".to_string()),
                        target_url: None,
                        execution_mode: "read_only_sandbox".to_string(),
                        approval_status: ReproApprovalStatusDto::AwaitingOwnerApproval,
                        decision_actor: None,
                        decision_reason: None,
                        decided_at: None,
                        signals: ParsedIncidentSignalsDto {
                            http_statuses: vec![503],
                            error_classes: Vec::new(),
                            routes: vec!["/bots".to_string()],
                            selectors: Vec::new(),
                            candidate_refs: Vec::new(),
                            feature_map_journeys: Vec::new(),
                        },
                        steps: Vec::new(),
                        evidence_receipt: ReproEvidenceReceiptDto {
                            spec_sha256: "abc123".to_string(),
                            redaction_applied: true,
                            redacted_field_count: 1,
                            paid_llm_calls: 0,
                            auto_mutate: false,
                            not_af_run_done: true,
                            verified_scope: vec!["redaction".to_string()],
                            unverified_scope: vec!["sandbox_run".to_string()],
                        },
                    }],
                }),
                hill_climb_runs: Some(HillClimbRunsResponseDto {
                    schema_version: "hill-climb-summary/1".to_string(),
                    generated_at: "2026-12-04T00:00:00Z".to_string(),
                    hard_max_rounds_cap: 3,
                    offline_layer_zero_default: true,
                    total_runs: 1,
                    passing_runs: 1,
                    escalated_runs: 0,
                    runs: vec![HillClimbRunSummaryDto {
                        run_id: "hc-audit-1".to_string(),
                        skill_id: "write-for-work".to_string(),
                        skill_version: "1.0.0".to_string(),
                        verdict: "PASS".to_string(),
                        baseline_score: 0.72,
                        best_score: 0.86,
                        skill_lift: 0.14,
                        rounds_executed: 2,
                        max_rounds: 3,
                        hard_max_rounds_cap: 3,
                        cumulative_rounds_used: 2,
                        paid_llm_calls: 0,
                        benchmark_sha256: Some("sha256-fixed".to_string()),
                        blind_ab_winner: Some("candidate".to_string()),
                        requires_owner_approval_to_swap_pin: true,
                        updated_at: Some("2026-12-04T00:00:00Z".to_string()),
                        rounds: vec![HillClimbRoundSummaryDto {
                            round_number: 1,
                            candidate_label: "plain-korean-v1".to_string(),
                            incumbent_score: 0.72,
                            candidate_score: 0.86,
                            score_delta: 0.14,
                            accepted: true,
                            reason: "score improved".to_string(),
                            estimated_cost_usd: 0.0,
                        }],
                    }],
                }),
                ..Default::default()
            },
            cx,
        );
        p
    });
    for tab in HealthStudioTab::ALL {
        let probe: ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        health_pane.update(cx, |p, cx| {
            p.set_tab(tab, cx);
            p.layout_probe = Some(Rc::clone(&probe));
            cx.notify();
        });
        let (health_outer, probed) =
            prepaint_entity_with_probe(health_pane.clone(), &probe, pane_w, pane_h, window, cx);
        health_pane.update(cx, |p, _| {
            p.layout_probe = None;
        });
        let scope = format!("health_studio[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if px_f(health_outer.size.width) < pane_w - EPS
            || px_f(health_outer.size.height) < pane_h - EPS
        {
            failures.push(format!(
                "{scope}: collapsed ({:.1}x{:.1})",
                px_f(health_outer.size.width),
                px_f(health_outer.size.height)
            ));
        }
        let mut req_tags = vec![
            "health-header[0]",
            "health-header[1]",
            "health-tabs[0]",
            "health-tabs[1]",
            "health-tabs[2]",
        ];
        match tab {
            HealthStudioTab::BotHealth => {
                req_tags.extend([
                    "health-filter-bar[0]",
                    "health-window-row[0]",
                    "health-status-row[0]",
                ]);
            }
            HealthStudioTab::OncallRepro => {
                req_tags.extend([
                    "health-repro-surfaces[0]",
                    "health-repro-create-actions[0]",
                    "health-repro-create-actions[1]",
                ]);
            }
            HealthStudioTab::HillClimb => {
                req_tags.extend([
                    "health-hill-form-rounds[0]",
                    "health-hill-form-actions[0]",
                    "health-hill-form-actions[1]",
                    "health-hill-stats[0]",
                    "health-hill-card-hdr[0]",
                    "health-hill-card-pills[0]",
                    "health-hill-card-pills[1]",
                ]);
            }
        }
        audit_probed_children(
            &scope,
            health_outer,
            &probed,
            &req_tags,
            &[
                "health-tabs[",
                "health-window-row[",
                "health-status-row[",
                "health-repro-surfaces[",
                "health-hill-form-rounds[",
                "health-hill-card-pills[",
            ],
            &[
                "health-header[1]",
                "health-repro-create-actions[0]",
                "health-hill-form-actions[0]",
            ],
            failures,
        );
        if tab == HealthStudioTab::OncallRepro
            && let Some(cta_b) =
                require_probed_tag(&scope, &probed, "health-repro-create-actions[1]", failures)
        {
            check_single_line_control_not_wrapped(
                &format!("{scope}:health-repro-create-actions[1]"),
                cta_b,
                CTA_SINGLE_LINE_MAX_H_PX,
                failures,
            );
        }
        if tab == HealthStudioTab::HillClimb
            && let Some(cta_b) =
                require_probed_tag(&scope, &probed, "health-hill-form-actions[1]", failures)
        {
            check_single_line_control_not_wrapped(
                &format!("{scope}:health-hill-form-actions[1]"),
                cta_b,
                CTA_SINGLE_LINE_MAX_H_PX,
                failures,
            );
        }
    }

    let palette = ThemePalette::for_mode(theme);
    let report = UsageReportResponse {
        from: "2026-11-20".to_string(),
        to: "2026-12-04".to_string(),
        has_totals: true,
        totals: TokenCountsSummary {
            input_tokens: 120_000,
            output_tokens: 45_000,
            cache_read_tokens: 80_000,
            cache_write_tokens: 10_000,
            reasoning_tokens: 5_000,
            total_tokens: 260_000,
            cost_usd: 8.42,
            turns: 24,
            ..Default::default()
        },
        by_day: vec![UsageBucket {
            key: "2026-12-04".to_string(),
            label: "2026-12-04".to_string(),
            totals: TokenCountsSummary {
                total_tokens: 260_000,
                cost_usd: 8.42,
                turns: 24,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let registry = ProviderRegistry::default();
    let report_projects = vec![ReportProjectOption {
        id: "p-1".to_string(),
        name: "agentflow-desk".to_string(),
    }];
    let report_scroll = gpui::ScrollHandle::new();
    let report_snap = ReportsRenderSnapshot {
        registry: &registry,
        preset: ReportRangePreset::ThirtyDays,
        from_date: "2026-11-20",
        to_date: "2026-12-04",
        dimension: desk_protocol::UsageBreakdownDimension::Provider,
        metric: ReportChartMetric::Cost,
        selected_project_id: None,
        selected_day: None,
        projects: &report_projects,
        report: &report,
        buckets: &report.by_provider,
        af_runs: &[],
        af_tasks: &[],
        af_run_summary: None,
        limits: &[],
        quota_accounts: &[],
        budgets: &[],
        bundled_prices: &[],
        rate_limit_warn_percent: 80,
    };
    let reports_el = render_reports_surface(&report_snap, &report_scroll, None, palette);
    let rep_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let rep_cap = Rc::clone(&rep_slot);
    prepaint_sized(
        div()
            .w(px(pane_w))
            .h(px(pane_h))
            .flex()
            .flex_col()
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    *rep_cap.borrow_mut() = Some(first);
                }
            })
            .child(reports_el)
            .into_any_element(),
        pane_w,
        pane_h,
        window,
        cx,
    );
    let rep_outer = rep_slot.borrow().unwrap_or_default();
    if px_f(rep_outer.size.width) < pane_w - EPS || px_f(rep_outer.size.height) < pane_h - EPS {
        failures.push(format!(
            "reports_pane {win_w}x{win_h} ({theme:?}): collapsed ({:.1}x{:.1})",
            px_f(rep_outer.size.width),
            px_f(rep_outer.size.height)
        ));
    }

    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let fi_pane = cx.new(|cx| {
        let mut p = FactoryIncidentsPane::new(cx, Arc::clone(&rt), factory_stop);
        p.set_theme(theme, cx);
        let mut drafts = BTreeMap::new();
        drafts.insert(
            "inc-1".to_string(),
            IncidentRecordEntry {
                id: "inc-1".to_string(),
                action: "report".to_string(),
                updated_at: "2026-12-04T00:00:00Z".to_string(),
                data: json!({ "summary": "레이아웃 점검 장애 기록" }),
            },
        );
        p.seed_fixtures(
            Some(FactoryProjectState {
                project_id: "p1".to_string(),
                loop_state: Some(FactoryLoopRecord {
                    project_id: "p1".to_string(),
                    state: "running".to_string(),
                    loop_data: json!({ "mode": "software_factory" }),
                    updated_at: "2026-12-04T00:00:00Z".to_string(),
                }),
                items: vec![FactoryItemRecord {
                    id: "item-1".to_string(),
                    stage: "building".to_string(),
                    work_key: "issue:42".to_string(),
                    item: json!({ "title": "GPUI 전수 레이아웃 검증 항목" }),
                    created_at: "2026-12-04T00:00:00Z".to_string(),
                    updated_at: "2026-12-04T00:00:00Z".to_string(),
                }],
                held: Vec::new(),
                digests: Vec::new(),
                lessons: vec![FactoryLessonRecord {
                    id: "l1".to_string(),
                    key: "layout-check".to_string(),
                    lesson: json!({ "summary": "실측 검증 우선" }),
                    last_seen_at: "2026-12-04T00:00:00Z".to_string(),
                }],
                start_throttle: None,
                worker_refusal: None,
                worker: None,
            }),
            Some(FactoryScorecard {
                project_id: "p1".to_string(),
                days: 30,
                since: "2026-11-04T00:00:00Z".to_string(),
                finished: 5,
                merged: 4,
                failed: 1,
                first_pass: 3,
                revise_rounds: 1,
                reverted: 0,
                spot_checked: 2,
                spot_problems: 0,
                cost_usd: 1.2,
                builders: vec![ScorecardParticipantRow {
                    key: "claude".to_string(),
                    finished: 5,
                    merged: 4,
                    failed: 1,
                }],
                reviewers: Vec::new(),
                stage_durations: Vec::new(),
            }),
            "# Goals\n- Keep GPUI layouts crisp",
            Some(IncidentsStoreResponse {
                incidents: Vec::new(),
                drafts,
                publish_supported: false,
            }),
        );
        p
    });
    for tab in FactoryIncidentsTab::ALL {
        let probe: ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        fi_pane.update(cx, |p, cx| {
            p.set_tab(tab, cx);
            p.layout_probe = Some(Rc::clone(&probe));
            cx.notify();
        });
        let (outer, probed) =
            prepaint_entity_with_probe(fi_pane.clone(), &probe, pane_w, pane_h, window, cx);
        fi_pane.update(cx, |p, _| {
            p.layout_probe = None;
        });
        let scope = format!("factory_incidents[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if px_f(outer.size.width) < pane_w - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "{scope}: collapsed ({:.1}x{:.1})",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }
        let mut req_tags = vec![
            "fi-top-bar[0]",
            "fi-top-bar[1]",
            "fi-top-left[0]",
            "fi-top-left[1]",
            "fi-tabs[0]",
            "fi-top-actions[0]",
        ];
        if tab == FactoryIncidentsTab::Factory {
            req_tags.extend(["fi-autonomy-chips[0]", "fi-kpi-strip[0]"]);
        }
        audit_probed_children(
            &scope,
            outer,
            &probed,
            &req_tags,
            &["fi-tabs[", "fi-autonomy-chips["],
            &[],
            failures,
        );
    }

    let st_pane = cx.new(|cx| {
        let mut p = StudiosThinkPane::new(
            cx,
            Arc::clone(&rt),
            StudiosThinkCallbacks {
                on_open_session: Arc::new(|_| {}),
            },
        );
        p.set_theme(theme, cx);
        p.seed_fixtures(
            vec![StudioRecord {
                id: "s1".to_string(),
                name: "제품 리서치 스튜디오".to_string(),
                category: Some("research_ops".to_string()),
                description: None,
                tags: Vec::new(),
                sessions: Vec::new(),
                deliverables: Vec::new(),
                created_at: "2026-12-04T00:00:00Z".to_string(),
                updated_at: "2026-12-04T00:00:00Z".to_string(),
            }],
            vec![StudioDeliverableRecord {
                artifact_id: "a1".to_string(),
                id: "a1".to_string(),
                studio_id: "s1".to_string(),
                title: Some("리서치 요약.md".to_string()),
                filename: Some("summary.md".to_string()),
                kind: Some("deliverable".to_string()),
                sha256: None,
                verification_status: "pending".to_string(),
                sign_off: None,
                created_at: "2026-12-04T00:00:00Z".to_string(),
                updated_at: "2026-12-04T00:00:00Z".to_string(),
            }],
            vec![StudioRecipeRecord {
                recipe_id: "r1".to_string(),
                name: Some("주간 시장 브리프".to_string()),
                title: Some("주간 시장 브리프 레시피".to_string()),
                category: Some("research_ops".to_string()),
                description: None,
                cloned_from: None,
                created_at: "2026-12-04T00:00:00Z".to_string(),
                updated_at: "2026-12-04T00:00:00Z".to_string(),
            }],
            Vec::new(),
        );
        p
    });
    for tab in StudiosThinkTab::ALL {
        let probe: ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        st_pane.update(cx, |p, cx| {
            p.set_tab(tab, cx);
            p.layout_probe = Some(Rc::clone(&probe));
            cx.notify();
        });
        let (outer, probed) =
            prepaint_entity_with_probe(st_pane.clone(), &probe, pane_w, pane_h, window, cx);
        st_pane.update(cx, |p, _| {
            p.layout_probe = None;
        });
        let scope = format!("studios_think[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if px_f(outer.size.width) < pane_w - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "{scope}: collapsed ({:.1}x{:.1})",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }
        let mut req_tags = vec![
            "st-top-bar[0]",
            "st-top-bar[1]",
            "st-top-left[0]",
            "st-top-left[1]",
            "st-tabs[0]",
        ];
        if tab == StudiosThinkTab::Think {
            req_tags.extend(["st-think-modes[0]", "st-think-lenses[0]"]);
        }
        audit_probed_children(
            &scope,
            outer,
            &probed,
            &req_tags,
            &["st-tabs[", "st-think-modes[", "st-think-lenses["],
            &["st-top-bar[1]"],
            failures,
        );
    }

    let wb_pane = cx.new(|cx| {
        let mut p = WorkbenchGitPane::new(cx, Arc::clone(&rt), WorkbenchGitCallbacks::default());
        p.set_theme(theme, cx);
        p.seed_fixtures(
            Some(SessionGitStatusResponse {
                branch: Some("main".to_string()),
                base_branch: Some("main".to_string()),
                ahead: 1,
                behind: 0,
                files: vec![SessionGitStatusFile {
                    path: "crates/desk-gpui/src/agent_config_pane.rs".to_string(),
                    status: "M".to_string(),
                    session_path: None,
                    project_path: None,
                }],
            }),
            vec![GithubIssueRecord {
                project_id: "p1".to_string(),
                number: 101,
                title: "GPUI 전수 레이아웃 검증".to_string(),
                state: "open".to_string(),
                url: "https://github.com/local/p1/issues/101".to_string(),
                labels: json!([]),
                author: Some("namdoo".to_string()),
                body: None,
                comments: 0,
                updated_at: "2026-12-04T00:00:00Z".to_string(),
            }],
            vec![GithubPrRecord {
                id: Some("p1:42".to_string()),
                project_id: "p1".to_string(),
                number: 42,
                title: "Fix GPUI layouts".to_string(),
                state: "open".to_string(),
                url: "https://github.com/local/p1/pull/42".to_string(),
                head_branch: "fix/gpui-layouts".to_string(),
                base_branch: "main".to_string(),
                head_sha: Some("abc123def".to_string()),
                checks: None,
                session_id: Some("sess-1".to_string()),
                author: Some("namdoo".to_string()),
                review_decision: "APPROVED".to_string(),
                mergeable: "MERGEABLE".to_string(),
                updated_at: "2026-12-04T00:00:00Z".to_string(),
            }],
            &["$ cargo test", "ok"],
        );
        p
    });
    for tab in WorkbenchSectionTab::ALL {
        let probe: ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        wb_pane.update(cx, |p, cx| {
            p.set_tab(tab, cx);
            p.layout_probe = Some(Rc::clone(&probe));
            cx.notify();
        });
        let (outer, probed) =
            prepaint_entity_with_probe(wb_pane.clone(), &probe, DIFF_W, pane_h, window, cx);
        wb_pane.update(cx, |p, _| {
            p.layout_probe = None;
        });
        let scope = format!("workbench_git[{tab:?}] {win_w}x{win_h} ({theme:?})");
        if px_f(outer.size.width) < DIFF_W - EPS || px_f(outer.size.height) < pane_h - EPS {
            failures.push(format!(
                "{scope}: collapsed ({:.1}x{:.1})",
                px_f(outer.size.width),
                px_f(outer.size.height)
            ));
        }
        let mut req_tags = vec!["wb-tabs[0]", "wb-tabs[1]"];
        if tab == WorkbenchSectionTab::GitAndGithub {
            req_tags.extend(["wb-git-hdr[0]", "wb-git-hdr[1]"]);
        } else {
            req_tags.extend(["wb-pty-actions[0]", "wb-pty-actions[1]"]);
        }
        audit_probed_children(
            &scope,
            outer,
            &probed,
            &req_tags,
            &["wb-tabs[", "wb-pty-actions["],
            &["wb-git-hdr[1]"],
            failures,
        );
    }

    let setup_probe = new_probe();
    let setup_scroll = gpui::ScrollHandle::new();
    let setup_state = SetupViewState {
        status: Some(SetupStatusResponse {
            checked_at: Some("2026-12-04T02:00:00Z".to_string()),
            setup_completed: false,
            setup: None,
            ready: true,
            checks: vec![SetupCheck {
                id: "claude".to_string(),
                label: "Claude Code".to_string(),
                state: SetupCheckState::Ok,
                installed: true,
                version: Some("2.0.0".to_string()),
                executable_path: Some("/usr/local/bin/claude".to_string()),
                logged_in: Some(true),
                auth_method: Some("subscription".to_string()),
                account: Some("owner@example.com".to_string()),
                login_expires_at: None,
                login_deferred_to_session: false,
                message: "준비됨".to_string(),
                detail: None,
                broken: Vec::new(),
                fix: None,
                duration_ms: 18,
            }],
            warnings: Vec::new(),
        }),
        ..Default::default()
    };
    let setup_el = render_onboarding(
        &setup_state,
        &setup_scroll,
        size(px(pane_w), px(pane_h)),
        palette,
        |_| {},
        Some(Arc::clone(&setup_probe)),
    );
    prepaint_sized(setup_el.into_any_element(), pane_w, pane_h, window, cx);
    let smap = setup_probe.lock().expect("sprobe").clone();
    check_probe_no_vertical_crush(
        &format!("setup_view {win_w}x{win_h} ({theme:?})"),
        &smap,
        failures,
    );

    let pairing_view = cx.new(|cx| {
        let mut v = MobilePairingView::new(
            cx,
            MobilePairingCallbacks {
                on_refresh: Arc::new(|| {}),
                on_issue_mobile_pair: Arc::new(|_| {}),
                on_toggle_tailscale: Arc::new(|_| {}),
                on_issue_tailscale_pair: Arc::new(|_| {}),
                on_revoke_device: Arc::new(|_| {}),
                on_revoke_all_devices: Arc::new(|| {}),
                on_close: Arc::new(|| {}),
            },
        );
        v.theme_mode = theme;
        v.apply_network_state(
            NetworkStatus {
                enabled: true,
                password_set: false,
                password_set_at: None,
                listening: NetworkListeningMode::Loopback,
                port: 4317,
                addresses: Vec::new(),
                candidates: Vec::new(),
                devices: Vec::new(),
                remote: false,
            },
            Some(TailscaleStatus::default()),
            None,
            None,
            cx,
        );
        v
    });
    let pairing_outer = prepaint_entity_in_window(pairing_view, pane_w, pane_h, window, cx);
    if px_f(pairing_outer.size.width) <= 0.0 || px_f(pairing_outer.size.height) <= 0.0 {
        failures.push(format!(
            "mobile_pairing {win_w}x{win_h} ({theme:?}): zero-sized ({:.1}x{:.1})",
            px_f(pairing_outer.size.width),
            px_f(pairing_outer.size.height)
        ));
    }

    measure_main_chip_rows(window, cx, pane_w, palette, theme, failures);
}

fn measure_main_chip_rows(
    window: &mut Window,
    cx: &mut App,
    pane_w: f32,
    palette: &'static ThemePalette,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let custom_ids = [
        "nightly-regression-check",
        "release-gate-verify",
        "mobile-qa-smoke",
        "skill-hill-climb",
    ];
    for width in [pane_w, 280.0f32] {
        let probe: ChildLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let outer_cap = Rc::clone(&outer_slot);
        let mut flow_list = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .child("작업 흐름"),
            );
        for (cidx, id) in custom_ids.iter().enumerate() {
            flow_list = flow_list.child(render_custom_flow_chip(
                ("audit-custom-flow", cidx),
                *id,
                palette,
            ));
        }
        let strip = div()
            .w(px(width))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(probe_div_children(
                Some(&probe),
                "project-tasks-custom-flows",
                flow_list,
            ))
            .child(render_connections_channel_chips(
                palette,
                Some(&probe),
                crate::ui_components::nara::NaraDisplayLang::Ko,
            ));
        let wrapper = div()
            .w(px(width))
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    *outer_cap.borrow_mut() = Some(first);
                }
            })
            .child(strip);
        prepaint_sized(wrapper.into_any_element(), width, 320.0, window, cx);
        let outer = outer_slot.borrow().unwrap_or_default();
        let probed = probe.borrow().clone();
        let scope = format!("main_chip_rows w={width:.0} ({theme:?})");
        audit_probed_children(
            &scope,
            outer,
            &probed,
            &[
                "project-tasks-custom-flows[0]",
                "project-tasks-custom-flows[1]",
                "project-tasks-custom-flows[2]",
                "project-tasks-custom-flows[3]",
                "project-tasks-custom-flows[4]",
                "connections-card-channels[0]",
                "connections-card-channels[1]",
                "connections-card-channels[2]",
                "connections-card-channels[3]",
                "connections-card-channels[4]",
            ],
            &["project-tasks-custom-flows[", "connections-card-channels["],
            &[],
            failures,
        );
    }
}

fn measure_w7c_thread_memory_soak(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let pane = cx.new(|cx| {
        let mut p = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        p.theme_mode = ThemeMode::Dark;
        p.show_header = true;
        p.set_send_connection(1, Arc::from("http://127.0.0.1:0"));
        p
    });

    for idx in 0..120usize {
        let sid = format!("w7c-audit-soak-{idx}");
        pane.update(cx, |p, _| {
            p.begin_session_load(&sid);
            let (_, _, expanded_len, md_entries) = p.offscreen_cache_counts();
            if !p.items.is_empty()
                || !p.work_items.is_empty()
                || expanded_len != 0
                || md_entries != 0
            {
                failures.push(format!(
                    "w7c soak switch {sid} did not clear per-session caches: items={} work={} expanded={expanded_len} md={md_entries}",
                    p.items.len(),
                    p.work_items.len(),
                ));
            }
            let items = (0..4)
                .map(|turn| ThreadItemView {
                    id: format!("{sid}-item-{turn}"),
                    badge: if turn % 2 == 0 {
                        "User".to_string()
                    } else {
                        "Agent".to_string()
                    },
                    role_kind: if turn % 2 == 0 {
                        ThreadRoleKind::User
                    } else {
                        ThreadRoleKind::Assistant
                    },
                    body: format!("Paragraph {idx}/{turn}\n\n```rust\nlet v = {idx};\n```\n"),
                    meta: None,
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                })
                .collect::<Vec<_>>();
            p.set_items(sid.clone(), items);
            p.apply_ordered_work_items(
                sid.clone(),
                Some(idx as u64 + 1),
                Some(idx as u64 + 1),
                vec![SessionWorkItem {
                    id: format!("wi-{idx}"),
                    session_id: sid.clone(),
                    project_id: None,
                    origin_turn_seq: 1,
                    title: format!("Soak item {idx}"),
                    verbatim_constraint: None,
                    status: "in_progress".to_string(),
                    evidence_ref: None,
                    done_report: None,
                    revision: 1,
                    created_at: "2026-12-08T00:00:00Z".to_string(),
                    updated_at: "2026-12-08T00:00:00Z".to_string(),
                }],
            );
            p.composer
                .replace_text_in_range(None, &format!("draft {idx}"));
            let (work_order_len, saved_inputs_len, _, _) = p.offscreen_cache_counts();
            if work_order_len > 64 || saved_inputs_len > 32 {
                failures.push(format!(
                    "w7c soak exceeded caps at {sid}: work_items_order={work_order_len} saved_inputs={saved_inputs_len}",
                ));
            }
        });
        if idx % 20 == 0 || idx == 119 {
            prepaint_entity_in_window(pane.clone(), 1200.0, 760.0, window, cx);
        }
    }

    let (work_order_len, saved_inputs_len, _, _) = pane.read(cx).offscreen_cache_counts();
    if work_order_len != 64 || saved_inputs_len != 32 {
        failures.push(format!(
            "w7c soak unexpected final retained counts: work_items_order={work_order_len} saved_inputs={saved_inputs_len}",
        ));
    }
}

fn measure_nara_question_dock_and_fold(
    window: &mut Window,
    cx: &mut App,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    use crate::ui_components::nara::{
        NaraDesktopFoldState, NaraDesktopTier, NaraFoldTransition, QuestionDockCallbacks,
        QuestionDockDraft, QuestionDockEditLock, QuestionDockOption, QuestionDockPayload,
        QuestionDockPrompt, QuestionDockRenderProps, QuestionDockSource,
        parse_flat_a2ui_express_question, question_dock_well_color, render_question_dock,
        toggle_option,
    };
    let palette = ThemePalette::for_mode(theme);
    match theme {
        ThemeMode::Light => {
            if question_dock_well_color(palette) != palette.bg {
                failures.push("nara qdock light well must use palette.bg".to_string());
            }
        }
        ThemeMode::Dark => {
            if question_dock_well_color(palette) != palette.sunk {
                failures.push("nara qdock dark well must use palette.sunk".to_string());
            }
        }
    }

    let raw_multi = serde_json::json!({
        "version": "1.0",
        "surfaceId": "express-0",
        "catalogId": "agentflow.a2ui.v1",
        "root": "root",
        "components": [
            {"id": "root", "component": "Card", "child": "c1"},
            {"id": "c1", "component": "Column", "children": ["title", "order", "screens", "send"]},
            {"id": "title", "component": "Text", "text": "앱 화면 맞추기", "variant": "h3"},
            {"id": "order", "component": "ChoicePicker", "label": "어느 앱부터 맞출까요?", "options": [
                {"id": "web", "label": "웹", "description": "바로 확인할 수 있어요", "recommended": true},
                {"id": "mac", "label": "Mac"}
            ], "value": {"@path": "/order"}},
            {"id": "screens", "component": "ChoicePicker", "label": "어느 화면을 넣을까요?", "options": [
                {"id": "chat", "label": "대화", "recommended": true},
                {"id": "ask", "label": "확인"}
            ], "value": {"@path": "/screens"}, "variant": "multipleSelection"},
            {"id": "send", "component": "Button", "label": "보내기", "action": {"event": {"name": "choice.submit", "context": {"order": {"@path": "/order"}, "screens": {"@path": "/screens"}}}}}
        ],
        "dataModel": {"order": "", "screens": []}
    });
    let multi = parse_flat_a2ui_express_question(&raw_multi, "m-audit", "b-0", "s-audit")
        .expect("audit multi payload");
    let single = QuestionDockPayload {
        key: crate::ui_components::nara::QuestionDockKey::Respond {
            session_id: "s-audit".to_string(),
            request_id: "req-audit".to_string(),
        },
        source: QuestionDockSource::Respond {
            inbox_id: "inb-audit".to_string(),
            request_id: "req-audit".to_string(),
            item_id: "item-audit".to_string(),
        },
        title: None,
        questions: vec![QuestionDockPrompt {
            id: "q0".to_string(),
            question: "어떻게 이어 갈까요?".to_string(),
            multi_select: false,
            allow_free_text: true,
            options: vec![
                QuestionDockOption {
                    id: "o0".to_string(),
                    label: "지금 진행".to_string(),
                    description: Some("바로 이어 갑니다".to_string()),
                    recommended: true,
                },
                QuestionDockOption {
                    id: "o1".to_string(),
                    label: "나중에".to_string(),
                    description: None,
                    recommended: false,
                },
            ],
        }],
        turn_active: true,
    };

    let ten_options = QuestionDockPayload {
        key: crate::ui_components::nara::QuestionDockKey::Respond {
            session_id: "s-audit".to_string(),
            request_id: "req-ten".to_string(),
        },
        source: QuestionDockSource::Respond {
            inbox_id: "inb-ten".to_string(),
            request_id: "req-ten".to_string(),
            item_id: "item-ten".to_string(),
        },
        title: Some("옵션 10개 스크롤 검증".to_string()),
        questions: vec![QuestionDockPrompt {
            id: "q-ten".to_string(),
            question: "항목을 골라 주세요".to_string(),
            multi_select: true,
            allow_free_text: true,
            options: (0..10)
                .map(|i| QuestionDockOption {
                    id: format!("opt-{i}"),
                    label: format!("선택지 {}", i + 1),
                    description: Some(
                        "아주 긴 설명 문구가 한 줄로 잘려야 합니다 계속 이어지는 텍스트"
                            .to_string(),
                    ),
                    recommended: i == 0,
                })
                .collect(),
        }],
        turn_active: false,
    };

    for (label, payload, collapsed, win_w, win_h) in [
        ("single_1440x900", &single, false, 1440.0f32, 900.0f32),
        ("multi_960x720", &multi, false, 960.0f32, 720.0f32),
        ("collapsed_680x720", &single, true, 680.0f32, 720.0f32),
        ("short_680x390", &multi, false, 680.0f32, 390.0f32),
        (
            "ten_opts_1440x900",
            &ten_options,
            false,
            1440.0f32,
            900.0f32,
        ),
    ] {
        let mut draft = QuestionDockDraft::default();
        draft.collapsed = collapsed;
        let _ = toggle_option(
            &mut draft,
            &payload.questions[0],
            &payload.questions[0].options[0].id,
            QuestionDockEditLock::Open,
        );
        let scroll = gpui::ScrollHandle::new();
        let dock_w = (win_w - 48.0).clamp(280.0, 680.0);
        let dock = render_question_dock(QuestionDockRenderProps {
            payload,
            draft: &draft,
            lock: QuestionDockEditLock::Open,
            is_submitting: false,
            window_height: win_h,
            show_numeric_shortcuts: true,
            scroll_handle: &scroll,
            card_focus_handle: None,
            input_focus_handle: None,
            composer_input_slot: div()
                .w_full()
                .h(px(28.0))
                .child("직접 답하기")
                .into_any_element(),
            callbacks: QuestionDockCallbacks {
                on_toggle_option: Arc::new(|_| {}),
                on_step: Arc::new(|_| {}),
                on_toggle_collapse: Arc::new(|| {}),
                on_submit: Arc::new(|| {}),
                on_stop: payload
                    .turn_active
                    .then(|| Arc::new(|| {}) as Arc<dyn Fn() + Send + Sync>),
            },
            palette,
        });
        let capture = Rc::new(RefCell::new(None));
        let cap_clone = Rc::clone(&capture);
        let parts_capture = Rc::new(RefCell::new(Vec::new()));
        let parts_clone = Rc::clone(&parts_capture);
        let dock = dock.on_children_prepainted(move |children, _, _| {
            *parts_clone.borrow_mut() = children.to_vec();
        });
        let wrapper = div()
            .w(px(dock_w))
            .on_children_prepainted(move |children, _, _| {
                if let Some(b) = children.first().copied() {
                    *cap_clone.borrow_mut() = Some(b);
                }
            })
            .child(dock);
        prepaint_sized(wrapper.into_any_element(), dock_w, win_h, window, cx);
        let bounds = capture.borrow().unwrap_or_default();
        if px_f(bounds.size.width) <= 0.0 || px_f(bounds.size.height) <= 0.0 {
            failures.push(format!(
                "nara qdock {theme:?} {label}: zero bounds {bounds:?}"
            ));
        }
        if px_f(bounds.size.height) > win_h + EPS {
            failures.push(format!(
                "nara qdock {theme:?} {label}: height {:.1} > viewport {:.1}",
                px_f(bounds.size.height),
                win_h
            ));
        }
        if px_f(bounds.size.width) > dock_w + EPS {
            failures.push(format!(
                "nara qdock {theme:?} {label}: width {:.1} > container {:.1}",
                px_f(bounds.size.width),
                dock_w
            ));
        }
        if label == "ten_opts_1440x900" {
            let max_body = crate::ui_components::nara::question_dock_max_body_height_px(win_h);
            if max_body > 480.0 + EPS {
                failures.push(format!(
                    "nara qdock {theme:?} {label}: max_body {max_body:.1} > 480.0 cap"
                ));
            }
            if px_f(bounds.size.height)
                > max_body
                    + crate::theme::nara_layout::QUESTION_DOCK_HEADER_RESERVE_PX
                    + crate::theme::nara_layout::QUESTION_DOCK_INPUT_MAX_HEIGHT_PX
                    + EPS
            {
                failures.push(format!(
                    "nara qdock {theme:?} {label}: total dock height {:.1} exceeded scroll cap budget",
                    px_f(bounds.size.height)
                ));
            }
        }
        let parts = parts_capture.borrow();
        if parts.len() != 1 {
            failures.push(format!(
                "nara qdock {theme:?} {label}: expected single unified card child, got {}",
                parts.len()
            ));
        } else {
            let card_b = parts[0];
            if (px_f(card_b.size.width) - dock_w).abs() > EPS {
                failures.push(format!(
                    "nara qdock {theme:?} {label}: unified card width {:.1} != dock width {:.1}",
                    px_f(card_b.size.width),
                    dock_w
                ));
            }
        }
    }

    for (vw, vh, expect_tier) in [
        (1440.0f32, 900.0f32, NaraDesktopTier::Wide),
        (1100.0f32, 800.0f32, NaraDesktopTier::Medium),
        (960.0f32, 720.0f32, NaraDesktopTier::Medium),
        (680.0f32, 720.0f32, NaraDesktopTier::Narrow),
    ] {
        let tier = NaraDesktopTier::from_viewport(vw, vh);
        if tier != expect_tier {
            failures.push(format!(
                "nara tier {vw}x{vh}: got {tier:?}, want {expect_tier:?}"
            ));
        }
        let right_w = tier.overlay_drawer_width(vw);
        let left_w = tier.sidebar_drawer_width(vw);
        if right_w > 400.0 + EPS || left_w > 400.0 + EPS {
            failures.push(format!(
                "nara drawer cap {vw}x{vh}: right={right_w:.1} left={left_w:.1} > 400.0"
            ));
        }
        if tier == NaraDesktopTier::Narrow
            && (right_w > vw - 16.0 + EPS || left_w > vw - 16.0 + EPS)
        {
            failures.push(format!(
                "nara narrow drawer gutter {vw}x{vh}: right={right_w:.1} left={left_w:.1}"
            ));
        }
    }

    let mut fold: NaraDesktopFoldState<u8> = NaraDesktopFoldState::new(1440.0, 900.0);
    if fold.tier() != NaraDesktopTier::Wide {
        failures.push("nara fold expected Wide at 1440x900".to_string());
    }
    if fold.observe_viewport(1100.0, 800.0, Some(1))
        != (NaraFoldTransition::AutoCollapsed {
            tier: NaraDesktopTier::Medium,
        })
    {
        failures.push("nara fold expected AutoCollapsed at 1100x800".to_string());
    }
    if fold.observe_viewport(960.0, 720.0, None) != NaraFoldTransition::None {
        failures.push("nara fold expected None staying Medium at 960x720".to_string());
    }
    if fold.observe_viewport(680.0, 720.0, None)
        != (NaraFoldTransition::TierChanged {
            from: NaraDesktopTier::Medium,
            to: NaraDesktopTier::Narrow,
        })
    {
        failures.push("nara fold expected Narrow at 680x720".to_string());
    }
    if fold.observe_viewport(1440.0, 900.0, None)
        != (NaraFoldTransition::AutoRestored {
            tier: NaraDesktopTier::Wide,
            panel: 1,
        })
    {
        failures.push("nara fold expected AutoRestored at 1440x900".to_string());
    }
    measure_regular_thread_floating_dock(window, cx, theme, failures);
}

fn measure_regular_thread_floating_dock(
    window: &mut Window,
    cx: &mut App,
    theme: ThemeMode,
    failures: &mut Vec<String>,
) {
    let probe = new_probe();
    let pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        pane.theme_mode = theme;
        pane.show_header = true;
        pane.delegate_jump_to_bottom = true;
        pane.session_title = "일반 대화 도크 검증".to_string();
        pane.session_status = "idle".to_string();
        pane.begin_session_load("s-dock");
        pane.layout_probe = Some(Arc::clone(&probe));
        pane.set_items("s-dock".to_string(), sample_audit_thread_messages(12));
        pane
    });
    prepaint_entity_in_window(pane.clone(), 900.0, 640.0, window, cx);
    let list = pane.read(cx).transcript_probe().0.clone();
    for (case_label, device) in [
        ("scroll_only", None),
        (
            "activity_and_scroll",
            Some(crate::thread_pane::FloatingDevicePillData {
                pill_id: "active-device-pill",
                label: "Simulator".to_string(),
                device_count: 1,
                tone: crate::theme::StatusTone::Done,
            }),
        ),
    ] {
        pane.update(cx, |pane, cx| {
            pane.set_floating_dock_state(device, false);
            cx.notify();
        });
        list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(0.0),
        });
        probe.lock().expect("probe").clear();
        prepaint_entity_in_window(pane.clone(), 900.0, 640.0, window, cx);
        let map = probe.lock().expect("probe").clone();
        let Some(dock_b) = map.get("floating-activity-scroll-dock").copied() else {
            failures.push(format!(
                "floating_dock {theme:?} {case_label}: missing floating-activity-scroll-dock"
            ));
            continue;
        };
        let Some(scroll_b) = map.get("floating-scroll-to-bottom-btn").copied() else {
            failures.push(format!(
                "floating_dock {theme:?} {case_label}: missing floating-scroll-to-bottom-btn"
            ));
            continue;
        };
        if px_f(dock_b.size.width) <= 0.0 || px_f(dock_b.size.height) <= 0.0 {
            failures.push(format!(
                "floating_dock {theme:?} {case_label}: zero-size dock {:?}",
                dock_b.size
            ));
        }
        if px_f(scroll_b.size.width) <= 0.0 || px_f(scroll_b.size.height) <= 0.0 {
            failures.push(format!(
                "floating_dock {theme:?} {case_label}: zero-size scroll btn {:?}",
                scroll_b.size
            ));
        }
        if map.contains_key("thread-jump-to-latest") {
            failures.push(format!(
                "floating_dock {theme:?} {case_label}: duplicate thread-jump-to-latest rendered"
            ));
        }
        let Some(comp_y) = ["thread-composer-hints", "thread-composer-actions"]
            .into_iter()
            .filter_map(|tag| map.get(tag).copied())
            .map(|b| px_f(b.origin.y))
            .reduce(f32::min)
        else {
            failures.push(format!(
                "floating_dock {theme:?} {case_label}: missing composer bounds (thread-composer-hints/thread-composer-actions)"
            ));
            continue;
        };
        if bottom_of(dock_b) > comp_y + EPS {
            failures.push(format!(
                "floating_dock {theme:?} {case_label}: dock bottom {:.1} overlaps composer top {:.1}",
                bottom_of(dock_b),
                comp_y
            ));
        }
    }
}

struct BotControlsAuditResult {
    b1_window: gpui::AnyWindowHandle,
    selected_bots: Arc<Mutex<Vec<String>>>,
    kb_menu_window: gpui::AnyWindowHandle,
    menu_actions: Arc<Mutex<Vec<crate::task_pane::BotMenuAction>>>,
}

fn measure_bot_controls(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) -> Option<BotControlsAuditResult> {
    let make_task_pane = |cx: &mut App,
                          on_select_bot: Arc<dyn Fn(String) + Send + Sync>,
                          on_menu_action: Option<
        Arc<dyn Fn(crate::task_pane::BotMenuAction, &mut App) + Send + Sync>,
    >| {
        cx.new(|cx| {
            let callbacks = SidebarCallbacks {
                on_select_session: Arc::new(|_| {}),
                on_new_session: Arc::new(|| {}),
                on_select_project: Arc::new(|_| {}),
                on_select_project_task: Arc::new(|_, _| {}),
                on_new_task_for_project: Arc::new(|_| {}),
                on_delete_project: Arc::new(|_| {}),
                on_delete_project_task: Arc::new(|_, _| {}),
                on_discard_draft: Arc::new(|_| {}),
                on_add_project: Arc::new(|| {}),
                on_select_bot,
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
            };
            let mut pane = TaskListPane::new(cx, callbacks);
            if let Some(handler) = on_menu_action {
                pane.set_on_bot_menu_action(handler);
            }
            pane.bots = vec![
                BotSidebarItem {
                    bot_id: "bot-a".into(),
                    title: "알파 봇".into(),
                    working: false,
                    needs_confirm: false,
                    paused: false,
                    estopped: false,
                    is_primary: true,
                    permission_hint: None,
                    avatar_seed: None,
                    approval_mode: Some("ask_every_time".into()),
                    autonomy_level: 0,
                    archived: false,
                },
                BotSidebarItem {
                    bot_id: "bot-b".into(),
                    title: "아주 긴 한글 이름 봇".into(),
                    working: false,
                    needs_confirm: false,
                    paused: false,
                    estopped: false,
                    is_primary: false,
                    permission_hint: None,
                    avatar_seed: None,
                    approval_mode: Some("auto_review".into()),
                    autonomy_level: 1,
                    archived: false,
                },
            ];
            pane
        })
    };

    let selected_bots = Arc::new(Mutex::new(Vec::<String>::new()));
    let sel_for_cb = selected_bots.clone();
    let task_pane = make_task_pane(
        cx,
        Arc::new(move |id| {
            sel_for_cb.lock().expect("sel").push(id);
        }),
        None,
    );

    struct B1Host(Entity<TaskListPane>);
    impl Render for B1Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }
    let _ = window.resize(size(px(400.0), px(380.0)));
    let task_pane_for_b1 = task_pane.clone();
    let b1_handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(400.0), px(380.0)),
                ))),
                show: false,
                focus: true,
                ..Default::default()
            },
            |w, cx| {
                let tp = task_pane_for_b1.clone();
                tp.update(cx, |pane, cx| {
                    pane.open_bot_context_menu("bot-b".into(), point(px(170.0), px(220.0)), w, cx);
                });
                cx.new(|_| B1Host(tp))
            },
        )
        .expect("b1 window");
    let b1_any: gpui::AnyWindowHandle = b1_handle.into();
    let b1_enter = catch_unwind(AssertUnwindSafe(|| {
        b1_any
            .update(cx, |_, window, cx| {
                window.draw(cx).clear();
                window.dispatch_keystroke(gpui::Keystroke::parse("enter").expect("enter"), cx);
                window.draw(cx).clear();
            })
            .expect("b1 enter");
    }));
    match b1_enter {
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("non-string panic");
            failures.push(format!("B1 panic on Enter in bot context menu: {msg}"));
        }
        Ok(_) => {
            println!("[bot_controls] B1 Enter dispatched without panic");
        }
    }
    let tp_for_space = task_pane.clone();
    let b1_space = catch_unwind(AssertUnwindSafe(|| {
        b1_any
            .update(cx, |_, window, cx| {
                tp_for_space.update(cx, |pane, cx| {
                    pane.open_bot_context_menu(
                        "bot-b".into(),
                        point(px(170.0), px(220.0)),
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear();
                window.dispatch_keystroke(gpui::Keystroke::parse("space").expect("space"), cx);
                window.draw(cx).clear();
            })
            .expect("b1 space");
    }));
    match b1_space {
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("non-string panic");
            failures.push(format!("B1 panic on Space in bot context menu: {msg}"));
        }
        Ok(_) => {
            println!("[bot_controls] B1 Space dispatched without panic");
        }
    }

    let menu_actions = Arc::new(Mutex::new(Vec::<crate::task_pane::BotMenuAction>::new()));
    let act_for_cb = menu_actions.clone();
    let kb_menu_pane = make_task_pane(
        cx,
        Arc::new(|_| {}),
        Some(Arc::new(move |action, _| {
            act_for_cb.lock().expect("act").push(action);
        })),
    );
    let kb_menu_pane_for_open = kb_menu_pane.clone();
    let kb_menu_win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(400.0), px(380.0)),
                ))),
                show: false,
                focus: true,
                ..Default::default()
            },
            |w, cx| {
                let tp = kb_menu_pane_for_open.clone();
                tp.update(cx, |pane, cx| {
                    pane.open_bot_context_menu("bot-b".into(), point(px(170.0), px(220.0)), w, cx);
                });
                cx.new(|_| B1Host(tp))
            },
        )
        .expect("kb menu window");
    let kb_menu_any: gpui::AnyWindowHandle = kb_menu_win.into();
    kb_menu_any
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
            for _ in 0..7 {
                window.dispatch_keystroke(gpui::Keystroke::parse("down").expect("down"), cx);
                window.draw(cx).clear();
            }
            window.dispatch_keystroke(gpui::Keystroke::parse("enter").expect("enter"), cx);
            window.draw(cx).clear();
        })
        .expect("kb menu pause select");

    struct M1Host {
        task_pane: Entity<TaskListPane>,
        palette: &'static ThemePalette,
        win_w: f32,
        win_h: f32,
        sidebar_w: f32,
        drawer_w: f32,
        drawer_hit: Arc<Mutex<bool>>,
    }
    impl Render for M1Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let drawer_hit = self.drawer_hit.clone();
            let mut root = div().relative().w(px(self.win_w)).h(px(self.win_h)).child(
                div()
                    .w(px(self.sidebar_w))
                    .h_full()
                    .overflow_hidden()
                    .child(self.task_pane.clone()),
            );
            if self.drawer_w > 0.0 {
                root = root.child(crate::wrap_narrow_sidebar_drawer(
                    self.drawer_w,
                    div()
                        .id("audit-m1-drawer-blocker")
                        .size_full()
                        .occlude()
                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, _| {
                            *drawer_hit.lock().expect("dh") = true;
                        })
                        .into_any_element(),
                    self.palette,
                ));
            }
            if let Some(menu_overlay) = self.task_pane.update(cx, |pane, cx| {
                pane.render_sidebar_context_menu(self.palette, window, cx)
            }) {
                root = root.child(crate::wrap_sidebar_context_menu_overlay(menu_overlay));
            }
            root
        }
    }

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(theme);
        for (win_w, win_h, sidebar_w, click_x) in [
            (900.0f32, 640.0f32, 248.0f32, 170.0f32),
            (400.0f32, 380.0f32, 216.0f32, 170.0f32),
        ] {
            let drawer_w = if win_w < 860.0 {
                crate::ui_components::nara::NaraDesktopTier::from_viewport(win_w, win_h)
                    .sidebar_drawer_width(win_w)
            } else {
                0.0
            };
            let menu_probe = Arc::new(Mutex::new(None::<(Bounds<Pixels>, Bounds<Pixels>)>));
            let drawer_hit = Arc::new(Mutex::new(false));
            let m1_selected = Arc::new(Mutex::new(Vec::<String>::new()));
            let m1_sel_cb = m1_selected.clone();
            let m1_tp = make_task_pane(
                cx,
                Arc::new(move |id| {
                    m1_sel_cb.lock().expect("m1_sel").push(id);
                }),
                None,
            );
            m1_tp.update(cx, |pane, _| {
                pane.theme_mode = theme;
                pane.external_context_menu = true;
                pane.bot_menu_bounds_probe = Some(menu_probe.clone());
            });
            let tp_clone = m1_tp.clone();
            let dh_clone = drawer_hit.clone();
            let m1_win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.0), px(0.0)),
                            size(px(win_w), px(win_h)),
                        ))),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    |w, cx| {
                        tp_clone.update(cx, |pane, cx| {
                            pane.open_bot_context_menu(
                                "bot-b".into(),
                                point(px(click_x), px(220.0)),
                                w,
                                cx,
                            );
                        });
                        cx.new(|_| M1Host {
                            task_pane: tp_clone,
                            palette,
                            win_w,
                            win_h,
                            sidebar_w,
                            drawer_w,
                            drawer_hit: dh_clone,
                        })
                    },
                )
                .expect("m1 window");
            let m1_any: gpui::AnyWindowHandle = m1_win.into();
            m1_any
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                    let (mb, clip) = menu_probe.lock().expect("mp").unwrap_or_default();
                    println!(
                        "[bot_controls] M1 root overlay {win_w:.0}x{win_h:.0} sidebar={sidebar_w:.0} drawer={drawer_w:.0} ({theme:?}): card=({:.1}..{:.1}, {:.1}..{:.1}) w={:.1} h={:.1} clip=({:.1}..{:.1}, {:.1}..{:.1})",
                        px_f(mb.origin.x),
                        right_of(mb),
                        px_f(mb.origin.y),
                        bottom_of(mb),
                        px_f(mb.size.width),
                        px_f(mb.size.height),
                        px_f(clip.origin.x),
                        right_of(clip),
                        px_f(clip.origin.y),
                        bottom_of(clip),
                    );
                    let expected_w = crate::theme::settings_layout::MENU_WIDTH.min(win_w - 16.0);
                    if px_f(mb.size.width) + EPS < expected_w {
                        failures.push(format!(
                            "M1 root overlay {win_w:.0}x{win_h:.0} ({theme:?}): menu width {:.1} < expected {:.1}",
                            px_f(mb.size.width),
                            expected_w
                        ));
                    }
                    if px_f(mb.origin.x) < 8.0 - EPS
                        || right_of(mb) > win_w - 8.0 + EPS
                        || px_f(mb.origin.y) < 8.0 - EPS
                        || bottom_of(mb) > win_h - 8.0 + EPS
                    {
                        failures.push(format!(
                            "M1 root overlay {win_w:.0}x{win_h:.0} ({theme:?}): menu out of viewport bounds"
                        ));
                    }
                    if px_f(clip.origin.x) > px_f(mb.origin.x) + EPS
                        || right_of(clip) + EPS < right_of(mb)
                        || px_f(clip.origin.y) > px_f(mb.origin.y) + EPS
                        || bottom_of(clip) + EPS < bottom_of(mb)
                    {
                        failures.push(format!(
                            "M1 root overlay {win_w:.0}x{win_h:.0} ({theme:?}): menu clipped by mask"
                        ));
                    }
                    if drawer_w > 0.0 {
                        let click_pt = point(mb.origin.x + px(24.0), mb.origin.y + px(20.0));
                        if px_f(click_pt.x) >= drawer_w {
                            failures.push(format!(
                                "M1 z-order {win_w:.0}x{win_h:.0} ({theme:?}): test point {:.1} outside drawer {:.1}",
                                px_f(click_pt.x),
                                drawer_w
                            ));
                        }
                        press_and_release(window, cx, click_pt);
                        window.draw(cx).clear();
                        if *drawer_hit.lock().expect("dh") {
                            failures.push(format!(
                                "M1 z-order {win_w:.0}x{win_h:.0} ({theme:?}): narrow drawer blocked bot menu click"
                            ));
                        }
                        if m1_selected.lock().expect("m1_sel").as_slice() != ["bot-b"] {
                            failures.push(format!(
                                "M1 z-order {win_w:.0}x{win_h:.0} ({theme:?}): expected menu click to select bot-b, got {:?}",
                                *m1_selected.lock().expect("m1_sel")
                            ));
                        }
                    }
                    window.remove_window();
                })
                .expect("m1 draw");
        }
    }

    struct M5Host {
        palette: &'static ThemePalette,
        confirm: crate::PendingDeleteConfirm,
        focus: crate::ui_components::decision::DecisionFocus,
        drawer_w: f32,
        drawer_hit: Arc<Mutex<bool>>,
        finished: Arc<Mutex<Vec<bool>>>,
    }
    impl M5Host {
        fn finish(&mut self, confirm: bool, _: &mut Window, cx: &mut Context<Self>) {
            self.finished.lock().expect("m5_fin").push(confirm);
            cx.notify();
        }
    }
    impl Render for M5Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let drawer_hit = self.drawer_hit.clone();
            let mut root = div().relative().w(px(400.0)).h(px(380.0));
            if self.drawer_w > 0.0 {
                root = root.child(crate::wrap_narrow_sidebar_drawer(
                    self.drawer_w,
                    div()
                        .id("audit-m5-drawer-blocker")
                        .size_full()
                        .occlude()
                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, _| {
                            *drawer_hit.lock().expect("m5_dh") = true;
                        })
                        .into_any_element(),
                    self.palette,
                ));
            }
            root.child(crate::render_delete_confirm_modal(
                &self.confirm,
                &self.focus,
                self.palette,
                Self::finish,
                window,
                cx,
            ))
        }
    }

    let drawer_w_400 = crate::ui_components::nara::NaraDesktopTier::from_viewport(400.0, 380.0)
        .sidebar_drawer_width(400.0);
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(theme);
        let modal_probe = Arc::new(Mutex::new(
            None::<crate::ui_components::decision::DecisionLayoutBounds>,
        ));
        let drawer_hit = Arc::new(Mutex::new(false));
        let finished = Arc::new(Mutex::new(Vec::<bool>::new()));
        let mp = modal_probe.clone();
        let dh = drawer_hit.clone();
        let fin = finished.clone();
        let m5_win = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(400.0), px(380.0)),
                    ))),
                    show: false,
                    focus: true,
                    ..Default::default()
                },
                |w, cx| {
                    cx.new(|cx| {
                        let mut focus = crate::ui_components::decision::DecisionFocus::new(cx, 0);
                        focus.layout_probe = Some(mp);
                        focus.root.focus(w);
                        M5Host {
                            palette,
                            confirm: crate::PendingDeleteConfirm::Bot {
                                bot_id: "bot-long".into(),
                                bot_name: "아주아주 긴 한글 이름을 가진 임시 테스트 봇 확인용"
                                    .into(),
                            },
                            focus,
                            drawer_w: drawer_w_400,
                            drawer_hit: dh,
                            finished: fin,
                        }
                    })
                },
            )
            .expect("m5 window");
        let m5_any: gpui::AnyWindowHandle = m5_win.into();
        m5_any
            .update(cx, |_, window, cx| {
                window.draw(cx).clear();
                let b = modal_probe.lock().expect("mp").unwrap_or_default();
                let cb = b.card;
                let fb = b.footer;
                let cancel_b = b.cancel;
                let submit_b = b.submit;
                let clip_b = b.clip;
                println!(
                    "[bot_controls] M5 modal 400x380 ({theme:?}): card={:.1}x{:.1} x=({:.1}..{:.1}) y=({:.1}..{:.1}) cancel_x=({:.1}..{:.1}) submit_b={:.1} drawer_w={drawer_w_400:.1}",
                    px_f(cb.size.width),
                    px_f(cb.size.height),
                    px_f(cb.origin.x),
                    right_of(cb),
                    px_f(cb.origin.y),
                    bottom_of(cb),
                    px_f(cancel_b.origin.x),
                    right_of(cancel_b),
                    bottom_of(submit_b),
                );
                if px_f(cb.size.width) <= 0.0 || px_f(cb.size.height) <= 0.0 {
                    failures.push(format!(
                        "M5 modal 400x380 ({theme:?}): missing layout probe bounds"
                    ));
                }
                if px_f(cb.size.width) > 352.0 + EPS {
                    failures.push(format!(
                        "M5 modal 400x380 ({theme:?}): card width {:.1} > available 352.0",
                        px_f(cb.size.width)
                    ));
                }
                if px_f(cb.size.height) > 332.0 + EPS {
                    failures.push(format!(
                        "M5 modal 400x380 ({theme:?}): card height {:.1} > available 332.0",
                        px_f(cb.size.height)
                    ));
                }
                if bottom_of(fb) > bottom_of(cb) + EPS
                    || bottom_of(submit_b) > bottom_of(cb) + EPS
                    || right_of(submit_b) > right_of(cb) + EPS
                    || px_f(cancel_b.origin.x) < px_f(cb.origin.x) - EPS
                {
                    failures.push(format!(
                        "M5 modal 400x380 ({theme:?}): footer/buttons clipped outside card"
                    ));
                }
                if px_f(clip_b.origin.x) > px_f(cb.origin.x) + EPS
                    || right_of(clip_b) + EPS < right_of(cb)
                    || px_f(clip_b.origin.y) > px_f(cb.origin.y) + EPS
                    || bottom_of(clip_b) + EPS < bottom_of(cb)
                {
                    failures.push(format!(
                        "M5 modal 400x380 ({theme:?}): modal clipped by mask"
                    ));
                }
                let cancel_pt = point(
                    cancel_b.origin.x + px(px_f(cancel_b.size.width) * 0.5),
                    cancel_b.origin.y + px(px_f(cancel_b.size.height) * 0.5),
                );
                if px_f(cancel_pt.x) >= drawer_w_400 {
                    failures.push(format!(
                        "M5 z-order 400x380 ({theme:?}): cancel center {:.1} outside drawer {:.1}",
                        px_f(cancel_pt.x),
                        drawer_w_400
                    ));
                }
                press_and_release(window, cx, cancel_pt);
                window.draw(cx).clear();
                if *drawer_hit.lock().expect("m5_dh") {
                    failures.push(format!(
                        "M5 z-order 400x380 ({theme:?}): narrow drawer blocked confirm cancel click"
                    ));
                }
                if finished.lock().expect("m5_fin").as_slice() != [false] {
                    failures.push(format!(
                        "M5 z-order 400x380 ({theme:?}): expected cancel click -> [false], got {:?}",
                        *finished.lock().expect("m5_fin")
                    ));
                }
                press_and_release(window, cx, point(px(4.0), px(4.0)));
                if *drawer_hit.lock().expect("m5_dh")
                    || finished.lock().expect("m5_fin").as_slice() != [false, false]
                {
                    failures.push(format!(
                        "M5 scrim 400x380 ({theme:?}): outside click must only cancel"
                    ));
                }
                window.remove_window();
            })
            .expect("m5 draw");
    }

    let kb_finished = Arc::new(Mutex::new(Vec::<bool>::new()));
    let kb_fin_cb = kb_finished.clone();
    let kb_confirm_win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(400.0), px(380.0)),
                ))),
                show: false,
                focus: true,
                ..Default::default()
            },
            |w, cx| {
                cx.new(|cx| {
                    let focus = crate::ui_components::decision::DecisionFocus::new(cx, 0);
                    focus.root.focus(w);
                    M5Host {
                        palette: ThemePalette::for_mode(ThemeMode::Dark),
                        confirm: crate::PendingDeleteConfirm::PauseBot {
                            bot_id: "bot-b".into(),
                            bot_name: "아주 긴 한글 이름 봇".into(),
                        },
                        focus,
                        drawer_w: 0.0,
                        drawer_hit: Arc::new(Mutex::new(false)),
                        finished: kb_fin_cb,
                    }
                })
            },
        )
        .expect("kb confirm window");
    let kb_confirm_any: gpui::AnyWindowHandle = kb_confirm_win.into();
    kb_confirm_any
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
            window.dispatch_keystroke(gpui::Keystroke::parse("tab").expect("tab1"), cx);
            window.draw(cx).clear();
            window.dispatch_keystroke(gpui::Keystroke::parse("tab").expect("tab2"), cx);
            window.draw(cx).clear();
            window.dispatch_keystroke(gpui::Keystroke::parse("enter").expect("enter"), cx);
            window.draw(cx).clear();
            window.dispatch_keystroke(gpui::Keystroke::parse("tab").expect("tab3"), cx);
            window.draw(cx).clear();
            window.dispatch_keystroke(gpui::Keystroke::parse("tab").expect("tab4"), cx);
            window.draw(cx).clear();
            window.dispatch_keystroke(gpui::Keystroke::parse("enter").expect("enter2"), cx);
            window.draw(cx).clear();
            window.dispatch_keystroke(gpui::Keystroke::parse("escape").expect("esc"), cx);
            window.draw(cx).clear();
            window.remove_window();
        })
        .expect("kb confirm keys");
    let kb_results = kb_finished.lock().expect("kb_fin").clone();
    println!("[bot_controls] M1(R2) Decision keyboard results={kb_results:?}");
    if kb_results != vec![true, false, false] {
        failures.push(format!(
            "M1(R2) Decision keyboard expected [true (Tab+Tab+Enter), false (cancel via Tab+Tab+Enter), false (Escape)], got {kb_results:?}"
        ));
    }

    Some(BotControlsAuditResult {
        b1_window: b1_any,
        selected_bots,
        kb_menu_window: kb_menu_any,
        menu_actions,
    })
}

fn run_audit(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        measure_nara_question_dock_and_fold(window, cx, theme, &mut failures);
    }
    if std::env::args().skip(1).any(|arg| arg == "nara_wave3") {
        return failures;
    }
    if std::env::args().skip(1).any(|arg| arg == "w7c_memory_soak") {
        measure_w7c_thread_memory_soak(window, cx, &mut failures);
        return failures;
    }
    moved_chat_layout::measure(window, cx);
    if std::env::args().skip(1).any(|arg| arg == "moved_chat") {
        return failures;
    }
    if std::env::args().skip(1).any(|arg| arg == "send_recovery") {
        send_recovery_layout::measure(window, cx);
        return failures;
    }
    measure_turn_diff(window, cx, &mut failures);
    if std::env::args().skip(1).any(|arg| arg == "turn_diff") {
        return failures;
    }
    measure_diff_workbench_git_sync_and_turns(window, cx, &mut failures);
    if std::env::args().skip(1).any(|arg| arg == "diff_workbench") {
        return failures;
    }
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        measure_thread_top_fade(window, cx, theme, &mut failures);
    }
    if std::env::args().skip(1).any(|arg| arg == "thread_top_fade") {
        return failures;
    }
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        measure_sidebar_scroll_regions(window, cx, theme, &mut failures);
    }
    if std::env::args().skip(1).any(|arg| arg == "sidebar_scroll") {
        return failures;
    }
    let _ = measure_bot_controls(window, cx, &mut failures);
    if std::env::args().skip(1).any(|arg| arg == "bot_controls") {
        return failures;
    }
    check_schedule_load_states(cx, &mut failures);
    if std::env::args().skip(1).any(|arg| arg == "schedule_states") {
        return failures;
    }
    let viewports = [
        (900.0f32, 640.0f32),
        (1024.0f32, 700.0f32),
        (1100.0f32, 760.0f32),
        (1280.0f32, 820.0f32),
        (1440.0f32, 900.0f32),
    ];
    let themes = [ThemeMode::Dark, ThemeMode::Light];
    let thread_only = std::env::args().any(|arg| arg == "--thread-continuity");

    if !thread_only {
        measure_w7c_thread_memory_soak(window, cx, &mut failures);
        measure_qa_mobile_device_rows(window, cx, &mut failures);
        measure_qa_ios_touch_blocked_banner(window, cx, &mut failures);
    }
    for theme in themes {
        if !thread_only {
            measure_working_room_late(window, cx, ThemePalette::for_mode(theme), &mut failures);
        }
        for &(win_w, win_h) in &viewports {
            if thread_only {
                measure_thread_pane(window, cx, win_w, win_h, theme, &mut failures);
                continue;
            }
            measure_qa_browser_and_diff(window, cx, win_w, win_h, theme, &mut failures);
            measure_bots_pane(window, cx, win_w, win_h, theme, &mut failures);
            measure_agent_config_pane(window, cx, win_w, win_h, theme, &mut failures);
            measure_connections_pane(window, cx, win_w, win_h, theme, &mut failures);
            measure_settings_computer_control(window, cx, win_w, win_h, theme, &mut failures);
            measure_settings_all_tabs(window, cx, win_w, win_h, theme, &mut failures);
            measure_all_secondary_screens(window, cx, win_w, win_h, theme, &mut failures);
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
                    if catch_unwind(AssertUnwindSafe(|| {
                        workflow_progress_layout::run(window, cx)
                    }))
                    .is_err()
                    {
                        std::process::exit(1);
                    }
                    return;
                }
                if std::env::args()
                    .skip(1)
                    .any(|arg| arg == "bot_controls_only")
                {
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

pub fn run() {
    Application::new().run(|cx: &mut App| {
        if std::env::args()
            .skip(1)
            .any(|arg| arg == "bot_controls_only")
        {
            let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| AuditRoot),
                )
                .expect("audit window");
            let any: gpui::AnyWindowHandle = handle.into();
            let mut failures = Vec::new();
            let deferred_check = any
                .update(cx, |_, window, cx| {
                    measure_bot_controls(window, cx, &mut failures)
                })
                .expect("measure");
            cx.defer(move |cx| {
                if let Some(res) = deferred_check {
                    let _keep = (res.b1_window, res.kb_menu_window);
                    let sel = res.selected_bots.lock().expect("sel").clone();
                    println!("[bot_controls] B1 deferred selected={sel:?}");
                    if sel != vec!["bot-b".to_string(), "bot-b".to_string()] {
                        failures.push(format!(
                            "B1 deferred Enter/Space expected [bot-b, bot-b], got {sel:?}"
                        ));
                    }
                    let actions = res.menu_actions.lock().expect("act").clone();
                    println!("[bot_controls] M1(R2) deferred menu_actions={actions:?}");
                    if actions
                        != vec![crate::task_pane::BotMenuAction::RequestPause(
                            "bot-b".to_string(),
                        )]
                    {
                        failures.push(format!(
                            "M1(R2) menu keyboard expected [RequestPause(bot-b)], got {actions:?}"
                        ));
                    }
                }
                if failures.is_empty() {
                    println!("pane_layout_audit bot_controls_only: all checks passed");
                    cx.quit();
                } else {
                    for f in &failures {
                        eprintln!("FAIL: {f}");
                    }
                    std::process::exit(1);
                }
            });
            return;
        }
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
